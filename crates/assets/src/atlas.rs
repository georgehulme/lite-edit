//! Texture atlas stitching with mip levels and `LabPBR` companion atlases.

use std::collections::{BTreeSet, HashMap};

use image::{RgbaImage, imageops};
use serde_json::Value;

use crate::diagnostic::Diagnostic;
use crate::location::ResourceLocation;
use crate::pack::PackStack;
use crate::render_layer::RenderLayer;

/// Number of mip levels including the base level.
pub const MIP_LEVELS: usize = 4;
/// Largest allowed atlas edge in pixels.
pub const MAX_ATLAS_SIZE: u32 = 8192;
/// Border around each sprite, filled by edge extrusion, so mip levels do not bleed.
const GUTTER: u32 = 1 << (MIP_LEVELS - 1);
/// Sprite cells are aligned to this so every mip level stays within its cell.
const ALIGN: u32 = 1 << (MIP_LEVELS - 1);
/// Neutral `LabPBR` normal map texel (flat normal, full AO, no height).
const NEUTRAL_NORMAL: [u8; 4] = [128, 128, 255, 255];
/// Neutral `LabPBR` specular texel (rough, dielectric, non-emissive).
const NEUTRAL_SPECULAR: [u8; 4] = [0, 0, 0, 0];

/// Index of a sprite in an [`Atlas`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SpriteId(pub u32);

impl SpriteId {
    /// The magenta/black placeholder sprite, always present.
    pub const MISSING: Self = Self(0);
}

/// One frame entry of an animation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnimationFrame {
    /// Frame index within the source image.
    pub index: u32,
    /// Duration in game ticks.
    pub time: u32,
}

/// Animation metadata from `.png.mcmeta` (only the first frame is stitched for now).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimationInfo {
    /// Frame size in pixels.
    pub frame_width: u32,
    /// Frame size in pixels.
    pub frame_height: u32,
    /// Number of frames in the source image.
    pub frame_count: u32,
    /// Default ticks per frame.
    pub frametime: u32,
    /// Explicit frame order, or all frames in order if the mcmeta listed none.
    pub frames: Vec<AnimationFrame>,
    /// Whether frames are interpolated.
    pub interpolate: bool,
}

/// A placed sprite.
#[derive(Debug, Clone, PartialEq)]
pub struct Sprite {
    /// Texture location, e.g. `minecraft:block/stone`.
    pub name: ResourceLocation,
    /// Left edge in base-level pixels.
    pub x: u32,
    /// Top edge in base-level pixels.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `[u0, v0, u1, v1]` in normalized atlas coordinates.
    pub uv: [f32; 4],
    /// Layer inferred from the sprite's alpha channel.
    pub layer: RenderLayer,
    /// Animation metadata, if any.
    pub animation: Option<AnimationInfo>,
    /// Whether a `_n` normal map was found.
    pub has_normal: bool,
    /// Whether a `_s` specular map was found.
    pub has_specular: bool,
}

impl Sprite {
    /// Maps model UV coordinates (0..16) into atlas space.
    #[must_use]
    pub fn map_uv(&self, u: f32, v: f32) -> [f32; 2] {
        let [u0, v0, u1, v1] = self.uv;
        [
            (u / 16.0).mul_add(u1 - u0, u0),
            (v / 16.0).mul_add(v1 - v0, v0),
        ]
    }
}

/// Source images for one sprite.
#[derive(Debug, Clone)]
pub struct SpriteImage {
    /// Texture location.
    pub name: ResourceLocation,
    /// Colour (first animation frame).
    pub color: RgbaImage,
    /// `LabPBR` normal map, same size as `color`.
    pub normal: Option<RgbaImage>,
    /// `LabPBR` specular map, same size as `color`.
    pub specular: Option<RgbaImage>,
    /// Animation metadata.
    pub animation: Option<AnimationInfo>,
}

/// Errors building an atlas.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AtlasError {
    /// The sprites do not fit into a [`MAX_ATLAS_SIZE`]² atlas.
    #[error("{sprites} sprites need more than a {max}x{max} atlas")]
    TooLarge {
        /// Number of sprites.
        sprites: usize,
        /// The size limit.
        max: u32,
    },
}

