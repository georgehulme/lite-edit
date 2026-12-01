//! The bound ledger (DESIGN.md §10): preferences as a docked view that replaces the plate.

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement, IntoElement, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Window, div,
};

use crate::settings;
use crate::theme::{Theme, ThemeChoice, ThemeName};
use crate::ui;
use crate::user_themes::UserThemes;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Appearance,
    About,
}

impl Tab {
    const ALL: [Self; 2] = [Self::Appearance, Self::About];

    const fn label(self) -> &'static str {
        match self {
            Self::Appearance => "Appearance",
            Self::About => "About",
        }
    }
}

pub struct Ledger {
    tab: Tab,
}

impl Ledger {
    pub const fn new() -> Self {
        Self {
            tab: Tab::Appearance,
        }
    }

    fn appearance(theme: &Theme, cx: &Context<Self>) -> Vec<AnyElement> {
        let current = cx.try_global::<ThemeChoice>().cloned().unwrap_or_default();
        let user = cx
            .try_global::<UserThemes>()
            .map_or_else(Vec::new, |themes| {
                themes
                    .themes
                    .iter()
                    .map(|user| (ThemeChoice::User(user.stem.clone()), user.label.clone()))
                    .collect::<Vec<_>>()
            });
        let choices = std::iter::once((ThemeChoice::FollowSystem, "Follow system".into()))
            .chain(
                ThemeName::ALL
                    .map(|name| (ThemeChoice::Builtin(name), SharedString::from(name.label()))),
            )
            .chain(user);
        let options: Vec<AnyElement> = choices
            .enumerate()
            .map(|(index, (choice, label))| {
                let selected = choice == current;
                ui::list_row(theme, ("theme-choice", index), selected)
                    .child(label)
                    .on_click(move |_: &ClickEvent, window, cx| {
                        choice.clone().apply(window.appearance(), cx);
                    })
                    .into_any_element()
            })
            .collect();
        let folder = settings::config_dir().map_or_else(
            || "Theme files: unavailable on this system.".to_owned(),
            |dir| {
                format!(
                    "Add your own as TOML files in {}.",
                    dir.join("themes").display()
                )
            },
        );
        vec![setting_row(
            theme,
            "Theme",
            "Vellum and Deepslate follow your system's light or dark setting unless you pick one.",
            div()
                .flex()
                .flex_col()
                .w(theme.metrics.margin_min_width)
                .children(options)
                .child(ui::help(theme, folder).pt(theme.space.sm)),
        )]
    }

    fn about(theme: &Theme) -> Vec<AnyElement> {
        let drop_cap = div()
            .flex()
            .items_start()
            .gap(theme.space.sm)
            .child(
                div()
                    .font(theme.font.heading())
                    .text_size(theme.space.xxl)
                    .line_height(theme.space.xxl)
                    .text_color(theme.pigment.sanguine)
                    .child("L"),
            )
            .child(div().flex().flex_col().child("ite-edit").child(ui::help(
                theme,
                "A viewer and editor for Litematica schematics.",
            )));
        vec![
            setting_row(
                theme,
                "Version",
                "",
                ui::mono(theme, env!("CARGO_PKG_VERSION")),
            ),
            drop_cap.py(theme.space.lg).into_any_element(),
            ui::help(
                theme,
                "Typefaces: EB Garamond, Alegreya Sans and JetBrains Mono, under the SIL Open Font License.",
            )
            .into_any_element(),
        ]
    }
}

/// One preference: label and help on the left, control on the right, hairline below.
fn setting_row(
    theme: &Theme,
    label: &'static str,
    help: &'static str,
    control: impl IntoElement,
) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_start()
                .gap(theme.space.lg)
                .py(theme.space.sm)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .child(div().font_weight(theme.font.label_weight).child(label))
                        .when(!help.is_empty(), |column| {
                            column.child(ui::help(theme, help))
                        }),
                )
                .child(control),
        )
        .child(ui::rule(theme))
        .into_any_element()
}

impl Render for Ledger {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let tabs: Vec<AnyElement> = Tab::ALL
            .into_iter()
            .map(|tab| {
                let active = tab == self.tab;
                div()
                    .id(tab.label())
                    .flex()
                    .items_center()
                    .h(theme.metrics.control_height)
                    .px(theme.space.md)
                    .cursor_pointer()
                    .border_t(theme.metrics.hairline)
                    .border_b(theme.metrics.hairline)
                    .border_l(theme.metrics.hairline)
                    .border_color(theme.ink.faint)
                    .map(|thumb| {
                        if active {
                            thumb.bg(theme.paper.base).text_color(theme.ink.primary)
                        } else {
                            thumb
                                .bg(theme.paper.sunken)
                                .text_color(theme.ink.secondary)
                                .border_r(theme.metrics.hairline)
                        }
                    })
                    .child(tab.label())
                    .on_click(cx.listener(move |ledger, _: &ClickEvent, _, cx| {
                        ledger.tab = tab;
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        let rows = match self.tab {
            Tab::Appearance => Self::appearance(&theme, cx),
            Tab::About => Self::about(&theme),
        };

        div()
            .flex()
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.space.xxs)
                    .pt(theme.space.lg)
                    .pl(theme.space.sm)
                    .children(tabs),
            )
            .child(ui::vrule(&theme))
            .child(
                div()
                    .id("ledger-page")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .px(theme.space.xl)
                    .overflow_y_scroll()
                    .child(ui::heading(&theme, self.tab.label()))
                    .children(rows),
            )
    }
}
