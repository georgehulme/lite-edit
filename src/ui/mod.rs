//! Reusable codex primitives (DESIGN.md §5, §11, §13). Views are composed from these.
//!
//! Every value comes from the [`Theme`]; nothing here uses literal design values.

pub mod text_input;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyView, App, AppContext, BoxShadow, Context, Div, ElementId, FontWeight, Hsla,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString, Stateful,
    StatefulInteractiveElement, Styled, Window, div, pattern_slash, point, svg,
};

use crate::theme::Theme;

/// A 1px horizontal hairline in `ink.faint`.
pub fn rule(theme: &Theme) -> Div {
    div()
        .w_full()
        .h(theme.metrics.hairline)
        .flex_shrink_0()
        .bg(theme.ink.faint)
}

/// A 1px vertical hairline in `ink.faint`.
pub fn vrule(theme: &Theme) -> Div {
    div()
        .h_full()
        .w(theme.metrics.hairline)
        .flex_shrink_0()
        .bg(theme.ink.faint)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// The manuscript frame between major regions: 1px line, 2px gap, 1px line (DESIGN.md §5).
pub fn double_rule(theme: &Theme, axis: Axis) -> Div {
    let line = || match axis {
        Axis::Horizontal => div().w_full().h(theme.metrics.hairline),
        Axis::Vertical => div().h_full().w(theme.metrics.hairline),
    };
    let frame = div().flex().flex_shrink_0().gap(theme.metrics.heavy);
    let frame = match axis {
        Axis::Horizontal => frame.w_full().flex_col(),
        Axis::Vertical => frame.h_full().flex_row(),
    };
    frame
        .child(line().bg(theme.ink.secondary))
        .child(line().bg(theme.ink.secondary))
}

/// 45° hatching for pressed and selected states.
pub fn hatch(theme: &Theme) -> gpui::Background {
    pattern_slash(
        Hsla::from(theme.ink.faint),
        theme.metrics.hatch_line,
        theme.metrics.hatch_gap,
    )
}

/// Sparse hatching laid over disabled controls.
pub fn sparse_hatch(theme: &Theme) -> gpui::Background {
    pattern_slash(
        Hsla::from(theme.ink.faint),
        theme.metrics.hatch_line,
        theme.metrics.hatch_sparse_gap,
    )
}

/// An engraved icon, drawn at rest in `ink.secondary`.
pub fn icon(theme: &Theme, path: &'static str, size: gpui::Pixels) -> gpui::Svg {
    svg()
        .path(path)
        .size(size)
        .flex_shrink_0()
        .text_color(theme.ink.secondary)
}

/// A heading that does not fold: small caps with its rule running to the edge.
pub fn heading(theme: &Theme, label: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(theme.space.sm)
        .pt(theme.space.lg)
        .pb(theme.space.sm)
        .child(
            div()
                .flex_shrink_0()
                .font(theme.font.heading())
                .text_size(theme.font.display_size)
                .text_color(theme.ink.primary)
                .child(label.into()),
        )
        .child(rule(theme).flex_1())
}

/// Small-caps section heading whose rule runs out to the panel edge: `MATERIALS ──────`.
pub fn section_heading(
    theme: &Theme,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    collapsed: bool,
) -> Stateful<Div> {
    let chevron = if collapsed {
        "icons/chevron-right.svg"
    } else {
        "icons/chevron-down.svg"
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(theme.space.sm)
        .pt(theme.space.lg)
        .pb(theme.space.sm)
        .cursor_pointer()
        .child(icon(theme, chevron, theme.metrics.icon_inline))
        .child(
            div()
                .flex_shrink_0()
                .font(theme.font.heading())
                .text_size(theme.font.display_size)
                .text_color(theme.ink.primary)
                .child(label.into()),
        )
        .child(rule(theme).flex_1())
}

/// A quill-rack tool button. The active tool sits on a raised well with a sanguine ribbon on its
/// left edge; hover darkens the icon and adds a glowstone underline (DESIGN.md §6).
pub fn tool_button(
    theme: &Theme,
    id: impl Into<ElementId>,
    icon_path: &'static str,
    active: bool,
) -> Stateful<Div> {
    let ribbon = div()
        .h_full()
        .w(theme.metrics.heavy)
        .flex_shrink_0()
        .when(active, |ribbon| ribbon.bg(theme.pigment.sanguine));
    let ink = if active {
        theme.ink.primary
    } else {
        theme.ink.secondary
    };
    let glowstone = theme.pigment.glowstone;
    let hover_ink = theme.ink.primary;
    let glyph = div()
        .id("glyph")
        .flex_1()
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .border_b(theme.metrics.hairline)
                .border_color(gpui::transparent_black())
                .hover(move |style| style.border_color(glowstone))
                .child(
                    icon(theme, icon_path, theme.metrics.icon_rack)
                        .text_color(ink)
                        .hover(move |style| style.text_color(hover_ink)),
                ),
        );
    div()
        .id(id)
        .flex()
        .w_full()
        .h(theme.metrics.rack_button_height)
        .flex_shrink_0()
        .cursor_pointer()
        .when(active, |button| button.bg(theme.paper.raised))
        .child(ribbon)
        .child(glyph)
}

/// A ledger tab: the active tab joins the page; the rest sit behind on sunken paper (DESIGN.md §11).
pub fn ledger_tab(
    theme: &Theme,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
) -> Stateful<Div> {
    let tab = div()
        .id(id)
        .flex()
        .items_center()
        .h_full()
        .px(theme.space.md)
        .border_l(theme.metrics.hairline)
        .border_r(theme.metrics.hairline)
        .border_t(theme.metrics.hairline)
        .border_color(theme.ink.faint)
        .cursor_pointer()
        .child(label.into());
    if active {
        tab.bg(theme.paper.base).text_color(theme.ink.primary)
    } else {
        tab.bg(theme.paper.sunken)
            .text_color(theme.ink.secondary)
            .border_b(theme.metrics.hairline)
    }
}

/// A 24px list row; selected rows are raised with a lapis bar on the left.
pub fn list_row(theme: &Theme, id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
    let bar = div()
        .h_full()
        .w(theme.metrics.heavy)
        .flex_shrink_0()
        .when(selected, |bar| bar.bg(theme.pigment.lapis));
    let glowstone = theme.pigment.glowstone;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(theme.space.sm)
        .h(theme.metrics.row_height)
        .flex_shrink_0()
        .pr(theme.space.sm)
        .cursor_pointer()
        .when(selected, |row| row.bg(theme.paper.raised))
        .hover(move |style| style.text_color(glowstone))
        .child(bar)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// Sanguine text and border: the one primary action in a region.
    Primary,
    Secondary,
}

/// A square-cornered button; pressed shows hatching (DESIGN.md §11).
pub fn button(
    theme: &Theme,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    kind: ButtonKind,
) -> Stateful<Div> {
    let (text, border) = match kind {
        ButtonKind::Primary => (theme.pigment.sanguine, theme.pigment.sanguine),
        ButtonKind::Secondary => (theme.ink.primary, theme.ink.faint),
    };
    let pressed = hatch(theme);
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(theme.metrics.control_height)
        .px(theme.space.md)
        .border(theme.metrics.hairline)
        .border_color(border)
        .text_color(text)
        .font_weight(theme.font.label_weight)
        .cursor_pointer()
        .active(move |style| style.bg(pressed))
        .child(label.into())
}

/// A square ink box; checked shows a drafter's ✕ stroke (DESIGN.md §11).
pub fn checkbox(
    theme: &Theme,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
) -> Stateful<Div> {
    let boxed = div()
        .size(theme.metrics.icon_inline)
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .border(theme.metrics.hairline)
        .border_color(theme.ink.primary)
        .bg(theme.paper.raised)
        .when(checked, |boxed| {
            boxed
                .font(theme.font.ui(FontWeight::BOLD))
                .text_size(theme.font.help_size)
                .line_height(theme.metrics.icon_inline)
                .child("✕")
        });
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(theme.space.sm)
        .h(theme.metrics.row_height)
        .cursor_pointer()
        .child(boxed)
        .child(label.into())
}

/// A cut-paper slip: raised paper, 1px ink border, solid 2px offset shadow, no blur (DESIGN.md §5).
pub fn slip(theme: &Theme) -> Div {
    div()
        .bg(theme.paper.raised)
        .border(theme.metrics.hairline)
        .border_color(theme.ink.secondary)
        .shadow(vec![BoxShadow {
            color: Hsla::from(theme.ink.faint),
            offset: point(theme.metrics.slip_offset, theme.metrics.slip_offset),
            blur_radius: theme.radius.none,
            spread_radius: theme.radius.none,
        }])
}

/// Text set in the mono face with tabular figures, for numbers that change.
pub fn mono(theme: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .font(theme.font.mono())
        .text_size(theme.font.mono_size)
        .child(text.into())
}

/// Secondary help text under a label.
pub fn help(theme: &Theme, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(theme.font.help_size)
        .text_color(theme.ink.secondary)
        .child(text.into())
}

/// A tooltip slip: label on the left, shortcut in mono on the right.
pub struct Tooltip {
    label: SharedString,
    shortcut: Option<SharedString>,
}

impl Tooltip {
    pub fn view(label: SharedString, shortcut: Option<SharedString>, cx: &mut App) -> AnyView {
        cx.new(|_| Self { label, shortcut }).into()
    }
}

impl Render for Tooltip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        slip(theme)
            .flex()
            .items_center()
            .gap(theme.space.md)
            .px(theme.space.sm)
            .h(theme.metrics.row_height)
            .font(theme.font.ui(theme.font.body_weight))
            .text_size(theme.font.ui_size)
            .text_color(theme.ink.primary)
            .child(self.label.clone())
            .when_some(self.shortcut.clone(), |slip, shortcut| {
                slip.child(mono(theme, shortcut.to_uppercase()).text_color(theme.ink.secondary))
            })
    }
}

/// Adds the codex tooltip slip to any stateful element.
pub trait CodexTooltip: StatefulInteractiveElement + Sized {
    fn codex_tooltip(
        self,
        label: impl Into<SharedString>,
        shortcut: Option<impl Into<SharedString>>,
    ) -> Self {
        let label = label.into();
        let shortcut = shortcut.map(Into::into);
        self.tooltip(move |_window, cx| Tooltip::view(label.clone(), shortcut.clone(), cx))
    }
}

impl<E: StatefulInteractiveElement> CodexTooltip for E {}
