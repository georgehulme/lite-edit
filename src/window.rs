//! The main application window.

use gpui::{
    App, AppContext, Bounds, Context, Entity, IntoElement, ParentElement, Pixels, Render, Size,
    Styled, Subscription, TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, size,
};

use crate::plate::Plate;
use crate::theme::Theme;

/// Identifies the app to the desktop environment (Wayland app id, X11 window class).
const APP_ID: &str = "lite-edit";
const TITLE: &str = "lite-edit";
/// DESIGN.md §3 uses a 1440px-wide window as its reference layout.
const DEFAULT_SIZE: Size<Pixels> = size(px(1440.0), px(900.0));
const MIN_SIZE: Size<Pixels> = size(px(960.0), px(600.0));

/// Opens the main window, centred on the primary display.
pub fn open_main_window(cx: &mut App) -> gpui::Result<()> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            DEFAULT_SIZE,
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some(TITLE.into()),
            ..TitlebarOptions::default()
        }),
        app_id: Some(APP_ID.to_owned()),
        window_min_size: Some(MIN_SIZE),
        ..WindowOptions::default()
    };
    cx.open_window(options, |window, cx| {
        Theme::follow_appearance(window.appearance(), cx);
        cx.new(|cx| Folio::new(window, cx))
    })?;
    Ok(())
}

/// Root view of the main window. The folio regions (DESIGN.md §3) will be composed here.
struct Folio {
    plate: Entity<Plate>,
    _appearance: Subscription,
}

impl Folio {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            Theme::follow_appearance(window.appearance(), cx);
        });
        Self {
            plate: cx.new(|cx| Plate::new(cx)),
            _appearance: appearance,
        }
    }
}

impl Render for Folio {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.global::<Theme>();
        div()
            .size_full()
            .bg(theme.paper.base)
            .text_color(theme.ink.primary)
            .font_family(theme.font.ui_family.clone())
            .text_size(theme.font.ui_size)
            .font_weight(theme.font.body_weight)
            .child(self.plate.clone())
    }
}