/// A stitched atlas with colour, normal and specular layers, each with [`MIP_LEVELS`] levels.
#[derive(Debug, Clone)]
pub struct Atlas {
    width: u32,
    height: u32,
    sprites: Vec<Sprite>,
    index: HashMap<ResourceLocation, SpriteId>,
    color: Vec<RgbaImage>,
    normal: Vec<RgbaImage>,
    specular: Vec<RgbaImage>,
}

impl Atlas {
    /// Loads the given textures (`minecraft:block/stone` → `textures/block/stone.png`) from the
    /// stack and stitches them. Missing or broken textures are diagnosed and left out, so lookups
    /// fall back to [`SpriteId::MISSING`].
    ///
    /// # Errors
    /// Returns [`AtlasError::TooLarge`] if the sprites do not fit.
    pub fn build(
        stack: &PackStack,
        textures: impl IntoIterator<Item = ResourceLocation>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Result<Self, AtlasError> {
        let unique: BTreeSet<ResourceLocation> = textures.into_iter().collect();
        let permutations = PalettedPermutations::from_stack(stack, diagnostics);
        let images = unique
            .into_iter()
            .filter_map(|name| load_sprite(stack, name, &permutations, diagnostics))
            .collect();
        Self::from_images(images)
    }

    /// Stitches already-decoded sprites. A placeholder is added as [`SpriteId::MISSING`].
    ///
    /// # Errors
    /// Returns [`AtlasError::TooLarge`] if the sprites do not fit.
    pub fn from_images(images: Vec<SpriteImage>) -> Result<Self, AtlasError> {
        let mut images = images;
        images.insert(0, missing_sprite());
        let cells: Vec<(u32, u32)> = images
            .iter()
            .map(|i| (cell_extent(i.color.width()), cell_extent(i.color.height())))
            .collect();
        let (size, origins) = pack(&cells).ok_or(AtlasError::TooLarge {
            sprites: images.len(),
            max: MAX_ATLAS_SIZE,
        })?;

        let mut color = RgbaImage::new(size, size);
        let mut normal = RgbaImage::from_pixel(size, size, image::Rgba(NEUTRAL_NORMAL));
        let mut specular = RgbaImage::from_pixel(size, size, image::Rgba(NEUTRAL_SPECULAR));
        let mut sprites = Vec::with_capacity(images.len());
        let mut index = HashMap::new();
        for (i, (image, (&(cx, cy), &(cw, ch)))) in images
            .into_iter()
            .zip(origins.iter().zip(&cells))
            .enumerate()
        {
            blit_extruded(&mut color, &image.color, cx, cy, cw, ch);
            if let Some(n) = &image.normal {
                blit_extruded(&mut normal, n, cx, cy, cw, ch);
            }
            if let Some(s) = &image.specular {
                blit_extruded(&mut specular, s, cx, cy, cw, ch);
            }
            let (x, y) = (cx.saturating_add(GUTTER), cy.saturating_add(GUTTER));
            let (w, h) = image.color.dimensions();
            let inv = 1.0 / crate::u32_to_f32(size);
            let id = SpriteId(u32::try_from(i).unwrap_or(u32::MAX));
            index.entry(image.name.clone()).or_insert(id);
            sprites.push(Sprite {
                uv: [
                    crate::u32_to_f32(x) * inv,
                    crate::u32_to_f32(y) * inv,
                    crate::u32_to_f32(x.saturating_add(w)) * inv,
                    crate::u32_to_f32(y.saturating_add(h)) * inv,
                ],
                name: image.name,
                x,
                y,
                width: w,
                height: h,
                layer: RenderLayer::from_rgba(image.color.as_raw()),
                animation: image.animation,
                has_normal: image.normal.is_some(),
                has_specular: image.specular.is_some(),
            });
        }

        let cell_rects: Vec<_> = origins
            .iter()
            .zip(&cells)
            .map(|(&(x, y), &(w, h))| (x, y, w, h))
            .collect();
        let cutout: Vec<bool> = sprites
            .iter()
            .map(|s| matches!(s.layer, RenderLayer::Cutout | RenderLayer::CutoutMipped))
            .collect();
        Ok(Self {
            width: size,
            height: size,
            color: build_mips(color, &cell_rects, &cutout, true),
            normal: build_mips(normal, &cell_rects, &[], false),
            specular: build_mips(specular, &cell_rects, &[], false),
            sprites,
            index,
        })
    }

    /// Atlas width in pixels at level 0.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Atlas height in pixels at level 0.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// All sprites, indexed by [`SpriteId`].
    #[must_use]
    pub fn sprites(&self) -> &[Sprite] {
        &self.sprites
    }

    /// Looks up a sprite by texture location.
    #[must_use]
    pub fn lookup(&self, name: &ResourceLocation) -> Option<SpriteId> {
        self.index.get(name).copied()
    }

    /// The sprite for `id`, or the placeholder if out of range.
    #[must_use]
    pub fn sprite(&self, id: SpriteId) -> &Sprite {
        usize::try_from(id.0)
            .ok()
            .and_then(|i| self.sprites.get(i))
            .or_else(|| self.sprites.first())
            .unwrap_or_else(|| missing_placeholder_ref())
    }

    /// Colour mip chain, level 0 first (RGBA8, straight alpha).
    #[must_use]
    pub fn color_levels(&self) -> &[RgbaImage] {
        &self.color
    }

    /// `LabPBR` normal mip chain (same layout as colour).
    #[must_use]
    pub fn normal_levels(&self) -> &[RgbaImage] {
        &self.normal
    }

    /// `LabPBR` specular mip chain (same layout as colour).
    #[must_use]
    pub fn specular_levels(&self) -> &[RgbaImage] {
        &self.specular
    }
}

fn missing_placeholder_ref() -> &'static Sprite {
    static PLACEHOLDER: std::sync::OnceLock<Sprite> = std::sync::OnceLock::new();
    PLACEHOLDER.get_or_init(|| Sprite {
        name: ResourceLocation::new("lite-edit", "missing"),
        x: 0,
        y: 0,
        width: 0,
        height: 0,
        uv: [0.0; 4],
        layer: RenderLayer::Opaque,
        animation: None,
        has_normal: false,
        has_specular: false,
    })
}

