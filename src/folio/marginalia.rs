//! The marginalia (DESIGN.md §3): stacked, collapsible sections with ruled headings.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, AsyncApp, ClickEvent, ClipboardItem, Context, Entity, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window, div,
};

use crate::status::{Severity, Status};
use crate::theme::Theme;
use crate::tools::ActiveTool;
use crate::ui;
use crate::workspace::{self, Document, Material, PaletteEntry, Workspace};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Tool,
    Inspector,
    Palette,
    Regions,
    Materials,
    Environment,
}

impl Section {
    const ALL: [Self; 6] = [
        Self::Tool,
        Self::Inspector,
        Self::Palette,
        Self::Regions,
        Self::Materials,
        Self::Environment,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Tool => "Tool",
            Self::Inspector => "Inspector",
            Self::Palette => "Palette",
            Self::Regions => "Regions",
            Self::Materials => "Materials",
            Self::Environment => "Environment",
        }
    }

    const fn id(self) -> &'static str {
        match self {
            Self::Tool => "section-tool",
            Self::Inspector => "section-inspector",
            Self::Palette => "section-palette",
            Self::Regions => "section-regions",
            Self::Materials => "section-materials",
            Self::Environment => "section-environment",
        }
    }
}

pub struct Marginalia {
    collapsed: Vec<Section>,
    workspace: Entity<Workspace>,
    /// Totals cached per document change; recounting every frame would walk every block.
    palette: Vec<PaletteEntry>,
    materials: Vec<Material>,
    _workspace: Subscription,
}

impl Marginalia {
    pub fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&workspace, |margin, workspace, cx| {
            let document = workspace.read(cx).document.as_ref();
            margin.palette = document.map_or_default(Document::palette);
            margin.materials = document.map_or_default(Document::materials);
            cx.notify();
        });
        Self {
            collapsed: vec![Section::Environment],
            workspace,
            palette: Vec::new(),
            materials: Vec::new(),
            _workspace: subscription,
        }
    }

    fn toggle(&mut self, section: Section) {
        if let Some(index) = self.collapsed.iter().position(|open| *open == section) {
            self.collapsed.remove(index);
        } else {
            self.collapsed.push(section);
        }
    }

    fn body(&self, section: Section, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let document = self.workspace.read(cx).document.as_ref();
        match section {
            Section::Tool => {
                let tool = cx.global::<ActiveTool>().0;
                div()
                    .flex()
                    .items_center()
                    .gap(theme.space.sm)
                    .child(ui::icon(theme, tool.icon(), theme.metrics.icon_inline))
                    .child(
                        div()
                            .font_weight(theme.font.label_weight)
                            .child(tool.label()),
                    )
                    .child(div().flex_1())
                    .child(
                        ui::mono(theme, tool.shortcut().to_uppercase())
                            .text_color(theme.ink.secondary),
                    )
                    .into_any_element()
            }
            Section::Inspector => document.map_or_else(
                || empty(theme, "Hover a block on the plate to inspect it."),
                |document| schematic_facts(theme, document),
            ),
            Section::Palette if self.palette.is_empty() => {
                empty(theme, "Blocks appear here once a schematic is open.")
            }
            Section::Palette => counted_rows(
                theme,
                "palette",
                self.palette
                    .iter()
                    .map(|entry| (entry.block.clone(), entry.count.to_string())),
            ),
            Section::Regions => document.map_or_else(
                || empty(theme, "Open a schematic to list its regions."),
                |document| self.regions(theme, document),
            ),
            Section::Materials if self.materials.is_empty() => empty(
                theme,
                "The material list is counted from the open schematic.",
            ),
            Section::Materials => div()
                .flex()
                .flex_col()
                .child(counted_rows(
                    theme,
                    "material",
                    self.materials
                        .iter()
                        .map(|row| (row.item.clone(), workspace::stacks(row.count))),
                ))
                .child(self.material_actions(theme, document))
                .into_any_element(),
            Section::Environment => empty(
                theme,
                "Time of day, weather and dimension apply when a shader pack is active.",
            ),
        }
    }

    /// "Copy list" (plain text) and "Save CSV…" under the material list.
    fn material_actions(&self, theme: &Theme, document: Option<&Document>) -> AnyElement {
        let title = document.map_or_else(|| "schematic".into(), Document::title);
        let directory = document
            .and_then(|document| document.path.as_deref())
            .and_then(std::path::Path::parent)
            .map_or_default(std::path::Path::to_path_buf);
        let text = workspace::materials_text(&title, &self.materials);
        let csv = workspace::materials_csv(&self.materials);
        let suggested = format!("{title} materials.csv");
        div()
            .flex()
            .gap(theme.space.sm)
            .pt(theme.space.sm)
            .child(
                ui::button(
                    theme,
                    "copy-materials",
                    "Copy list",
                    ui::ButtonKind::Secondary,
                )
                .on_click(move |_: &ClickEvent, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    Status::post(Severity::Success, "Material list copied", cx);
                }),
            )
            .child(
                ui::button(
                    theme,
                    "save-materials",
                    "Save CSV…",
                    ui::ButtonKind::Secondary,
                )
                .on_click(move |_: &ClickEvent, _, cx| {
                    let target = cx.prompt_for_new_path(&directory, Some(&suggested));
                    let csv = csv.clone();
                    cx.spawn(async move |cx: &mut AsyncApp| {
                        let Ok(Ok(Some(path))) = target.await else {
                            return;
                        };
                        let result = std::fs::write(&path, csv);
                        let _ = cx.update(|cx| match result {
                            Ok(()) => Status::post(
                                Severity::Success,
                                format!("Saved {}", path.display()),
                                cx,
                            ),
                            Err(error) => Status::post(
                                Severity::Error,
                                format!("Could not save {}: {error}", path.display()),
                                cx,
                            ),
                        });
                    })
                    .detach();
                }),
            )
            .into_any_element()
    }

    fn regions(&self, theme: &Theme, document: &Document) -> AnyElement {
        let rows = document
            .schematic
            .regions()
            .iter()
            .enumerate()
            .map(|(index, region)| {
                let [x, y, z] = region.size();
                let workspace = self.workspace.clone();
                ui::list_row(theme, ("region", index), index == document.active_region)
                    .child(region.name().to_owned())
                    .child(div().flex_1())
                    .child(ui::mono(theme, format!("{x}×{y}×{z}")).text_color(theme.ink.secondary))
                    .on_click(move |_: &ClickEvent, _, cx| {
                        workspace.update(cx, |workspace, cx| workspace.select_region(index, cx));
                    })
            });
        div().flex().flex_col().children(rows).into_any_element()
    }
}

