//! `builtin/generated` item geometry: an extruded sprite, like vanilla's `ItemModelGenerator`.
//!
//! Each `layerN` texture yields a front (south) and back (north) quad spanning the model, 1/16
//! thick around z = 8, plus thin edge quads wherever an opaque texel borders a transparent one
//! (or the sprite edge). Edge quads are merged into runs along rows/columns. Unlike vanilla,
//! side quads face outwards (west on left edges, east on right edges).

use std::collections::BTreeMap;

use super::json::{Element, Face, ResolvedModel};
use crate::atlas::{Atlas, SpriteId};

const FRONT_Z: f32 = 8.5;
const BACK_Z: f32 = 7.5;

/// Builds elements for every consecutive `layer0`, `layer1`, … texture of `model`.
pub fn generate_elements(
    model: &ResolvedModel,
    atlas: &Atlas,
    problems: &mut Vec<String>,
) -> Vec<Element> {
    let mut elements = Vec::new();
    for layer in 0_i32..64 {
        let key = format!("layer{layer}");
        if !model.textures.contains_key(&key) {
            break;
        }
        let texture = format!("#{key}");
        let sprite = match model.resolve_texture(&texture) {
            Ok(location) => atlas.lookup(&location).unwrap_or(SpriteId::MISSING),
            Err(e) => {
                problems.push(e);
                SpriteId::MISSING
            }
        };
        let face = |uv: [f32; 4]| Face {
            uv: Some(uv),
            texture: texture.clone(),
            cullface: None,
            rotation: 0,
            tintindex: Some(layer),
        };
        let single = |name: &str, uv: [f32; 4]| -> BTreeMap<String, Face> {
            [(name.to_owned(), face(uv))].into()
        };
        elements.push(Element {
            from: [0.0, 0.0, BACK_Z],
            to: [16.0, 16.0, FRONT_Z],
            rotation: None,
            shade: true,
            faces: [
                ("south".to_owned(), face([0.0, 0.0, 16.0, 16.0])),
                ("north".to_owned(), face([16.0, 0.0, 0.0, 16.0])),
            ]
            .into(),
        });
        let mask = OpacityMask::new(atlas, sprite);
        let (sx, sy) = (
            16.0 / crate::u32_to_f32(mask.width),
            16.0 / crate::u32_to_f32(mask.height),
        );
        let fx = |x: u32| crate::u32_to_f32(x) * sx;
        let fy = |y: u32| crate::u32_to_f32(y) * sy;
        let edge = |from: [f32; 3], to: [f32; 3], faces| Element {
            from,
            to,
            rotation: None,
            shade: true,
            faces,
        };
        for (row, start, end) in mask.runs(Edge::Top) {
            let y = 16.0 - fy(row);
            elements.push(edge(
                [fx(start), y, BACK_Z],
                [fx(end), y, FRONT_Z],
                single(
                    "up",
                    [fx(start), fy(row), fx(end), fy(row.saturating_add(1))],
                ),
            ));
        }
        for (row, start, end) in mask.runs(Edge::Bottom) {
            let y = 16.0 - fy(row.saturating_add(1));
            elements.push(edge(
                [fx(start), y, BACK_Z],
                [fx(end), y, FRONT_Z],
                single(
                    "down",
                    [fx(start), fy(row), fx(end), fy(row.saturating_add(1))],
                ),
            ));
        }
        for (column, start, end) in mask.runs(Edge::Left) {
            let x = fx(column);
            let uv = [fx(column), fy(start), fx(column.saturating_add(1)), fy(end)];
            elements.push(edge(
                [x, 16.0 - fy(end), BACK_Z],
                [x, 16.0 - fy(start), FRONT_Z],
                single("west", uv),
            ));
        }
        for (column, start, end) in mask.runs(Edge::Right) {
            let x = fx(column.saturating_add(1));
            let uv = [fx(column), fy(start), fx(column.saturating_add(1)), fy(end)];
            elements.push(edge(
                [x, 16.0 - fy(end), BACK_Z],
                [x, 16.0 - fy(start), FRONT_Z],
                single("east", uv),
            ));
        }
    }
    elements
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

struct OpacityMask {
    width: u32,
    height: u32,
    opaque: Vec<bool>,
}

impl OpacityMask {
    fn new(atlas: &Atlas, sprite: SpriteId) -> Self {
        let info = atlas.sprite(sprite);
        let (width, height) = (info.width.max(1), info.height.max(1));
        let image = atlas.color_levels().first();
        let mut opaque = Vec::new();
        for y in 0..height {
            for x in 0..width {
                let alpha = image
                    .and_then(|i| {
                        i.get_pixel_checked(info.x.saturating_add(x), info.y.saturating_add(y))
                    })
                    .map_or(255, |p| p.0[3]);
                opaque.push(alpha != 0);
            }
        }
        Self {
            width,
            height,
            opaque,
        }
    }

    fn is_opaque(&self, x: i64, y: i64) -> bool {
        let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
            return false;
        };
        if x >= self.width || y >= self.height {
            return false;
        }
        let index = u64::from(y)
            .saturating_mul(u64::from(self.width))
            .saturating_add(u64::from(x));
        usize::try_from(index)
            .ok()
            .and_then(|i| self.opaque.get(i))
            .copied()
            .unwrap_or(false)
    }

    /// Merged runs of texels exposing `edge`: `(line, start, end_exclusive)` where `line` is the
    /// row (top/bottom) or column (left/right).
    fn runs(&self, edge: Edge) -> Vec<(u32, u32, u32)> {
        let horizontal = matches!(edge, Edge::Top | Edge::Bottom);
        let (lines, length) = if horizontal {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        };
        let mut runs = Vec::new();
        for line in 0..lines {
            let mut start = None;
            for pos in 0..=length {
                let (x, y) = if horizontal {
                    (i64::from(pos), i64::from(line))
                } else {
                    (i64::from(line), i64::from(pos))
                };
                let (nx, ny) = match edge {
                    Edge::Top => (x, y.saturating_sub(1)),
                    Edge::Bottom => (x, y.saturating_add(1)),
                    Edge::Left => (x.saturating_sub(1), y),
                    Edge::Right => (x.saturating_add(1), y),
                };
                let exposed = pos < length && self.is_opaque(x, y) && !self.is_opaque(nx, ny);
                match (exposed, start) {
                    (true, None) => start = Some(pos),
                    (false, Some(s)) => {
                        runs.push((line, s, pos));
                        start = None;
                    }
                    _ => {}
                }
            }
        }
        runs
    }
}
