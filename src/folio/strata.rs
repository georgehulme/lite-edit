//! Strata (DESIGN.md §3): the Y-level slice control, drawn as an engraved ruler.

use gpui::{
    App, Bounds, ClickEvent, Context, Div, Global, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Render, Stateful,
    StatefulInteractiveElement, Styled, Window, canvas, div, fill, point, relative, size,
};
use num_traits::ToPrimitive;

use crate::theme::Theme;
use crate::ui::{self, CodexTooltip};

/// Blocks per chunk: every 16th tick is heavier, like the chunk lines on the plate grid.
const CHUNK: i32 = 16;
/// Label every Nth block.
const LABEL_EVERY: i32 = 8;

/// The Y slice shared with the plate: blocks above `level` are hidden while `enabled`.
#[derive(Clone, Copy, Debug)]
pub struct Slice {
    pub min: i32,
    pub max: i32,
    pub level: i32,
    pub enabled: bool,
}

impl Global for Slice {}

impl Slice {
    pub fn init(cx: &mut App) {
        cx.set_global(Self {
            min: 0,
            max: 32,
            level: 32,
            enabled: false,
        });
    }

    fn span(self) -> i32 {
        self.max.saturating_sub(self.min).max(1)
    }

    /// Position of `y` along the ruler, from 0 to 1.
    fn fraction(self, y: i32) -> f32 {
        let offset = y.saturating_sub(self.min).clamp(0, self.span());
        to_f32(offset) / to_f32(self.span())
    }

    /// The Y level nearest to `fraction` along the ruler.
    fn level_at(self, fraction: f32) -> i32 {
        let offset = (fraction.clamp(0.0, 1.0) * to_f32(self.span())).round();
        self.min.saturating_add(from_f32(offset))
    }
}

pub struct Strata {
    collapsed: bool,
    ruler: Bounds<Pixels>,
}

impl Strata {
    pub fn new() -> Self {
        Self {
            collapsed: false,
            ruler: Bounds::default(),
        }
    }

    fn ruler(theme: &Theme, slice: Slice, cx: &Context<Self>) -> Stateful<Div> {
        let ticks_theme = theme.clone();
        let entity = cx.weak_entity();
        let ticks = canvas(
            move |bounds, _, cx| {
                let _ = entity.update(cx, |strata, _| strata.ruler = bounds);
            },
            move |bounds, (), window, _| paint_ticks(&ticks_theme, slice, bounds, window),
        )
        .size_full();
        let labels = (slice.min..=slice.max)
            .filter(|y| y.rem_euclid(LABEL_EVERY) == 0)
            .map(|y| {
                div()
                    .absolute()
                    .top_0()
                    .left(relative(slice.fraction(y)))
                    .child(ui::mono(theme, y.to_string()).text_color(theme.ink.secondary))
            });
        let plumb_colour = if slice.enabled {
            theme.pigment.sanguine
        } else {
            theme.ink.secondary
        };
        // The plumb-bob thumb, centred on its level.
        let plumb = div()
            .absolute()
            .bottom_0()
            .left(relative(slice.fraction(slice.level)))
            .ml(-theme.space.xs)
            .text_color(plumb_colour)
            .text_size(theme.font.help_size)
            .child("▼");
        div()
            .id("strata-ruler")
            .relative()
            .flex_1()
            .h_full()
            .ml(theme.space.sm)
            .mr(theme.space.xl)
            .cursor_pointer()
            .child(ticks)
            .children(labels)
            .child(plumb)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|strata, event: &MouseDownEvent, _, cx| {
                    strata.drag_to(event.position.x, cx);
                }),
            )
            .on_mouse_move(cx.listener(|strata, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    strata.drag_to(event.position.x, cx);
                }
            }))
    }

    fn drag_to(&self, x: Pixels, cx: &mut App) {
        let width = f32::from(self.ruler.size.width);
        if width <= 0.0 {
            return;
        }
        let fraction = f32::from(x - self.ruler.origin.x) / width;
        let slice = *cx.global::<Slice>();
        let level = slice.level_at(fraction);
        if level != slice.level || !slice.enabled {
            cx.set_global(Slice {
                level,
                enabled: true,
                ..slice
            });
            cx.refresh_windows();
        }
    }
}