/// What the schematic is: shown in the inspector until a block is hovered.
fn schematic_facts(theme: &Theme, document: &Document) -> AnyElement {
    let metadata = &document.schematic.metadata;
    let [x, y, z] = metadata.enclosing_size;
    let mut facts = vec![
        ("Size", format!("{x} × {y} × {z}")),
        ("Blocks", metadata.total_blocks.to_string()),
        ("Minecraft", document.table.minecraft_version().to_owned()),
    ];
    if !metadata.author.trim().is_empty() {
        facts.insert(0, ("Author", metadata.author.clone()));
    }
    let rows = facts.into_iter().map(|(label, value)| {
        div()
            .flex()
            .items_center()
            .h(theme.metrics.row_height)
            .child(div().text_color(theme.ink.secondary).child(label))
            .child(div().flex_1())
            .child(ui::mono(theme, value))
    });
    div()
        .flex()
        .flex_col()
        .children(rows)
        .when(!metadata.description.trim().is_empty(), |column| {
            column.child(ui::help(theme, metadata.description.clone()).pt(theme.space.xs))
        })
        .into_any_element()
}

/// Name on the left, a mono count on the right.
fn counted_rows(
    theme: &Theme,
    id: &'static str,
    rows: impl Iterator<Item = (SharedString, String)>,
) -> AnyElement {
    let rows = rows.enumerate().map(|(index, (name, count))| {
        div()
            .id((id, index))
            .flex()
            .items_center()
            .gap(theme.space.sm)
            .h(theme.metrics.row_height)
            .flex_shrink_0()
            .child(div().truncate().child(name))
            .child(div().flex_1())
            .child(ui::mono(theme, count).text_color(theme.ink.secondary))
    });
    div().flex().flex_col().children(rows).into_any_element()
}

fn empty(theme: &Theme, text: impl Into<SharedString>) -> AnyElement {
    ui::help(theme, text).into_any_element()
}

impl Render for Marginalia {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let sections: Vec<AnyElement> = Section::ALL
            .into_iter()
            .map(|section| {
                let collapsed = self.collapsed.contains(&section);
                div()
                    .flex()
                    .flex_col()
                    .child(
                        ui::section_heading(&theme, section.id(), section.label(), collapsed)
                            .on_click(cx.listener(move |margin, _: &ClickEvent, _, cx| {
                                margin.toggle(section);
                                cx.notify();
                            })),
                    )
                    .when(!collapsed, |column| {
                        column.child(self.body(section, &theme, cx))
                    })
                    .into_any_element()
            })
            .collect();

        div()
            .id("marginalia")
            .flex()
            .flex_col()
            .size_full()
            .px(theme.space.md)
            .pb(theme.space.md)
            .overflow_y_scroll()
            .children(sections)
    }
}
