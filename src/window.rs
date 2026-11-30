//! The main application window.

use gpui::{
    App, AppContext, Bounds, Context, IntoElement, Pixels, Render, Size, Styled, TitlebarOptions,
    Window, WindowBounds, WindowOptions, div, px, size,
};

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
    cx.open_window(options, |_window, cx| cx.new(|_cx| Folio))?;
    Ok(())
}

/// Root view of the main window. The folio regions (DESIGN.md §3) will be composed here.
struct Folio;

impl Render for Folio {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}