/// The 16×16 magenta/black checkerboard placeholder.
fn missing_sprite() -> SpriteImage {
    let color = RgbaImage::from_fn(16, 16, |x, y| {
        if (x < 8) == (y < 8) {
            image::Rgba([248, 0, 248, 255])
        } else {
            image::Rgba([0, 0, 0, 255])
        }
    });
    SpriteImage {
        name: ResourceLocation::new("lite-edit", "missing"),
        color,
        normal: None,
        specular: None,
        animation: None,
    }
}

const fn cell_extent(size: u32) -> u32 {
    size.saturating_add(GUTTER.saturating_mul(2))
        .div_ceil(ALIGN)
        .saturating_mul(ALIGN)
}

/// Shelf-packs cells into the smallest power-of-two square that fits. Returns the size and the
/// cell origins in input order.
fn pack(cells: &[(u32, u32)]) -> Option<(u32, Vec<(u32, u32)>)> {
    let mut order: Vec<usize> = (0..cells.len()).collect();
    order.sort_by_key(|&i| {
        cells
            .get(i)
            .map(|&(w, h)| (std::cmp::Reverse(h), std::cmp::Reverse(w)))
    });
    let mut size = 16;
    while size <= MAX_ATLAS_SIZE {
        if let Some(origins) = try_pack(cells, &order, size) {
            return Some((size, origins));
        }
        size = size.checked_mul(2)?;
    }
    None
}

fn try_pack(cells: &[(u32, u32)], order: &[usize], size: u32) -> Option<Vec<(u32, u32)>> {
    let mut origins = vec![(0, 0); cells.len()];
    let (mut x, mut y, mut shelf) = (0_u32, 0_u32, 0_u32);
    for &i in order {
        let &(w, h) = cells.get(i)?;
        if w > size {
            return None;
        }
        if x.checked_add(w)? > size {
            y = y.checked_add(shelf)?;
            x = 0;
            shelf = 0;
        }
        if y.checked_add(h)? > size {
            return None;
        }
        *origins.get_mut(i)? = (x, y);
        x = x.checked_add(w)?;
        shelf = shelf.max(h);
    }
    Some(origins)
}