impl Render for Strata {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>().clone();
        let slice = *cx.global::<Slice>();
        let chevron = if self.collapsed {
            "icons/chevron-right.svg"
        } else {
            "icons/chevron-down.svg"
        };
        let toggle = div()
            .id("strata-fold")
            .flex()
            .items_center()
            .h_full()
            .cursor_pointer()
            .child(ui::icon(&theme, chevron, theme.metrics.icon_inline))
            .codex_tooltip(
                if self.collapsed {
                    "Show strata"
                } else {
                    "Fold strata"
                },
                None::<&str>,
            )
            .on_click(cx.listener(|strata, _: &ClickEvent, _, cx| {
                strata.collapsed = !strata.collapsed;
                cx.notify();
            }));

        if self.collapsed {
            return div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .child(ui::rule(&theme))
                .child(
                    div()
                        .flex()
                        .h(theme.metrics.row_height)
                        .px(theme.space.sm)
                        .child(toggle),
                );
        }

        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .child(ui::rule(&theme))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme.space.sm)
                    .h(theme.metrics.strata_height)
                    .px(theme.space.sm)
                    .child(toggle)
                    .child(ui::mono(&theme, format!("Y {:>4}", slice.level)))
                    .child(Self::ruler(&theme, slice, cx))
                    .child(
                        ui::checkbox(&theme, "strata-enabled", "Slice", slice.enabled).on_click(
                            |_: &ClickEvent, _, cx| {
                                let slice = *cx.global::<Slice>();
                                cx.set_global(Slice {
                                    enabled: !slice.enabled,
                                    ..slice
                                });
                                cx.refresh_windows();
                            },
                        ),
                    ),
            )
    }
}

fn paint_ticks(theme: &Theme, slice: Slice, bounds: Bounds<Pixels>, window: &mut Window) {
    let baseline = bounds.bottom() - theme.space.xs;
    let hairline = theme.metrics.hairline;
    window.paint_quad(fill(
        Bounds::new(
            point(bounds.left(), baseline),
            size(bounds.size.width, hairline),
        ),
        theme.ink.secondary,
    ));
    for y in slice.min..=slice.max {
        let x = bounds.left() + bounds.size.width * slice.fraction(y);
        let (height, colour) = if y.rem_euclid(CHUNK) == 0 {
            (theme.space.md, theme.ink.secondary)
        } else if y.rem_euclid(LABEL_EVERY) == 0 {
            (theme.space.sm, theme.ink.faint)
        } else {
            (theme.space.xs, theme.ink.faint)
        };
        let width = if y.rem_euclid(CHUNK) == 0 {
            theme.metrics.heavy
        } else {
            hairline
        };
        window.paint_quad(fill(
            Bounds::new(point(x, baseline - height), size(width, height)),
            colour,
        ));
    }
    if slice.enabled {
        let x = bounds.left() + bounds.size.width * slice.fraction(slice.level);
        window.paint_quad(fill(
            Bounds::new(point(x, bounds.top()), size(hairline, bounds.size.height)),
            theme.pigment.sanguine,
        ));
    }
}

fn to_f32(value: i32) -> f32 {
    value.to_f32().unwrap_or_default()
}

fn from_f32(value: f32) -> i32 {
    value.round().to_i32().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::Slice;

    fn slice(min: i32, max: i32) -> Slice {
        Slice {
            min,
            max,
            level: max,
            enabled: true,
        }
    }

    #[test]
    fn ruler_positions_round_trip() {
        let slice = slice(-64, 320);
        for y in [-64, -1, 0, 63, 319, 320] {
            assert_eq!(slice.level_at(slice.fraction(y)), y, "{y}");
        }
    }

    #[test]
    fn positions_outside_the_ruler_clamp_to_its_ends() {
        let slice = slice(0, 24);
        assert_eq!(slice.level_at(-0.5), 0);
        assert_eq!(slice.level_at(1.7), 24);
    }
}
