//! lite-edit: a viewer and editor for Litematica schematics.

mod fonts;
mod plate;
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
            Ok(()) => {
                // TODO(colophon): report through the colophon once it exists (DESIGN.md §2).
                if let Err(problem) = fonts::register(cx) {
                    eprintln!("lite-edit: {problem}");
                }
                cx.activate(true);
            }
            Err(error) => {
                eprintln!("lite-edit: could not open the main window: {error:#}");
                cx.quit();
            }
        }
    });
}