/// Copies `src` into the cell at (`cx`, `cy`) offset by the gutter, clamping to edge pixels in the
/// gutter and alignment padding.
fn blit_extruded(dst: &mut RgbaImage, src: &RgbaImage, cx: u32, cy: u32, cw: u32, ch: u32) {
    let (sw, sh) = src.dimensions();
    if sw == 0 || sh == 0 {
        return;
    }
    for dy in 0..ch {
        let sy = dy.saturating_sub(GUTTER).min(sh.saturating_sub(1));
        for dx in 0..cw {
            let sx = dx.saturating_sub(GUTTER).min(sw.saturating_sub(1));
            if let (Some(p), Some(out)) = (
                src.get_pixel_checked(sx, sy),
                dst.get_pixel_mut_checked(cx.saturating_add(dx), cy.saturating_add(dy)),
            ) {
                *out = *p;
            }
        }
    }
}

/// Box-filters each cell independently. Colour levels use alpha-weighted colour; cutout sprites
/// get binary alpha (opaque when at least half the source texels are) so they stay alpha-tested.
fn build_mips(
    base: RgbaImage,
    cells: &[(u32, u32, u32, u32)],
    cutout: &[bool],
    alpha_weighted: bool,
) -> Vec<RgbaImage> {
    let mut levels = vec![base];
    for level in 1..MIP_LEVELS {
        let Some(prev) = levels.last() else { break };
        let shift = u32::try_from(level).unwrap_or(0);
        let mut next = RgbaImage::new((prev.width() / 2).max(1), (prev.height() / 2).max(1));
        for (i, &(x, y, w, h)) in cells.iter().enumerate() {
            let is_cutout = cutout.get(i).copied().unwrap_or(false);
            let (x, y, w, h) = (
                x.wrapping_shr(shift),
                y.wrapping_shr(shift),
                w.wrapping_shr(shift),
                h.wrapping_shr(shift),
            );
            for py in y..y.saturating_add(h) {
                for px in x..x.saturating_add(w) {
                    let texel = downsample(
                        prev,
                        px.saturating_mul(2),
                        py.saturating_mul(2),
                        alpha_weighted,
                        is_cutout,
                    );
                    if let Some(out) = next.get_pixel_mut_checked(px, py) {
                        *out = image::Rgba(texel);
                    }
                }
            }
        }
        levels.push(next);
    }
    levels
}

fn downsample(src: &RgbaImage, x: u32, y: u32, alpha_weighted: bool, cutout: bool) -> [u8; 4] {
    let samples = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(dx, dy)| {
        src.get_pixel_checked(x.saturating_add(dx), y.saturating_add(dy))
            .map_or([0; 4], |p| p.0)
    });
    let mut sum = [0_u32; 4];
    let mut weighted = [0_u32; 3];
    for texel in samples {
        let alpha = u32::from(texel[3]);
        for (channel, value) in texel.iter().enumerate() {
            if let Some(s) = sum.get_mut(channel) {
                *s = s.saturating_add(u32::from(*value));
            }
            if let Some(w) = weighted.get_mut(channel) {
                *w = w.saturating_add(u32::from(*value).saturating_mul(alpha));
            }
        }
    }
    let alpha_sum = sum[3];
    let rgb = if alpha_weighted && alpha_sum > 0 {
        weighted.map(|c| c.checked_div(alpha_sum).unwrap_or(0))
    } else {
        [sum[0], sum[1], sum[2]].map(|c| c / 4)
    };
    let alpha = if cutout {
        if alpha_sum >= 2 * 255 { 255 } else { 0 }
    } else {
        alpha_sum / 4
    };
    let to_u8 = |v: u32| u8::try_from(v).unwrap_or(u8::MAX);
    [to_u8(rgb[0]), to_u8(rgb[1]), to_u8(rgb[2]), to_u8(alpha)]
}

fn decode_png(bytes: &[u8]) -> Option<RgbaImage> {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()
        .map(|i| i.to_rgba8())
}

