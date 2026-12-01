/// Which pass a block or sprite renders in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum RenderLayer {
    /// Fully opaque.
    #[default]
    Opaque,
    /// Alpha-tested, mipmapped (leaves).
    CutoutMipped,
    /// Alpha-tested without blending.
    Cutout,
    /// Alpha-blended.
    Translucent,
}

impl RenderLayer {
    /// Infers a layer from RGBA8 pixels: any partial alpha → translucent, any zero alpha →
    /// cutout, otherwise opaque.
    #[must_use]
    pub fn from_rgba(pixels: &[u8]) -> Self {
        let mut layer = Self::Opaque;
        for &[_, _, _, alpha] in pixels.as_chunks::<4>().0 {
            match alpha {
                255 => {}
                0 => layer = Self::Cutout,
                _ => return Self::Translucent,
            }
        }
        layer
    }

    /// Layers Minecraft hard-codes for specific blocks (namespace optional).
    #[must_use]
    pub fn block_override(block: &str) -> Option<Self> {
        let name = block.strip_prefix("minecraft:").unwrap_or(block);
        match name {
            "glass" | "glass_pane" => Some(Self::Cutout),
            "ice" | "frosted_ice" | "water" | "bubble_column" | "slime_block" | "honey_block"
            | "tinted_glass" | "nether_portal" => Some(Self::Translucent),
            _ if name.ends_with("_stained_glass") || name.ends_with("_stained_glass_pane") => {
                Some(Self::Translucent)
            }
            _ if name.ends_with("_leaves") => Some(Self::CutoutMipped),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_layer_from_alpha() {
        assert_eq!(
            RenderLayer::from_rgba(&[1, 2, 3, 255, 4, 5, 6, 255]),
            RenderLayer::Opaque
        );
        assert_eq!(
            RenderLayer::from_rgba(&[1, 2, 3, 255, 4, 5, 6, 0]),
            RenderLayer::Cutout
        );
        assert_eq!(
            RenderLayer::from_rgba(&[1, 2, 3, 0, 4, 5, 6, 128]),
            RenderLayer::Translucent
        );
    }

    #[test]
    fn overrides_known_blocks() {
        assert_eq!(
            RenderLayer::block_override("minecraft:glass"),
            Some(RenderLayer::Cutout)
        );
        assert_eq!(
            RenderLayer::block_override("red_stained_glass_pane"),
            Some(RenderLayer::Translucent)
        );
        assert_eq!(
            RenderLayer::block_override("oak_leaves"),
            Some(RenderLayer::CutoutMipped)
        );
        assert_eq!(RenderLayer::block_override("stone"), None);
    }
}
