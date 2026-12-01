//! The rubric (DESIGN.md §3): document name, region tabs, mode, and settings.

use gpui::prelude::FluentBuilder;
use gpui::{
    ClickEvent, Context, Entity, EventEmitter, InteractiveElement, IntoElement, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div,
};

use crate::theme::Theme;
use crate::ui::{self, CodexTooltip};
use crate::workspace::{Document, Workspace};

pub enum RubricEvent {
    ToggleSettings,
}

pub struct Rubric {
    workspace: Entity<Workspace>,
    pub mode: SharedString,
    pub settings_open: bool,
    _workspace: Subscription,
}

impl Rubric {
    pub fn new(workspace: Entity<Workspace>, cx: &mut Context<Self>) -> Self {
        Self {
            _workspace: cx.observe(&workspace, |_, _, cx| cx.notify()),
            workspace,
            mode: "View".into(),
            settings_open: false,
        }
    }
}

impl EventEmitter<RubricEvent> for Rubric {}

impl Render for Rubric {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let workspace = self.workspace.read(cx);
        let document = workspace.document.as_ref();
        let title = document.map_or_else(|| "Untitled".into(), Document::title);
        let active = document.map(|document| document.active_region);
        let names: Vec<SharedString> = document.map_or_default(|document| {
            document
                .schematic
                .regions()
                .iter()
                .map(|region| SharedString::from(region.name().to_owned()))
                .collect()
        });
        let loading = workspace.is_loading();
        let tabs: Vec<_> = names
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                let handle = self.workspace.clone();
                ui::ledger_tab(&theme, ("region-tab", index), name, active == Some(index)).on_click(
                    move |_: &ClickEvent, _, cx| {
                        handle.update(cx, |workspace, cx| workspace.select_region(index, cx));
                    },
                )
            })
            .collect();

        div()
            .flex()
            .items_end()
            .gap(theme.space.md)
            .h(theme.metrics.rubric_height)
            .flex_shrink_0()
            .px(theme.space.md)
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .font(theme.font.heading())
                    .text_size(theme.font.display_size)
                    .child(title),
            )
            .child(div().h_full().flex().items_end().children(tabs))
            .child(div().flex_1())
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .text_color(theme.ink.secondary)
                    .child(if loading {
                        "Opening…".into()
                    } else {
                        self.mode.clone()
                    }),
            )
            .child(
                div()
                    .id("settings")
                    .h_full()
                    .flex()
                    .items_center()
                    .px(theme.space.xs)
                    .cursor_pointer()
                    .when(self.settings_open, |button| button.bg(theme.paper.raised))
                    .child(ui::icon(
                        &theme,
                        "icons/settings.svg",
                        theme.metrics.icon_inline,
                    ))
                    .codex_tooltip("Preferences", Some("ctrl-,"))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                        cx.emit(RubricEvent::ToggleSettings);
                    })),
            )
    }
}