fn load_sprite(
    stack: &PackStack,
    name: ResourceLocation,
    permutations: &[PalettedPermutations],
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<SpriteImage> {
    let subject = format!("texture {name}");
    let full = match stack.read_resource(&name, "textures", ".png") {
        Some(bytes) => {
            let Some(image) = decode_png(&bytes) else {
                diagnostics.push(Diagnostic::error(subject, "texture is not a readable PNG"));
                return None;
            };
            image
        }
        None => match permutations.iter().find_map(|p| p.generate(stack, &name)) {
            Some(Ok(image)) => image,
            Some(Err(e)) => {
                diagnostics.push(Diagnostic::error(subject, e));
                return None;
            }
            None => {
                diagnostics.push(Diagnostic::error(subject, "texture not found"));
                return None;
            }
        },
    };
    let animation = stack
        .read_resource(&name, "textures", ".png.mcmeta")
        .and_then(|meta| match crate::parse_json(&meta) {
            Ok(v) => parse_animation(&v, full.width(), full.height()),
            Err(e) => {
                diagnostics.push(Diagnostic::warning(
                    format!("texture {name}"),
                    format!("unreadable .png.mcmeta: {e}"),
                ));
                None
            }
        });
    let (fw, fh, first) = animation.as_ref().map_or_else(
        || (full.width(), full.height(), 0),
        |a| {
            (
                a.frame_width,
                a.frame_height,
                a.frames.first().map_or(0, |f| f.index),
            )
        },
    );
    let color = crop_frame(&full, fw, fh, first);
    let companion = |suffix: &str| {
        let bytes = stack.read_resource(&name.with_suffix(suffix), "textures", ".png")?;
        let mut img = decode_png(&bytes)?;
        if img.dimensions() != full.dimensions() {
            img = imageops::resize(
                &img,
                full.width(),
                full.height(),
                imageops::FilterType::Nearest,
            );
        }
        Some(crop_frame(&img, fw, fh, first))
    };
    let normal = companion("_n");
    let specular = companion("_s");
    Some(SpriteImage {
        name,
        color,
        normal,
        specular,
        animation,
    })
}

/// A `paletted_permutations` atlas source (armor trim textures etc.): sprites named
/// `<texture><separator><key>` are generated by recolouring `texture`, mapping each colour of
/// the `palette_key` image to the same-index colour of the permutation's palette image.
struct PalettedPermutations {
    textures: Vec<ResourceLocation>,
    separator: String,
    palette_key: ResourceLocation,
    permutations: Vec<(String, ResourceLocation)>,
}

impl PalettedPermutations {
    /// Collects the sources from every `atlases/*.json` in the stack.
    fn from_stack(stack: &PackStack, diagnostics: &mut Vec<Diagnostic>) -> Vec<Self> {
        let mut out = Vec::new();
        for atlas in stack.list_resources("atlases", ".json") {
            let Some(bytes) = stack.read_resource(&atlas, "atlases", ".json") else {
                continue;
            };
            let json = match crate::parse_json(&bytes) {
                Ok(v) => v,
                Err(e) => {
                    diagnostics.push(Diagnostic::warning(format!("atlas {atlas}"), e.to_string()));
                    continue;
                }
            };
            let sources = json
                .get("sources")
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
            for source in sources {
                let kind = source
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if kind.trim_start_matches("minecraft:") != "paletted_permutations" {
                    continue;
                }
                let location = |v: &Value| v.as_str().map(ResourceLocation::parse);
                let (Some(palette_key), Some(textures), Some(perms)) = (
                    source.get("palette_key").and_then(location),
                    source.get("textures").and_then(Value::as_array),
                    source.get("permutations").and_then(Value::as_object),
                ) else {
                    diagnostics.push(Diagnostic::warning(
                        format!("atlas {atlas}"),
                        "malformed paletted_permutations source",
                    ));
                    continue;
                };
                out.push(Self {
                    textures: textures.iter().filter_map(location).collect(),
                    separator: source
                        .get("separator")
                        .and_then(Value::as_str)
                        .unwrap_or("_")
                        .to_owned(),
                    palette_key,
                    permutations: perms
                        .iter()
                        .filter_map(|(k, v)| Some((k.clone(), location(v)?)))
                        .collect(),
                });
            }
        }
        out
    }

    /// Generates `name` if this source defines it.
    fn generate(
        &self,
        stack: &PackStack,
        name: &ResourceLocation,
    ) -> Option<Result<RgbaImage, String>> {
        let (texture, palette) = self.textures.iter().find_map(|texture| {
            self.permutations
                .iter()
                .find(|(key, _)| *name == texture.with_suffix(&format!("{}{key}", self.separator)))
                .map(|(_, palette)| (texture, palette))
        })?;
        let load = |location: &ResourceLocation| {
            // Newer packs keep palettes under `textures/palettes/`; older ones give
            // full texture paths.
            stack
                .read_resource(location, "textures", ".png")
                .or_else(|| stack.read_resource(location, "textures/palettes", ".png"))
                .and_then(|b| decode_png(&b))
                .ok_or_else(|| {
                    format!("paletted permutation input {location} is missing or unreadable")
                })
        };
        Some((|| {
            let mut base = load(texture)?;
            let key = load(&self.palette_key)?;
            let colors = load(palette)?;
            if key.pixels().len() != colors.pixels().len() {
                return Err(format!(
                    "palette {palette} does not match the size of {}",
                    self.palette_key
                ));
            }
            let map: HashMap<[u8; 3], [u8; 4]> = key
                .pixels()
                .zip(colors.pixels())
                .map(|(k, c)| ([k.0[0], k.0[1], k.0[2]], c.0))
                .collect();
            for pixel in base.pixels_mut() {
                let [r, g, b, a] = pixel.0;
                if a == 0 {
                    continue;
                }
                if let Some(&[nr, ng, nb, na]) = map.get(&[r, g, b]) {
                    let alpha = u16::from(a).saturating_mul(u16::from(na)) / 255;
                    pixel.0 = [nr, ng, nb, u8::try_from(alpha).unwrap_or(u8::MAX)];
                }
            }
            Ok(base)
        })())
    }
}

fn crop_frame(image: &RgbaImage, fw: u32, fh: u32, index: u32) -> RgbaImage {
    let columns = image.width().checked_div(fw).unwrap_or(1).max(1);
    let x = index.checked_rem(columns).unwrap_or(0).saturating_mul(fw);
    let y = index.checked_div(columns).unwrap_or(0).saturating_mul(fh);
    if x.saturating_add(fw) > image.width() || y.saturating_add(fh) > image.height() {
        return imageops::crop_imm(image, 0, 0, fw.min(image.width()), fh.min(image.height()))
            .to_image();
    }
    imageops::crop_imm(image, x, y, fw, fh).to_image()
}

fn parse_animation(meta: &Value, width: u32, height: u32) -> Option<AnimationInfo> {
    let anim = meta.get("animation")?;
    let num = |v: Option<&Value>| {
        v.and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    let (frame_width, frame_height) = match (num(anim.get("width")), num(anim.get("height"))) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, height),
        (None, Some(h)) => (width, h),
        (None, None) => {
            let side = width.min(height);
            (side, side)
        }
    };
    if frame_width == 0 || frame_height == 0 || frame_width > width || frame_height > height {
        return None;
    }
    let frame_count = width
        .checked_div(frame_width)
        .unwrap_or(0)
        .saturating_mul(height.checked_div(frame_height).unwrap_or(0));
    let frametime = num(anim.get("frametime")).unwrap_or(1).max(1);
    let all_frames = || {
        (0..frame_count)
            .map(|index| AnimationFrame {
                index,
                time: frametime,
            })
            .collect()
    };
    let listed = |list: &Vec<Value>| {
        list.iter()
            .filter_map(|f| match f {
                Value::Number(_) => num(Some(f)).map(|index| AnimationFrame {
                    index,
                    time: frametime,
                }),
                Value::Object(_) => num(f.get("index")).map(|index| AnimationFrame {
                    index,
                    time: num(f.get("time")).unwrap_or(frametime),
                }),
                _ => None,
            })
            .filter(|f| f.index < frame_count)
            .collect()
    };
    let frames = anim
        .get("frames")
        .and_then(Value::as_array)
        .map_or_else(all_frames, listed);
    Some(AnimationInfo {
        frame_width,
        frame_height,
        frame_count,
        frametime,
        frames,
        interpolate: anim
            .get("interpolate")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::PackKind;
    use crate::source::MemorySource;

    fn solid(name: &str, w: u32, h: u32, rgba: [u8; 4]) -> SpriteImage {
        SpriteImage {
            name: ResourceLocation::parse(name),
            color: RgbaImage::from_pixel(w, h, image::Rgba(rgba)),
            normal: None,
            specular: None,
            animation: None,
        }
    }

    fn png(img: &RgbaImage) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn packs_without_overlap_with_mips() {
        let images: Vec<_> = (0..40_u8)
            .map(|i| {
                solid(
                    &format!("block/t{i}"),
                    if i % 3 == 0 { 32 } else { 16 },
                    16,
                    [i, 0, 0, 255],
                )
            })
            .collect();
        let atlas = Atlas::from_images(images).unwrap();
        assert_eq!(atlas.color_levels().len(), MIP_LEVELS);
        assert_eq!(atlas.normal_levels().len(), MIP_LEVELS);
        assert_eq!(atlas.color_levels()[3].width(), atlas.width() / 8);
        let sprites = atlas.sprites();
        assert_eq!(sprites.len(), 41);
        for (i, a) in sprites.iter().enumerate() {
            assert!(a.x + a.width <= atlas.width() && a.y + a.height <= atlas.height());
            for b in &sprites[i + 1..] {
                // Sprites plus their gutters must not overlap.
                let disjoint = a.x + a.width + GUTTER <= b.x.saturating_sub(GUTTER)
                    || b.x + b.width + GUTTER <= a.x.saturating_sub(GUTTER)
                    || a.y + a.height + GUTTER <= b.y.saturating_sub(GUTTER)
                    || b.y + b.height + GUTTER <= a.y.saturating_sub(GUTTER);
                assert!(disjoint, "{:?} overlaps {:?}", a.name, b.name);
            }
        }
        let id = atlas.lookup(&ResourceLocation::parse("block/t5")).unwrap();
        let s = atlas.sprite(id);
        assert_eq!(
            atlas.color_levels()[0].get_pixel(s.x, s.y).0,
            [5, 0, 0, 255]
        );
        // Gutter is extruded from the edge texel.
        assert_eq!(
            atlas.color_levels()[0].get_pixel(s.x - 1, s.y - 1).0,
            [5, 0, 0, 255]
        );
        assert_eq!(
            atlas.color_levels()[2].get_pixel(s.x / 4, s.y / 4).0,
            [5, 0, 0, 255]
        );
    }

    #[test]
    fn too_many_sprites_is_an_error() {
        let images = vec![solid("block/huge", MAX_ATLAS_SIZE, 16, [0; 4])];
        assert!(matches!(
            Atlas::from_images(images),
            Err(AtlasError::TooLarge { .. })
        ));
    }

    #[test]
    fn cutout_mips_keep_binary_alpha_and_layers_are_inferred() {
        let mut leaf = RgbaImage::from_pixel(16, 16, image::Rgba([0, 200, 0, 255]));
        for x in 0..16 {
            leaf.put_pixel(x, 3, image::Rgba([0, 0, 0, 0]));
        }
        let images = vec![
            SpriteImage {
                name: ResourceLocation::parse("block/leaf"),
                color: leaf,
                normal: None,
                specular: None,
                animation: None,
            },
            solid("block/glassy", 16, 16, [255, 255, 255, 100]),
            solid("block/stone", 16, 16, [9, 9, 9, 255]),
        ];
        let atlas = Atlas::from_images(images).unwrap();
        let layer = |n: &str| {
            atlas
                .sprite(atlas.lookup(&ResourceLocation::parse(n)).unwrap())
                .layer
        };
        assert_eq!(layer("block/leaf"), RenderLayer::Cutout);
        assert_eq!(layer("block/glassy"), RenderLayer::Translucent);
        assert_eq!(layer("block/stone"), RenderLayer::Opaque);
        for level in atlas.color_levels() {
            let s = atlas.sprite(
                atlas
                    .lookup(&ResourceLocation::parse("block/leaf"))
                    .unwrap(),
            );
            let shift = (atlas.width() / level.width()).trailing_zeros();
            for y in (s.y >> shift)..((s.y + s.height) >> shift) {
                for x in (s.x >> shift)..((s.x + s.width) >> shift) {
                    let a = level.get_pixel(x, y).0[3];
                    assert!(
                        a == 0 || a == 255,
                        "partial alpha {a} at level shift {shift}"
                    );
                }
            }
        }
    }

    #[test]
    fn paletted_permutations_generate_recoloured_sprites() {
        let base = RgbaImage::from_fn(2, 1, |x, _| {
            image::Rgba(if x == 0 {
                [10, 10, 10, 255]
            } else {
                [0, 0, 0, 0]
            })
        });
        let key = RgbaImage::from_pixel(1, 1, image::Rgba([10, 10, 10, 255]));
        let gold = RgbaImage::from_pixel(1, 1, image::Rgba([250, 200, 0, 255]));
        let src = MemorySource::new("p")
            .with("assets/minecraft/textures/trims/items/boots_trim.png", png(&base))
            .with("assets/minecraft/textures/palettes/trim_base.png", png(&key))
            .with("assets/minecraft/textures/trim/gold.png", png(&gold))
            .with(
                "assets/minecraft/atlases/items.json",
                r#"{"sources": [{"type": "minecraft:paletted_permutations", "palette_key": "minecraft:trim_base",
                    "permutations": {"gold": "minecraft:trim/gold"}, "textures": ["minecraft:trims/items/boots_trim"]}]}"#,
            );
        let mut stack = PackStack::new(97);
        stack.push(Box::new(src), PackKind::Vanilla);
        let mut diags = Vec::new();
        let atlas = Atlas::build(
            &stack,
            [ResourceLocation::parse("trims/items/boots_trim_gold")],
            &mut diags,
        )
        .unwrap();
        assert_eq!(diags, Vec::new());
        let sprite = atlas.sprite(
            atlas
                .lookup(&ResourceLocation::parse("trims/items/boots_trim_gold"))
                .unwrap(),
        );
        assert_eq!(
            atlas.color_levels()[0].get_pixel(sprite.x, sprite.y).0,
            [250, 200, 0, 255]
        );
        assert_eq!(
            atlas.color_levels()[0].get_pixel(sprite.x + 1, sprite.y).0[3],
            0
        );
    }
    #[test]
    fn loads_animation_first_frame_and_pbr_companions() {
        let mut strip = RgbaImage::from_pixel(16, 32, image::Rgba([1, 1, 1, 255]));
        for y in 16..32 {
            for x in 0..16 {
                strip.put_pixel(x, y, image::Rgba([2, 2, 2, 255]));
            }
        }
        let normal = RgbaImage::from_pixel(16, 32, image::Rgba([10, 20, 30, 40]));
        let src = MemorySource::new("p")
            .with("assets/minecraft/textures/block/lava.png", png(&strip))
            .with(
                "assets/minecraft/textures/block/lava.png.mcmeta",
                r#"{"animation": {"frametime": 3, "frames": [1, {"index": 0, "time": 5}]}}"#,
            )
            .with("assets/minecraft/textures/block/lava_n.png", png(&normal))
            .with(
                "assets/minecraft/textures/block/stone.png",
                png(&RgbaImage::from_pixel(16, 16, image::Rgba([7, 7, 7, 255]))),
            );
        let mut stack = PackStack::new(15);
        stack.push(Box::new(src), PackKind::Vanilla);
        let mut diags = Vec::new();
        let names = ["block/lava", "block/stone", "block/absent"].map(ResourceLocation::parse);
        let atlas = Atlas::build(&stack, names, &mut diags).unwrap();
        assert_eq!(diags.len(), 1, "{diags:?}");
        assert!(
            atlas
                .lookup(&ResourceLocation::parse("block/absent"))
                .is_none()
        );

        let lava = atlas.sprite(
            atlas
                .lookup(&ResourceLocation::parse("block/lava"))
                .unwrap(),
        );
        assert_eq!((lava.width, lava.height), (16, 16));
        let anim = lava.animation.as_ref().unwrap();
        assert_eq!((anim.frame_count, anim.frametime), (2, 3));
        assert_eq!(
            anim.frames,
            vec![
                AnimationFrame { index: 1, time: 3 },
                AnimationFrame { index: 0, time: 5 }
            ]
        );
        assert_eq!(
            atlas.color_levels()[0].get_pixel(lava.x, lava.y).0,
            [2, 2, 2, 255],
            "first listed frame"
        );
        assert_eq!(
            atlas.normal_levels()[0].get_pixel(lava.x, lava.y).0,
            [10, 20, 30, 40]
        );
        assert_eq!(
            atlas.specular_levels()[0].get_pixel(lava.x, lava.y).0,
            NEUTRAL_SPECULAR
        );
        let stone = atlas.sprite(
            atlas
                .lookup(&ResourceLocation::parse("block/stone"))
                .unwrap(),
        );
        assert!(!stone.has_normal);
        assert_eq!(
            atlas.normal_levels()[0].get_pixel(stone.x, stone.y).0,
            NEUTRAL_NORMAL
        );
    }
}
