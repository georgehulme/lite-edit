//! lite-edit: a viewer and editor for Litematica schematics.

mod theme;
mod window;

use gpui::{App, Application};

fn main() {
    Application::new().run(|cx: &mut App| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        match window::open_main_window(cx) {
            Ok(()) => cx.activate(true),
            Err(error) => {
                eprintln!("lite-edit: could not open the main window: {error:#}");
                cx.quit();
            }
        }
    });
}
