//! Bundled typefaces (DESIGN.md §7). The app never relies on system fonts.

use std::borrow::Cow;

use gpui::App;

use crate::theme::Theme;

const BUNDLED: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/eb-garamond/EBGaramond-SemiBold.ttf"),
    include_bytes!("../assets/fonts/alegreya-sans/AlegreyaSans-Regular.ttf"),
    include_bytes!("../assets/fonts/alegreya-sans/AlegreyaSans-Medium.ttf"),
    include_bytes!("../assets/fonts/jetbrains-mono/JetBrainsMono-Regular.ttf"),
];

/// Registers the bundled fonts. Call before opening any window so the first frame uses them.
///
/// Failures are reported, not fatal: text falls back to gpui's default fonts.
pub fn register(cx: &App) -> Result<(), String> {
    cx.text_system()
        .add_fonts(BUNDLED.iter().map(|bytes| Cow::Borrowed(*bytes)).collect())
        .map_err(|error| format!("could not load bundled fonts: {error:#}"))
}

/// Checks that every theme font family resolves to a registered font.
pub fn check(cx: &App) -> Result<(), String> {
    let Some(theme) = cx.try_global::<Theme>() else {
        return Ok(());
    };
    let font = &theme.font;
    let available = cx.text_system().all_font_names();
    let missing: Vec<&str> = [&font.display_family, &font.ui_family, &font.mono_family]
        .into_iter()
        .map(AsRef::as_ref)
        .filter(|family| !available.iter().any(|name| name == family))
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("bundled fonts not found: {}", missing.join(", ")))
    }
}
