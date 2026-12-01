//! Baking resolved models into block-space quads.

use super::json::{BuiltinKind, Direction, Element, Face, ResolvedModel};
use super::uvlock;
use super::{BakedModel, BakedQuad};
use crate::RenderLayer;
use crate::atlas::{Atlas, SpriteId};

const EPSILON: f32 = 1e-4;

/// Corner positions of a face, in Minecraft's `FaceInfo` order.
const fn face_corners(dir: Direction, from: [f32; 3], to: [f32; 3]) -> [[f32; 3]; 4] {
    let [x0, y0, z0] = from;
    let [x1, y1, z1] = to;
    match dir {
        Direction::Down => [[x0, y0, z1], [x0, y0, z0], [x1, y0, z0], [x1, y0, z1]],
        Direction::Up => [[x0, y1, z0], [x0, y1, z1], [x1, y1, z1], [x1, y1, z0]],
        Direction::North => [[x1, y1, z0], [x1, y0, z0], [x0, y0, z0], [x0, y1, z0]],
        Direction::South => [[x0, y1, z1], [x0, y0, z1], [x1, y0, z1], [x1, y1, z1]],
        Direction::West => [[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]],
        Direction::East => [[x1, y1, z1], [x1, y0, z1], [x1, y0, z0], [x1, y1, z0]],
    }
}

/// Minecraft's UV projection of a block-space point (0..16) onto a face.
fn project_uv(dir: Direction, [x, y, z]: [f32; 3]) -> [f32; 2] {
    match dir {
        Direction::Down => [x, 16.0 - z],
        Direction::Up => [x, z],
        Direction::North => [16.0 - x, 16.0 - y],
        Direction::South => [x, 16.0 - y],
        Direction::West => [z, 16.0 - y],
        Direction::East => [16.0 - z, 16.0 - y],
    }
}

fn default_uv(dir: Direction, from: [f32; 3], to: [f32; 3]) -> [f32; 4] {
    let [u0, v0] = project_uv(dir, from);
    let [u1, v1] = project_uv(dir, to);
    [u0.min(u1), v0.min(v1), u0.max(u1), v0.max(v1)]
}

fn rotate_element(
    point: [f32; 3],
    origin: [f32; 3],
    axis: usize,
    angle: f32,
    rescale: bool,
) -> [f32; 3] {
    let (sin, cos) = angle.to_radians().sin_cos();
    let [dx, dy, dz] = [
        point[0] - origin[0],
        point[1] - origin[1],
        point[2] - origin[2],
    ];
    let mut rotated = match axis {
        0 => [dx, dz.mul_add(-sin, dy * cos), dy.mul_add(sin, dz * cos)],
        1 => [dx.mul_add(cos, dz * sin), dy, (-dx).mul_add(sin, dz * cos)],
        _ => [dy.mul_add(-sin, dx * cos), dx.mul_add(sin, dy * cos), dz],
    };
    if rescale && cos.abs() > EPSILON {
        let scale = 1.0 / cos;
        for (i, v) in rotated.iter_mut().enumerate() {
            if i != axis {
                *v *= scale;
            }
        }
    }
    [
        rotated[0] + origin[0],
        rotated[1] + origin[1],
        rotated[2] + origin[2],
    ]
}

/// Applies the blockstate rotation (X first, then Y; 90° steps) about the block centre.
/// `centre` is 0.5 for positions in 0..1 and 0 for direction vectors.
fn rotate_variant(
    [mut x, mut y, mut z]: [f32; 3],
    rot_x: u16,
    rot_y: u16,
    centre: f32,
) -> [f32; 3] {
    for _ in 0..rot_x / 90 {
        (y, z) = (z, 2.0f32.mul_add(centre, -y));
    }
    for _ in 0..rot_y / 90 {
        (x, z) = (2.0f32.mul_add(centre, -z), x);
    }
    [x, y, z]
}

/// Settings from the blockstate variant.
#[derive(Debug, Clone, Copy)]
pub struct VariantTransform {
    pub x: u16,
    pub y: u16,
    pub uvlock: bool,
}

