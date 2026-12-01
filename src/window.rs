//! The main application window.

use std::path::PathBuf;

use gpui::{
    App, AppContext, Bounds, Pixels, Size, TitlebarOptions, WindowBounds, WindowOptions, px, size,
};

use crate::folio::Folio;
use crate::theme::Theme;

/// Identifies the app to the desktop environment (Wayland app id, X11 window class).
const APP_ID: &str = "lite-edit";
const TITLE: &str = "lite-edit";
/// DESIGN.md §3 uses a 1440px-wide window as its reference layout.
const DEFAULT_SIZE: Size<Pixels> = size(px(1440.0), px(900.0));
const MIN_SIZE: Size<Pixels> = size(px(960.0), px(600.0));

/// Opens the main window, centred on the primary display.
pub fn open_main_window(open: Option<PathBuf>, cx: &mut App) -> gpui::Result<()> {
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
        cx.new(|cx| Folio::new(window, open, cx))
    })?;
    Ok(())
}
