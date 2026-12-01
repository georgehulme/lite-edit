//! Minecraft's uvlock: re-maps a face's UV rectangle and rotation so the texture stays aligned
//! with the world when the blockstate rotates the model (`FaceBakery.recomputeUVs` +
//! `BlockMath.getUVLockTransform` semantics).
//!
//! The UV rectangle is treated as a point set in the face's local frame. It is taken to the world
//! frame of the original face, rotated back by the inverse model rotation, and then taken into the
//! local frame of the face's rotated direction. Matrices here are exact quarter turns.

use super::json::Direction;

type Mat3 = [[f32; 3]; 3];

const IDENTITY: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// `(cos, sin)` of `quarters` × 90°.
const fn quarter(quarters: i32) -> (f32, f32) {
    match quarters.rem_euclid(4) {
        0 => (1.0, 0.0),
        1 => (0.0, 1.0),
        2 => (-1.0, 0.0),
        _ => (0.0, -1.0),
    }
}

const fn rot_x(quarters: i32) -> Mat3 {
    let (c, s) = quarter(quarters);
    [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]]
}

const fn rot_y(quarters: i32) -> Mat3 {
    let (c, s) = quarter(quarters);
    [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0].mul_add(b[0], a[1].mul_add(b[1], a[2] * b[2]))
}

const fn transpose(m: &Mat3) -> Mat3 {
    let [[m00, m01, m02], [m10, m11, m12], [m20, m21, m22]] = *m;
    [[m00, m10, m20], [m01, m11, m21], [m02, m12, m22]]
}

fn mul(a: &Mat3, b: &Mat3) -> Mat3 {
    let columns = transpose(b);
    a.map(|row| columns.map(|column| dot(row, column)))
}

fn apply(m: &Mat3, v: [f32; 3]) -> [f32; 3] {
    m.map(|row| dot(row, v))
}

/// Rotation taking the south-facing UV frame to the given face's frame.
const fn local_to_global(dir: Direction) -> Mat3 {
    match dir {
        Direction::South => IDENTITY,
        Direction::East => rot_y(1),
        Direction::West => rot_y(-1),
        Direction::North => rot_y(2),
        Direction::Up => rot_x(-1),
        Direction::Down => rot_x(1),
    }
}

/// The blockstate rotation: X first, then Y, both clockwise as seen along the positive axis.
pub fn model_rotation(x: u16, y: u16) -> Mat3 {
    let quarters = |deg: u16| 0_i32.saturating_sub(i32::from(deg / 90));
    mul(&rot_y(quarters(y)), &rot_x(quarters(x)))
}

fn signum(v: f32) -> i8 {
    if v > 0.0 {
        1
    } else if v < 0.0 {
        -1
    } else {
        0
    }
}

/// Returns the uvlocked `[u0, v0, u1, v1]` and face rotation (degrees) for a face originally
/// facing `dir` in a model rotated by `x`/`y` degrees.
pub fn recompute(uv: [f32; 4], rotation: i32, dir: Direction, x: u16, y: u16) -> ([f32; 4], i32) {
    let model = model_rotation(x, y);
    let rotated_dir = Direction::nearest(apply(&model, dir.normal()));
    let m = mul(
        &mul(&transpose(&local_to_global(dir)), &transpose(&model)),
        &local_to_global(rotated_dir),
    );
    // The transform pivots around the centre of the unit square (texture space / 16).
    let transform = |u: f32, v: f32| {
        let p = apply(&m, [u / 16.0 - 0.5, v / 16.0 - 0.5, -0.5]);
        [16.0 * (p[0] + 0.5), 16.0 * (p[1] + 0.5)]
    };
    let [u0, v0, u1, v1] = uv;
    let [a_u, a_v] = transform(u0, v0);
    let [b_u, b_v] = transform(u1, v1);
    // Keep the rectangle's orientation unless the transform mirrored that axis.
    let (start_u, end_u) = if signum(u1 - u0) == signum(b_u - a_u) {
        (a_u, b_u)
    } else {
        (b_u, a_u)
    };
    let (start_v, end_v) = if signum(v1 - v0) == signum(b_v - a_v) {
        (a_v, b_v)
    } else {
        (b_v, a_v)
    };
    let (cos, sin) = quarter(rotation / 90);
    let turned = apply(&m, [cos, sin, 0.0]);
    // Minecraft negates the angle of the transformed rotation vector.
    let new_rotation = if turned[0] > 0.5 {
        0
    } else if turned[1] > 0.5 {
        270
    } else if turned[0] < -0.5 {
        180
    } else {
        90
    };
    ([start_u, start_v, end_u, end_v], new_rotation)
}
