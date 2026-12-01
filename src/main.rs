//! lite-edit: a viewer and editor for Litematica schematics.

mod assets;
mod folio;
mod fonts;
mod plate;
mod scene_loader;
mod settings;
mod status;
mod theme;
mod tools;
mod ui;
mod user_themes;
mod window;
mod workspace;

use gpui::{App, Application, KeyBinding};

use crate::status::{Severity, Status};

fn main() {
    Application::new()
        .with_assets(assets::Assets)
        .run(|cx: &mut App| {
            Status::init(cx);
            user_themes::UserThemes::load(cx);
            settings::load(cx);
            tools::init(cx);
            folio::strata::Slice::init(cx);
            plate::init(cx);
            ui::text_input::init(cx);
            let (preferences, open, save, save_as, undo, redo) = if cfg!(target_os = "macos") {
                (
                    "cmd-,",
                    "cmd-o",
                    "cmd-s",
                    "cmd-shift-s",
                    "cmd-z",
                    "cmd-shift-z",
                )
            } else {
                (
                    "ctrl-,",
                    "ctrl-o",
                    "ctrl-s",
                    "ctrl-shift-s",
                    "ctrl-z",
                    "ctrl-shift-z",
                )
            };
            cx.bind_keys([
                KeyBinding::new(
                    preferences,
                    folio::TogglePreferences,
                    Some(tools::KEY_CONTEXT),
                ),
                KeyBinding::new(open, folio::Open, Some(tools::KEY_CONTEXT)),
                KeyBinding::new(save, folio::Save, Some(tools::KEY_CONTEXT)),
                KeyBinding::new(save_as, folio::SaveAs, Some(tools::KEY_CONTEXT)),
                KeyBinding::new(undo, folio::Undo, Some(tools::KEY_CONTEXT)),
                KeyBinding::new(redo, folio::Redo, Some(tools::KEY_CONTEXT)),
            ]);
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            if let Err(problem) = fonts::register(cx) {
                Status::post(Severity::Warning, problem, cx);
            }
            let open = std::env::args_os().nth(1).map(std::path::PathBuf::from);
            match window::open_main_window(open, cx) {
                Ok(()) => {
                    if let Err(problem) = fonts::check(cx) {
                        Status::post(Severity::Warning, problem, cx);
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
