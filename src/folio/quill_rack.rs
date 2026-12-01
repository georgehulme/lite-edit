//! The quill rack (DESIGN.md §6): the tool palette, docked left, grouped into trays.

use gpui::prelude::FluentBuilder;
use gpui::{
    ClickEvent, Context, InteractiveElement, IntoElement, ParentElement, Render,
    StatefulInteractiveElement, Styled, Window, div,
};

use crate::theme::Theme;
use crate::tools::{self, ActiveTool, Tray};
use crate::ui::{self, CodexTooltip};

pub struct QuillRack {
    expanded: bool,
}

impl QuillRack {
    pub const fn new() -> Self {
        Self { expanded: false }
    }
}

impl Render for QuillRack {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let active = cx.global::<ActiveTool>().0;
        let expanded = self.expanded;
        let width = if expanded {
            theme.metrics.rack_expanded_width
        } else {
            theme.metrics.rack_width
        };

        let trays = Tray::ALL.into_iter().enumerate().map(|(index, tray)| {
            let buttons = tray.tools().map(|tool| {
                let button = ui::tool_button(&theme, tool.label(), tool.icon(), tool == active)
                    .on_click(move |_: &ClickEvent, _, cx| tools::activate(tool, cx));
                if expanded {
                    button.child(
                        div()
                            .flex()
                            .items_center()
                            .w(theme.metrics.rack_expanded_width)
                            .gap(theme.space.sm)
                            .child(tool.label())
                            .child(div().flex_1())
                            .child(
                                ui::mono(&theme, tool.shortcut().to_uppercase())
                                    .pr(theme.space.md)
                                    .text_color(theme.ink.secondary),
                            ),
                    )
                } else {
                    button.codex_tooltip(tool.label(), Some(tool.shortcut()))
                }
            });
            div()
                .flex()
                .flex_col()
                .w_full()
                .when(index > 0, |tray| {
                    // A short engraved rule between trays, inset from both edges.
                    tray.child(div().px(theme.space.md).child(ui::rule(&theme)))
                })
                .when(expanded, |tray_column| {
                    tray_column.child(
                        div()
                            .px(theme.space.md)
                            .pt(theme.space.sm)
                            .font(theme.font.heading())
                            .text_size(theme.font.help_size)
                            .text_color(theme.ink.secondary)
                            .child(tray.label()),
                    )
                })
                .children(buttons)
        });

        let toggle_icon = if expanded {
            "icons/chevron-down.svg"
        } else {
            "icons/chevron-right.svg"
        };
        div()
            .flex()
            .flex_col()
            .h_full()
            .w(width)
            .flex_shrink_0()
            .bg(theme.paper.sunken)
            .overflow_hidden()
            .child(
                div()
                    .id("rack-trays")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(trays),
            )
            .child(
                div()
                    .id("rack-toggle")
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(theme.metrics.row_height)
                    .cursor_pointer()
                    .child(ui::icon(&theme, toggle_icon, theme.metrics.icon_inline))
                    .codex_tooltip(
                        if expanded {
                            "Collapse tools"
                        } else {
                            "Expand tools"
                        },
                        None::<&str>,
                    )
                    .on_click(cx.listener(|rack, _: &ClickEvent, _, cx| {
                        rack.expanded = !rack.expanded;
                        cx.notify();
                    })),
            )
    }
}
