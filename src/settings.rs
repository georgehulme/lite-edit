//! Persisted preferences (DESIGN.md §10), stored as TOML in the per-OS config folder:
//! `~/.config/lite-edit/settings.toml` on Linux, `~/Library/Application Support/lite-edit/` on
//! macOS, `%APPDATA%\lite-edit\config\` on Windows. User themes live in `themes/` beside it.

use std::path::PathBuf;

use gpui::App;
use serde::{Deserialize, Serialize};

use crate::status::{Severity, Status};
use crate::theme::ThemeChoice;

const FILE: &str = "settings.toml";

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Settings {
    /// `follow-system`, `vellum`, `deepslate`, `cyanotype` or `user:<theme file stem>`.
    theme: Option<String>,
}

const KNOWN_KEYS: [&str; 1] = ["theme"];

pub fn config_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "lite-edit").map(|dirs| dirs.config_dir().to_owned())
}

/// Reads the settings file and installs its choices. Problems go to the colophon.
pub fn load(cx: &mut App) {
    let Some(path) = config_dir().map(|dir| dir.join(FILE)) else {
        return;
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            Status::post(
                Severity::Warning,
                format!("Could not read {}: {error}", path.display()),
                cx,
            );
            return;
        }
    };
    let (settings, problems) = parse(&text);
    for problem in problems {
        Status::post(Severity::Warning, format!("{FILE}: {problem}"), cx);
    }
    if let Some(choice) = settings
        .theme
        .as_deref()
        .and_then(ThemeChoice::from_setting)
    {
        cx.set_global(choice);
    }
}

fn parse(text: &str) -> (Settings, Vec<String>) {
    let mut problems = Vec::new();
    let table = match text.parse::<toml::Table>() {
        Ok(table) => table,
        Err(error) => {
            problems.push(format!(
                "not valid TOML ({}); using defaults",
                error.message()
            ));
            return (Settings::default(), problems);
        }
    };
    for key in table
        .keys()
        .filter(|key| !KNOWN_KEYS.contains(&key.as_str()))
    {
        problems.push(format!("unknown setting \"{key}\" ignored"));
    }
    let theme = match table.get("theme") {
        None => None,
        Some(toml::Value::String(value)) if ThemeChoice::from_setting(value).is_some() => {
            Some(value.clone())
        }
        Some(value) => {
            problems.push(format!(
                "theme {value} is not a known theme; following the system"
            ));
            None
        }
    };
    (Settings { theme }, problems)
}

/// Writes the current choices. Called whenever a preference changes (changes apply live).
pub fn save(cx: &mut App) {
    let settings = Settings {
        theme: cx.try_global::<ThemeChoice>().map(ThemeChoice::to_setting),
    };
    if let Err(error) = write(&settings) {
        Status::post(
            Severity::Error,
            format!("Could not save preferences: {error}"),
            cx,
        );
    }
}

fn write(settings: &Settings) -> Result<(), String> {
    let dir = config_dir().ok_or("no configuration folder on this system")?;
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let text = toml::to_string(settings).map_err(|error| error.to_string())?;
    // Write beside the file and rename, so a crash never leaves a half-written settings file.
    let temporary = dir.join(format!("{FILE}.tmp"));
    std::fs::write(&temporary, text).map_err(|error| error.to_string())?;
    std::fs::rename(&temporary, dir.join(FILE)).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_toml() {
        let settings = Settings {
            theme: Some("user:night".to_owned()),
        };
        let text = toml::to_string(&settings).unwrap();
        assert_eq!(parse(&text), (settings, Vec::new()));
    }

    #[test]
    fn unknown_keys_and_bad_values_are_reported_not_fatal() {
        let (settings, problems) = parse("theme = \"sepia\"\nscale = 2\n");
        assert_eq!(settings, Settings::default());
        assert_eq!(problems.len(), 2, "{problems:?}");
    }

    #[test]
    fn invalid_toml_uses_defaults() {
        let (settings, problems) = parse("theme = ");
        assert_eq!(settings, Settings::default());
        assert_eq!(problems.len(), 1);
    }
}
