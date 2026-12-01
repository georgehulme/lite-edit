//! The colophon (DESIGN.md §3): status bar with mono read-outs and every transient message.

use gpui::prelude::FluentBuilder;
use gpui::{Context, IntoElement, ParentElement, Render, Styled, Window, div};

use crate::status::{Severity, Status};
use crate::theme::Theme;
use crate::ui;

pub struct Colophon;

impl Render for Colophon {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let status = cx.default_global::<Status>();

        let cursor = status.cursor.map_or_else(
            || "x —  y —  z —".to_owned(),
            |[x, y, z]| format!("x {x:>5}  y {y:>4}  z {z:>5}"),
        );
        let selection = status.selection.map(|[x, y, z]| format!("{x} × {y} × {z}"));
        let block = status
            .block
            .as_ref()
            .map_or_else(|| "—".to_owned(), ToString::to_string);
        let message = status.latest_problem().or_else(|| status.latest()).cloned();

        let readout = |text: String| ui::mono(&theme, text).text_color(theme.ink.secondary);
        div()
            .flex()
            .items_center()
            .gap(theme.space.lg)
            .h(theme.metrics.colophon_height)
            .flex_shrink_0()
            .px(theme.space.md)
            .bg(theme.paper.sunken)
            .child(readout(cursor))
            .child(ui::vrule(&theme))
            .child(readout(block))
            .when_some(selection, |bar, selection| {
                bar.child(ui::vrule(&theme)).child(readout(selection))
            })
            .child(div().flex_1())
            .when_some(message, |bar, message| {
                let colour = match message.severity {
                    Severity::Info => theme.ink.secondary,
                    Severity::Success => theme.pigment.verdigris,
                    Severity::Warning => theme.pigment.glowstone,
                    Severity::Error => theme.pigment.nether,
                };
                bar.child(
                    div()
                        .text_size(theme.font.help_size)
                        .text_color(colour)
                        .truncate()
                        .child(message.text),
                )
            })
    }
}
