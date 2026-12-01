//! Bundled UI assets (icons), compiled into the binary so the app never depends on install paths.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        &[$((concat!("icons/", $name, ".svg"), include_bytes!(concat!("../assets/icons/", $name, ".svg")))),*]
    };
}

const ICONS: &[(&str, &[u8])] = icons![
    "array",
    "bounds",
    "brush",
    "chevron-down",
    "chevron-right",
    "copy",
    "erase",
    "eyedropper",
    "fill",
    "layer-isolate",
    "layer-slice",
    "magic-select",
    "marquee",
    "mirror",
    "move",
    "orbit",
    "place",
    "protractor",
    "replace",
    "rotate",
    "ruler",
    "select",
    "settings",
    "x-ray",
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect())
    }
}
