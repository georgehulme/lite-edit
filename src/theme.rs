//! Design tokens from DESIGN.md §4, §7, §8 and §12, installed as a GPUI global.
//!
//! Views read colours, spacing, type and motion from here and never use literal design values.

use std::time::Duration;

use gpui::{App, FontWeight, Global, Pixels, Rgba, SharedString, WindowAppearance, px, rgb};

/// Built-in themes (DESIGN.md §4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeName {
    Vellum,
    Deepslate,
    Cyanotype,
}

impl ThemeName {
    /// Vellum for light system appearance, Deepslate for dark.
    pub const fn for_appearance(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::Vellum,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::Deepslate,
        }
    }
}

/// Surfaces.
#[derive(Clone, Copy, Debug)]
pub struct Paper {
    pub base: Rgba,
    pub raised: Rgba,
    pub sunken: Rgba,
    pub plate: Rgba,
}

/// Lines and text.
#[derive(Clone, Copy, Debug)]
pub struct Ink {
    pub primary: Rgba,
    pub secondary: Rgba,
    pub faint: Rgba,
}

/// Colours that carry meaning. Each pigment has exactly one meaning (DESIGN.md §4.4).
#[derive(Clone, Copy, Debug)]
pub struct Pigment {
    /// Active tool, primary action, X axis.
    pub sanguine: Rgba,
    /// Selection, focus ring, links, Z axis.
    pub lapis: Rgba,
    /// Success, "placed", Y axis.
    pub verdigris: Rgba,
    /// Hover, highlights, warnings.
    pub glowstone: Rgba,
    /// Destructive actions, errors.
    pub nether: Rgba,
}

/// Spacing scale (DESIGN.md §12). Nothing outside this scale is used.
#[derive(Clone, Copy, Debug)]
pub struct Space {
    pub xxs: Pixels,
    pub xs: Pixels,
    pub sm: Pixels,
    pub md: Pixels,
    pub lg: Pixels,
    pub xl: Pixels,
    pub xxl: Pixels,
}

/// Corner radii (DESIGN.md §5).
#[derive(Clone, Copy, Debug)]
pub struct Radius {
    pub none: Pixels,
    pub input: Pixels,
}

/// Type faces and sizes (DESIGN.md §7).
#[derive(Clone, Debug)]
pub struct Font {
    pub display_family: SharedString,
    pub ui_family: SharedString,
    pub mono_family: SharedString,
    pub display_size: Pixels,
    pub ui_size: Pixels,
    pub help_size: Pixels,
    pub mono_size: Pixels,
    pub display_weight: FontWeight,
    pub body_weight: FontWeight,
    pub label_weight: FontWeight,
}

/// Animation durations (DESIGN.md §8). Easing is always ease-out.
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    pub press: Duration,
    pub fold: Duration,
    pub theme_change: Duration,
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub name: ThemeName,
    pub paper: Paper,
    pub ink: Ink,
    pub pigment: Pigment,
    pub space: Space,
    pub radius: Radius,
    pub font: Font,
    pub motion: Motion,
}

impl Global for Theme {}

impl Theme {
    pub fn builtin(name: ThemeName) -> Self {
        let (paper, ink, pigment) = match name {
            ThemeName::Vellum => vellum(),
            ThemeName::Deepslate => deepslate(),
            ThemeName::Cyanotype => cyanotype(),
        };
        Self {
            name,
            paper,
            ink,
            pigment,
            space: Space {
                xxs: px(2.0),
                xs: px(4.0),
                sm: px(8.0),
                md: px(12.0),
                lg: px(16.0),
                xl: px(24.0),
                xxl: px(32.0),
            },
            radius: Radius {
                none: px(0.0),
                input: px(2.0),
            },
            font: Font {
                display_family: "EB Garamond".into(),
                ui_family: "Alegreya Sans".into(),
                mono_family: "JetBrains Mono".into(),
                display_size: px(16.0),
                ui_size: px(13.0),
                help_size: px(12.0),
                mono_size: px(12.0),
                display_weight: FontWeight::SEMIBOLD,
                body_weight: FontWeight::NORMAL,
                label_weight: FontWeight::MEDIUM,
            },
            motion: Motion {
                press: Duration::from_millis(90),
                fold: Duration::from_millis(140),
                theme_change: Duration::from_millis(220),
            },
        }
    }

    /// Installs the theme matching the system appearance and redraws every window
    /// (DESIGN.md §13).
    ///
    /// The appearance must come from a [`gpui::Window`]: on X11, gpui 0.2.2 panics if
    /// `App::window_appearance` is called while the application is launching.
    pub fn follow_appearance(appearance: WindowAppearance, cx: &mut App) {
        let name = ThemeName::for_appearance(appearance);
        if cx
            .try_global::<Self>()
            .is_some_and(|theme| theme.name == name)
        {
            return;
        }
        cx.set_global(Self::builtin(name));
        cx.refresh_windows();
    }
}

fn vellum() -> (Paper, Ink, Pigment) {
    (
        Paper {
            base: rgb(0x00ED_E3CF),
            raised: rgb(0x00F4_ECDC),
            sunken: rgb(0x00E2_D5BC),
            plate: rgb(0x00D9_CDB4),
        },
        Ink {
            primary: rgb(0x002B_2118),
            secondary: rgb(0x005C_4B3B),
            faint: rgb(0x00A8_977F),
        },
        Pigment {
            sanguine: rgb(0x00A8_432F),
            lapis: rgb(0x002F_4F8F),
            verdigris: rgb(0x004E_8C7A),
            glowstone: rgb(0x00C9_962E),
            nether: rgb(0x007A_2430),
        },
    )
}

fn deepslate() -> (Paper, Ink, Pigment) {
    (
        Paper {
            base: rgb(0x0023_211F),
            raised: rgb(0x002D_2A27),
            sunken: rgb(0x001B_1A18),
            plate: rgb(0x0018_1716),
        },
        Ink {
            primary: rgb(0x00E6_DCC8),
            secondary: rgb(0x00B3_A68F),
            faint: rgb(0x005A_534A),
        },
        Pigment {
            sanguine: rgb(0x00D2_654C),
            lapis: rgb(0x006F_92D6),
            verdigris: rgb(0x006F_B8A2),
            glowstone: rgb(0x00E2_B54E),
            nether: rgb(0x00C2_4A57),
        },
    )
}

/// DESIGN.md §4.3 lists these values; everything beyond base paper and primary/faint ink is
/// provisional there too.
fn cyanotype() -> (Paper, Ink, Pigment) {
    (
        Paper {
            base: rgb(0x001F_3A5C),
            raised: rgb(0x0027_466D),
            sunken: rgb(0x0019_304D),
            plate: rgb(0x0017_2C47),
        },
        Ink {
            primary: rgb(0x00E8_EEF5),
            secondary: rgb(0x00B8_C7D9),
            faint: rgb(0x004F_6E92),
        },
        Pigment {
            sanguine: rgb(0x00F7_A48C),
            lapis: rgb(0x00A9_C4F0),
            verdigris: rgb(0x007F_D1B9),
            glowstone: rgb(0x00F2_C75C),
            nether: rgb(0x00F5_9AA3),
        },
    )
}