/// Bakes `model`; problems (missing textures etc.) are appended to `problems`.
pub fn bake(
    model: &ResolvedModel,
    transform: VariantTransform,
    atlas: &Atlas,
    problems: &mut Vec<String>,
) -> BakedModel {
    let sprite_for =
        |reference: &str, problems: &mut Vec<String>| match model.resolve_texture(reference) {
            Ok(location) if super::json::is_missingno(&location) => SpriteId::MISSING,
            Ok(location) => atlas.lookup(&location).unwrap_or_else(|| {
                problems.push(format!("texture {location} is missing"));
                SpriteId::MISSING
            }),
            Err(e) => {
                problems.push(e);
                SpriteId::MISSING
            }
        };
    let particle = if model.textures.contains_key("particle") {
        sprite_for("#particle", problems)
    } else {
        SpriteId::MISSING
    };
    let mut quads = Vec::new();
    let generated = (model.builtin == Some(BuiltinKind::Generated))
        .then(|| super::item::generate_elements(model, atlas, problems));
    for element in generated.as_deref().unwrap_or(&model.elements) {
        for (name, face) in &element.faces {
            let Some(dir) = Direction::from_name(name) else {
                problems.push(format!("unknown face {name}"));
                continue;
            };
            let sprite = sprite_for(&face.texture, problems);
            quads.push(bake_face(
                element, dir, face, transform, atlas, sprite, problems,
            ));
        }
    }
    let full_faces = full_faces(&quads, atlas);
    BakedModel {
        quads,
        ambient_occlusion: model.ambient_occlusion,
        full_faces,
        particle,
        builtin: model.builtin,
        display: model.display.clone(),
    }
}

fn bake_face(
    element: &Element,
    dir: Direction,
    face: &Face,
    transform: VariantTransform,
    atlas: &Atlas,
    sprite: SpriteId,
    problems: &mut Vec<String>,
) -> BakedQuad {
    let uv = face
        .uv
        .unwrap_or_else(|| default_uv(dir, element.from, element.to));
    let face_rotation = face.rotation.rem_euclid(360);
    let ([u0, v0, u1, v1], face_rotation) = if transform.uvlock {
        uvlock::recompute(uv, face_rotation, dir, transform.x, transform.y)
    } else {
        (uv, face_rotation)
    };
    let corners_uv = [[u0, v0], [u0, v1], [u1, v1], [u1, v0]];
    let shift = usize::try_from(face_rotation / 90).unwrap_or(0);
    let mut positions = face_corners(dir, element.from, element.to);
    let mut normal = dir.normal();
    if let Some(rotation) = &element.rotation {
        match rotation.steps() {
            Ok(steps) => {
                let rescale = rotation.rescale && steps.len() == 1;
                for (axis, angle) in steps {
                    positions =
                        positions.map(|p| rotate_element(p, rotation.origin, axis, angle, rescale));
                    normal = rotate_element(normal, [0.0; 3], axis, angle, false);
                }
            }
            Err(e) => problems.push(e),
        }
    }
    let positions =
        positions.map(|p| rotate_variant(p.map(|c| c / 16.0), transform.x, transform.y, 0.5));
    let normal = rotate_variant(normal, transform.x, transform.y, 0.0);
    let sprite_info = atlas.sprite(sprite);
    let uvs: [[f32; 2]; 4] = std::array::from_fn(|i| {
        let [u, v] = corners_uv
            .get(i.wrapping_add(shift) % 4)
            .copied()
            .unwrap_or_default();
        sprite_info.map_uv(u, v)
    });
    let cull_face = face
        .cullface
        .as_deref()
        .and_then(Direction::from_name)
        .map(|d| Direction::nearest(rotate_variant(d.normal(), transform.x, transform.y, 0.0)));
    BakedQuad {
        positions,
        uvs,
        normal,
        cull_face,
        tint_index: face.tintindex.filter(|&t| t >= 0),
        shade: element.shade,
        sprite,
    }
}

