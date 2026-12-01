//! Option labels from `lang/<locale>.lang` files (`option.NAME=Label`, `screen.NAME=...`,
//! `value.NAME.VALUE=...`, `option.NAME.comment=...`, `profile.NAME=...`, `prefix.`/`suffix.`).

use std::collections::BTreeMap;

use crate::properties::parse_properties;
use crate::source::PackFiles;

/// Translations for every locale in the pack.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lang {
    /// Locale (`en_US`, lower-case variants kept as written) → key → text.
    pub locales: BTreeMap<String, BTreeMap<String, String>>,
}

impl Lang {
    /// Loads every `lang/*.lang` file.
    #[must_use]
    pub fn load(files: &PackFiles) -> Self {
        let mut lang = Self::default();
        for path in files.list() {
            let Some(locale) = path
                .strip_prefix("lang/")
                .and_then(|name| name.strip_suffix(".lang"))
            else {
                continue;
            };
            if let Some(text) = files.read_text(&path) {
                lang.locales.insert(
                    locale.to_owned(),
                    parse_properties(&text)
                        .into_iter()
                        .map(|p| (p.key, p.value))
                        .collect(),
                );
            }
        }
        lang
    }

    /// Looks up `key` in `locale` (case-insensitive), falling back to `en_US`.
    #[must_use]
    pub fn get(&self, locale: &str, key: &str) -> Option<&str> {
        let find = |wanted: &str| {
            self.locales
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
                .and_then(|(_, entries)| entries.get(key))
        };
        find(locale).or_else(|| find("en_US")).map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn falls_back_to_english() {
        let files = PackFiles::from_memory([
            ("lang/en_US.lang", "option.A=Shadows\noption.B=Bloom"),
            ("lang/de_de.lang", "option.A=Schatten"),
        ]);
        let lang = Lang::load(&files);
        assert_eq!(lang.get("de_DE", "option.A"), Some("Schatten"));
        assert_eq!(lang.get("de_DE", "option.B"), Some("Bloom"));
        assert_eq!(lang.get("fr_FR", "option.C"), None);
    }
}
