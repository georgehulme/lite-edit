//! Block tint colours: biome colormaps (fixed plains biome) and hard-coded block colours.

use image::RgbaImage;

use crate::diagnostic::Diagnostic;
use crate::pack::PackStack;

/// Plains temperature used for colormap lookups.
const TEMPERATURE: f32 = 0.8;
/// Plains downfall used for colormap lookups.
const DOWNFALL: f32 = 0.4;
const DEFAULT_GRASS: [u8; 3] = rgb(0x91_BD59);
const DEFAULT_FOLIAGE: [u8; 3] = rgb(0x77_AB2F);
const SPRUCE: [u8; 3] = rgb(0x61_9961);
const BIRCH: [u8; 3] = rgb(0x80_A755);
const WATER: [u8; 3] = rgb(0x3F_76E4);
const LILY_PAD: [u8; 3] = rgb(0x20_8030);
const ATTACHED_STEM: [u8; 3] = rgb(0xE0_C71C);

const fn rgb(c: u32) -> [u8; 3] {
    let [_, r, g, b] = c.to_be_bytes();
    [r, g, b]
}

/// Resolves tint colours for tinted quads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tints {
    grass: [u8; 3],
    foliage: [u8; 3],
}

impl Default for Tints {
    fn default() -> Self {
        Self {
            grass: DEFAULT_GRASS,
            foliage: DEFAULT_FOLIAGE,
        }
    }
}

impl Tints {
    /// Loads `colormap/grass.png` and `colormap/foliage.png` from the stack, falling back to
    /// vanilla plains colours (with a diagnostic) when missing or unreadable.
    pub fn from_stack(stack: &PackStack, diagnostics: &mut Vec<Diagnostic>) -> Self {
        let mut load = |name: &str| {
            let path = format!("assets/minecraft/textures/colormap/{name}.png");
            let image = stack.read(&path).and_then(|bytes| {
                image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).ok()
            });
            if image.is_none() {
                diagnostics.push(Diagnostic::warning(
                    &path,
                    "colormap missing or unreadable; using default plains colour",
                ));
            }
            image.map(|i| i.to_rgba8())
        };
        let grass = load("grass");
        let foliage = load("foliage");
        Self::from_colormaps(grass.as_ref(), foliage.as_ref())
    }

    /// Samples the given colormaps at the plains biome climate.
    #[must_use]
    pub fn from_colormaps(grass: Option<&RgbaImage>, foliage: Option<&RgbaImage>) -> Self {
        Self {
            grass: grass.and_then(sample_colormap).unwrap_or(DEFAULT_GRASS),
            foliage: foliage.and_then(sample_colormap).unwrap_or(DEFAULT_FOLIAGE),
        }
    }

    /// The plains grass colour.
    #[must_use]
    pub const fn grass(&self) -> [u8; 3] {
        self.grass
    }

    /// The plains foliage colour.
    #[must_use]
    pub const fn foliage(&self) -> [u8; 3] {
        self.foliage
    }

    /// The tint for a quad with `tint_index` on `block` (namespace optional), or `None` if the
    /// quad is untinted.
    #[must_use]
    pub fn tint(
        &self,
        block: &str,
        properties: &[(String, String)],
        tint_index: i32,
    ) -> Option<[u8; 3]> {
        if tint_index < 0 {
            return None;
        }
        let prop = |key: &str| {
            properties
                .iter()
                .find(|(k, _)| k == key)
                .and_then(|(_, v)| v.parse::<u8>().ok())
        };
        let name = block.strip_prefix("minecraft:").unwrap_or(block);
        match name {
            "grass_block" | "short_grass" | "grass" | "tall_grass" | "fern" | "large_fern"
            | "potted_fern" | "sugar_cane" | "bush" => Some(self.grass),
            "pink_petals" | "wildflowers" => (tint_index != 0).then_some(self.grass),
            "oak_leaves" | "jungle_leaves" | "acacia_leaves" | "dark_oak_leaves"
            | "mangrove_leaves" | "vine" => Some(self.foliage),
            "spruce_leaves" => Some(SPRUCE),
            "birch_leaves" => Some(BIRCH),
            "water" | "water_cauldron" | "bubble_column" => Some(WATER),
            "lily_pad" => Some(LILY_PAD),
            "attached_melon_stem" | "attached_pumpkin_stem" => Some(ATTACHED_STEM),
            "melon_stem" | "pumpkin_stem" => {
                let age = prop("age").unwrap_or(0).min(7);
                Some([
                    age.saturating_mul(32),
                    255_u8.saturating_sub(age.saturating_mul(8)),
                    age.saturating_mul(4),
                ])
            }
            "redstone_wire" => Some(redstone_color(prop("power").unwrap_or(0).min(15))),
            _ => None,
        }
    }
}

fn redstone_color(power: u8) -> [u8; 3] {
    let fraction = f32::from(power) / 15.0;
    let squared = fraction * fraction;
    let red = fraction.mul_add(0.6, if power > 0 { 0.4 } else { 0.3 });
    let green = squared.mul_add(0.7, -0.5).clamp(0.0, 1.0);
    let blue = squared.mul_add(0.6, -0.7).clamp(0.0, 1.0);
    [unit_to_u8(red), unit_to_u8(green), unit_to_u8(blue)]
}

fn unit_to_u8(v: f32) -> u8 {
    u8::try_from(crate::float_to_u32(f64::from(v) * 255.0)).unwrap_or(u8::MAX)
}

/// Minecraft's `GrassColor.get` / `FoliageColor.get` lookup, scaled to the image size.
fn sample_colormap(image: &RgbaImage) -> Option<[u8; 3]> {
    let temperature = f64::from(TEMPERATURE);
    let downfall = f64::from(DOWNFALL) * temperature;
    let column = crate::float_to_u32((1.0 - temperature) * 255.0);
    let row = crate::float_to_u32((1.0 - downfall) * 255.0);
    let px = column.checked_mul(image.width())? / 256;
    let py = row.checked_mul(image.height())? / 256;
    let [red, green, blue, _] = image.get_pixel_checked(px, py)?.0;
    Some([red, green, blue])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_plains_from_colormap() {
        let mut grass = RgbaImage::new(256, 256);
        grass.put_pixel(50, 173, image::Rgba([1, 2, 3, 255]));
        let tints = Tints::from_colormaps(Some(&grass), None);
        assert_eq!(tints.tint("minecraft:grass_block", &[], 0), Some([1, 2, 3]));
        assert_eq!(tints.tint("oak_leaves", &[], 0), Some(DEFAULT_FOLIAGE));
        assert_eq!(tints.tint("grass_block", &[], -1), None);
        assert_eq!(tints.tint("stone", &[], 0), None);
    }

    #[test]
    fn hard_coded_tints_follow_properties() {
        let tints = Tints::default();
        let power = |p: &str| vec![("power".to_owned(), p.to_owned())];
        assert_eq!(
            tints.tint("redstone_wire", &power("0"), 0),
            Some([76, 0, 0])
        );
        assert_eq!(
            tints.tint("redstone_wire", &power("15"), 0),
            Some([255, 50, 0])
        );
        assert_eq!(
            tints.tint("pumpkin_stem", &[("age".to_owned(), "7".to_owned())], 0),
            Some([224, 199, 28])
        );
        assert_eq!(tints.tint("water", &[], 0), Some([0x3F, 0x76, 0xE4]));
        assert_eq!(tints.tint("pink_petals", &[], 0), None);
    }
}