/// Which block faces are fully covered by opaque, axis-aligned quads lying on the boundary.
fn full_faces(quads: &[BakedQuad], atlas: &Atlas) -> u8 {
    let mut mask = 0;
    for dir in Direction::ALL {
        let (axis, boundary) = match dir {
            Direction::Down => (1, 0.0),
            Direction::Up => (1, 1.0),
            Direction::North => (2, 0.0),
            Direction::South => (2, 1.0),
            Direction::West => (0, 0.0),
            Direction::East => (0, 1.0),
        };
        let (a, b) = match axis {
            0 => (1, 2),
            1 => (0, 2),
            _ => (0, 1),
        };
        let mut grid = [0_u16; 16];
        for quad in quads {
            let n = dir.normal();
            let facing =
                quad.normal[0].mul_add(n[0], quad.normal[1].mul_add(n[1], quad.normal[2] * n[2]));
            let on_plane = quad
                .positions
                .iter()
                .all(|p| p.get(axis).is_some_and(|c| (c - boundary).abs() < EPSILON));
            if facing < 1.0 - EPSILON
                || !on_plane
                || atlas.sprite(quad.sprite).layer != RenderLayer::Opaque
            {
                continue;
            }
            let Some(rect) = axis_aligned_rect(&quad.positions, a, b) else {
                continue;
            };
            for (row, bits) in (0_u8..).zip(grid.iter_mut()) {
                let cb = (f32::from(row) + 0.5) / 16.0;
                if cb < rect[2] || cb > rect[3] {
                    continue;
                }
                for col in 0_u8..16 {
                    let ca = (f32::from(col) + 0.5) / 16.0;
                    if ca >= rect[0] && ca <= rect[1] {
                        *bits |= 1_u16.wrapping_shl(u32::from(col));
                    }
                }
            }
        }
        if grid.iter().all(|&r| r == u16::MAX) {
            mask |= dir.bit();
        }
    }
    mask
}

/// `[min_a, max_a, min_b, max_b]` if the quad is an axis-aligned rectangle on axes `a`/`b`.
fn axis_aligned_rect(positions: &[[f32; 3]; 4], a: usize, b: usize) -> Option<[f32; 4]> {
    let coord = |p: &[f32; 3], i: usize| p.get(i).copied().unwrap_or(f32::NAN);
    let (mut min_a, mut max_a, mut min_b, mut max_b) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for p in positions {
        min_a = min_a.min(coord(p, a));
        max_a = max_a.max(coord(p, a));
        min_b = min_b.min(coord(p, b));
        max_b = max_b.max(coord(p, b));
    }
    let near = |v: f32, x: f32| (v - x).abs() < EPSILON;
    let aligned = positions.iter().all(|p| {
        (near(coord(p, a), min_a) || near(coord(p, a), max_a))
            && (near(coord(p, b), min_b) || near(coord(p, b), max_b))
    });
    aligned.then_some([
        min_a - EPSILON,
        max_a + EPSILON,
        min_b - EPSILON,
        max_b + EPSILON,
    ])
}

