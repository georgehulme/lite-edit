//! User themes (DESIGN.md §10): TOML files that override any colour token from DESIGN.md §4.
//!
//! ```toml
//! name = "Night Vellum"   # shown in Preferences; defaults to the file name
//! base = "deepslate"      # built-in to start from: vellum, deepslate or cyanotype
//!
//! [paper]
//! plate = "#101010"
//!
//! [pigment]
//! lapis = "#7FA2E6"
//! ```
//!
//! Anything missing or malformed falls back to the base theme token by token, and each problem
//! becomes a warning in the colophon. A bad file never stops the app.

use std::path::{Path, PathBuf};

use gpui::{App, Global, Rgba, SharedString, rgb};

use crate::status::{Severity, Status};
use crate::theme::{Theme, ThemeName};

/// A loaded user theme.
#[derive(Clone, Debug)]
pub struct UserTheme {
    pub stem: SharedString,
    pub label: SharedString,
    pub theme: Theme,
}

/// Every user theme found at startup.
#[derive(Default)]
pub struct UserThemes {
    pub themes: Vec<UserTheme>,
}

impl Global for UserThemes {}

impl UserThemes {
    pub fn get(&self, stem: &str) -> Option<&Theme> {
        self.themes
            .iter()
            .find(|theme| theme.stem == stem)
            .map(|theme| &theme.theme)
    }

    /// Loads every `*.toml` in the user's themes folder, reporting problems to the colophon.
    pub fn load(cx: &mut App) {
        let mut themes = Vec::new();
        let mut problems = Vec::new();
        if let Some(folder) = crate::settings::config_dir().map(|dir| dir.join("themes")) {
            for path in theme_files(&folder) {
                let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                    continue;
                };
                match std::fs::read_to_string(&path) {
                    Ok(text) => {
                        let (theme, label, file_problems) = parse(stem, &text);
                        problems.extend(
                            file_problems
                                .into_iter()
                                .map(|problem| format!("Theme {stem}.toml: {problem}")),
                        );
                        themes.push(UserTheme {
                            stem: SharedString::from(stem.to_owned()),
                            label,
                            theme,
                        });
                    }
                    Err(error) => problems.push(format!("Theme {stem}.toml: {error}")),
                }
            }
        }
        themes.sort_by(|a, b| a.label.cmp(&b.label));
        cx.set_global(Self { themes });
        for problem in problems {
            Status::post(Severity::Warning, problem, cx);
        }
    }
}

fn theme_files(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "toml")
        })
        .collect();
    files.sort();
    files
}

/// Parses a theme file. Returns the theme, its display label, and every problem found.
pub fn parse(stem: &str, text: &str) -> (Theme, SharedString, Vec<String>) {
    let mut problems = Vec::new();
    let table = match text.parse::<toml::Table>() {
        Ok(table) => table,
        Err(error) => {
            problems.push(format!("not valid TOML ({})", error.message()));
            toml::Table::new()
        }
    };

    let base = match table.get("base") {
        None => ThemeName::Vellum,
        Some(toml::Value::String(id)) => ThemeName::from_id(id).unwrap_or_else(|| {
            problems.push(format!("unknown base \"{id}\"; using vellum"));
            ThemeName::Vellum
        }),
        Some(_) => {
            problems.push("base must be a string".to_owned());
            ThemeName::Vellum
        }
    };
    let label = match table.get("name") {
        Some(toml::Value::String(name)) => SharedString::from(name.clone()),
        Some(_) => {
            problems.push("name must be a string".to_owned());
            SharedString::from(stem.to_owned())
        }
        None => SharedString::from(stem.to_owned()),
    };

    let mut theme = Theme::builtin(base);
    theme.id = SharedString::from(format!("user:{stem}"));
    for (key, value) in &table {
        match (key.as_str(), value) {
            ("name" | "base", _) => {}
            ("paper", toml::Value::Table(tokens)) => {
                let paper = &mut theme.paper;
                apply(
                    key,
                    tokens,
                    &mut problems,
                    &mut [
                        ("base", &mut paper.base),
                        ("raised", &mut paper.raised),
                        ("sunken", &mut paper.sunken),
                        ("plate", &mut paper.plate),
                    ],
                );
            }
            ("ink", toml::Value::Table(tokens)) => {
                let ink = &mut theme.ink;
                apply(
                    key,
                    tokens,
                    &mut problems,
                    &mut [
                        ("primary", &mut ink.primary),
                        ("secondary", &mut ink.secondary),
                        ("faint", &mut ink.faint),
                    ],
                );
            }
            ("pigment", toml::Value::Table(tokens)) => {
                let pigment = &mut theme.pigment;
                apply(
                    key,
                    tokens,
                    &mut problems,
                    &mut [
                        ("sanguine", &mut pigment.sanguine),
                        ("lapis", &mut pigment.lapis),
                        ("verdigris", &mut pigment.verdigris),
                        ("glowstone", &mut pigment.glowstone),
                        ("nether", &mut pigment.nether),
                    ],
                );
            }
            ("paper" | "ink" | "pigment", _) => problems.push(format!("[{key}] must be a table")),
            _ => problems.push(format!("unknown key \"{key}\" ignored")),
        }
    }
    (theme, label, problems)
}

fn apply(
    group: &str,
    tokens: &toml::Table,
    problems: &mut Vec<String>,
    slots: &mut [(&str, &mut Rgba)],
) {
    for (key, value) in tokens {
        let Some((_, slot)) = slots.iter_mut().find(|(name, _)| name == key) else {
            problems.push(format!("unknown token {group}.{key} ignored"));
            continue;
        };
        match value.as_str().and_then(parse_hex) {
            Some(colour) => **slot = colour,
            None => problems.push(format!(
                "{group}.{key} must be a colour like \"#2B2118\"; kept the base colour"
            )),
        }
    }
}

fn parse_hex(text: &str) -> Option<Rgba> {
    let hex = text.strip_prefix('#')?;
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().map(rgb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_tokens_and_keeps_the_rest_from_the_base() {
        let (theme, label, problems) = parse(
            "night",
            "name = \"Night\"\nbase = \"deepslate\"\n[paper]\nplate = \"#101010\"\n",
        );
        let deepslate = Theme::builtin(ThemeName::Deepslate);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(label.as_ref(), "Night");
        assert_eq!(theme.id.as_ref(), "user:night");
        assert_eq!(theme.paper.plate, rgb(0x0010_1010));
        assert_eq!(theme.paper.base, deepslate.paper.base);
        assert_eq!(theme.pigment.lapis, deepslate.pigment.lapis);
    }

    #[test]
    fn bad_values_fall_back_per_token_and_are_reported() {
        let (theme, label, problems) = parse(
            "odd",
            "base = \"sepia\"\nglow = 1\n[ink]\nprimary = \"red\"\nsecondary = \"#000000\"\nshadow = \"#111111\"\n",
        );
        let vellum = Theme::builtin(ThemeName::Vellum);
        assert_eq!(label.as_ref(), "odd");
        assert_eq!(theme.ink.primary, vellum.ink.primary);
        assert_eq!(theme.ink.secondary, rgb(0));
        assert_eq!(problems.len(), 4, "{problems:?}");
    }

    #[test]
    fn invalid_toml_yields_the_base_theme_with_one_problem() {
        let (theme, _, problems) = parse("broken", "[paper\n");
        assert_eq!(
            theme.paper.base,
            Theme::builtin(ThemeName::Vellum).paper.base
        );
        assert_eq!(problems.len(), 1);
    }
}