/// A full cube using the placeholder sprite.
pub fn placeholder(atlas: &Atlas) -> BakedModel {
    let face = |name: &str| Face {
        uv: None,
        texture: "lite-edit:missing".to_owned(),
        cullface: Some(name.to_owned()),
        rotation: 0,
        tintindex: None,
    };
    let element = Element {
        from: [0.0; 3],
        to: [16.0; 3],
        rotation: None,
        shade: true,
        faces: ["down", "up", "north", "south", "west", "east"]
            .into_iter()
            .map(|n| (n.to_owned(), face(n)))
            .collect(),
    };
    let model = ResolvedModel {
        elements: vec![element],
        ambient_occlusion: true,
        ..ResolvedModel::default()
    };
    let mut ignored = Vec::new();
    bake(
        &model,
        VariantTransform {
            x: 0,
            y: 0,
            uvlock: false,
        },
        atlas,
        &mut ignored,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atlas::SpriteImage;
    use crate::location::ResourceLocation;

    fn atlas() -> Atlas {
        let color = image::RgbaImage::from_pixel(16, 16, image::Rgba([1, 2, 3, 255]));
        Atlas::from_images(vec![SpriteImage {
            name: ResourceLocation::parse("block/t"),
            color,
            normal: None,
            specular: None,
            animation: None,
        }])
        .unwrap()
    }

    /// Converts a baked atlas UV back to model UV space (0..16).
    fn model_uv(atlas: &Atlas, quad: &BakedQuad, i: usize) -> [f32; 2] {
        let [u0, v0, u1, v1] = atlas.sprite(quad.sprite).uv;
        let [u, v] = quad.uvs[i];
        [(u - u0) / (u1 - u0) * 16.0, (v - v0) / (v1 - v0) * 16.0]
    }

    fn model(from: [f32; 3], to: [f32; 3], faces: &[(&str, Option<[f32; 4]>)]) -> ResolvedModel {
        let faces = faces
            .iter()
            .map(|(name, uv)| {
                (
                    (*name).to_owned(),
                    Face {
                        uv: *uv,
                        texture: "block/t".to_owned(),
                        cullface: None,
                        rotation: 0,
                        tintindex: None,
                    },
                )
            })
            .collect();
        ResolvedModel {
            elements: vec![Element {
                from,
                to,
                rotation: None,
                shade: true,
                faces,
            }],
            ambient_occlusion: true,
            ..ResolvedModel::default()
        }
    }

    fn close(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
    }

    #[test]
    fn uvlock_on_default_uvs_is_world_aligned_for_all_rotations() {
        let atlas = atlas();
        let names = ["down", "up", "north", "south", "west", "east"];
        let faces: Vec<_> = names.iter().map(|n| (*n, None)).collect();
        let m = model([2.0, 3.0, 4.0], [9.0, 12.0, 15.0], &faces);
        for x in [0, 90, 180, 270] {
            for y in [0, 90, 180, 270] {
                let baked = bake(
                    &m,
                    VariantTransform { x, y, uvlock: true },
                    &atlas,
                    &mut Vec::new(),
                );
                for quad in &baked.quads {
                    let dir = Direction::nearest(quad.normal);
                    for (i, p) in quad.positions.iter().enumerate() {
                        let expected = project_uv(dir, p.map(|c| c * 16.0));
                        assert!(
                            close(model_uv(&atlas, quad, i), expected),
                            "x={x} y={y} {dir:?} vertex {i}: {:?} vs {expected:?}",
                            model_uv(&atlas, quad, i)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn uvlock_rotates_custom_uv_rectangle() {
        // A full top face showing only the texture's top-left 4×4 texels, rotated y=90 with
        // uvlock: Minecraft moves the window to [12, 0, 16, 4] with rotation 270, which keeps the
        // window world-aligned (u grows with x, v grows with z).
        let atlas = atlas();
        let m = model([0.0; 3], [16.0; 3], &[("up", Some([0.0, 0.0, 4.0, 4.0]))]);
        assert_eq!(
            uvlock::recompute([0.0, 0.0, 4.0, 4.0], 0, Direction::Up, 0, 90),
            ([12.0, 0.0, 16.0, 4.0], 270)
        );
        let quad = &bake(
            &m,
            VariantTransform {
                x: 0,
                y: 90,
                uvlock: true,
            },
            &atlas,
            &mut Vec::new(),
        )
        .quads[0];
        for (i, p) in quad.positions.iter().enumerate() {
            assert!(
                close(
                    model_uv(&atlas, quad, i),
                    [4.0f32.mul_add(p[0], 12.0), 4.0 * p[2]]
                ),
                "vertex {i} at {p:?}"
            );
        }
        // Without uvlock the window turns with the block instead.
        let plain = &bake(
            &m,
            VariantTransform {
                x: 0,
                y: 90,
                uvlock: false,
            },
            &atlas,
            &mut Vec::new(),
        )
        .quads[0];
        let p = plain.positions[0];
        assert!(close(model_uv(&atlas, plain, 0), [0.0, 0.0]) && close([p[0], p[2]], [1.0, 0.0]));
    }

    #[test]
    fn uvlock_on_side_face_with_x_rotation_keeps_custom_window() {
        // North face with a 4-texel-wide strip on the left; x=90 turns it into the down face.
        let atlas = atlas();
        let m = model(
            [0.0; 3],
            [16.0; 3],
            &[("north", Some([0.0, 0.0, 4.0, 16.0]))],
        );
        let quad = &bake(
            &m,
            VariantTransform {
                x: 90,
                y: 0,
                uvlock: true,
            },
            &atlas,
            &mut Vec::new(),
        )
        .quads[0];
        assert_eq!(Direction::nearest(quad.normal), Direction::Down);
        let uvs: Vec<_> = (0..4).map(|i| model_uv(&atlas, quad, i)).collect();
        let (min_u, max_u) = uvs.iter().fold((f32::MAX, f32::MIN), |(lo, hi), uv| {
            (lo.min(uv[0]), hi.max(uv[0]))
        });
        let (min_v, max_v) = uvs.iter().fold((f32::MAX, f32::MIN), |(lo, hi), uv| {
            (lo.min(uv[1]), hi.max(uv[1]))
        });
        // The 4×16 window survives (possibly transposed by the rotation), it is not reset to the
        // full face as a pure world projection would do.
        let (w, h) = (max_u - min_u, max_v - min_v);
        assert!(
            (w - 4.0).abs() < 1e-3 && (h - 16.0).abs() < 1e-3
                || (w - 16.0).abs() < 1e-3 && (h - 4.0).abs() < 1e-3,
            "{uvs:?}"
        );
    }
}
