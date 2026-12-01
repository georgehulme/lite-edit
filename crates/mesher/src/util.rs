//! Small numeric and direction helpers shared by the light engine and the meshers.

use assets::model::Direction;

/// A block position or offset.
pub type Pos = [i32; 3];

/// Component-wise wrapping addition (all callers stay far from `i32` limits).
pub const fn add(a: Pos, b: Pos) -> Pos {
    [
        a[0].wrapping_add(b[0]),
        a[1].wrapping_add(b[1]),
        a[2].wrapping_add(b[2]),
    ]
}

/// Integer offset of a direction.
pub const fn offset(dir: Direction) -> Pos {
    match dir {
        Direction::Down => [0, -1, 0],
        Direction::Up => [0, 1, 0],
        Direction::North => [0, 0, -1],
        Direction::South => [0, 0, 1],
        Direction::West => [-1, 0, 0],
        Direction::East => [1, 0, 0],
    }
}

/// The opposite direction.
pub const fn opposite(dir: Direction) -> Direction {
    match dir {
        Direction::Down => Direction::Up,
        Direction::Up => Direction::Down,
        Direction::North => Direction::South,
        Direction::South => Direction::North,
        Direction::West => Direction::East,
        Direction::East => Direction::West,
    }
}

/// Axis index (0 = x, 1 = y, 2 = z) of a direction.
pub const fn axis(dir: Direction) -> usize {
    match dir {
        Direction::Down | Direction::Up => 1,
        Direction::North | Direction::South => 2,
        Direction::West | Direction::East => 0,
    }
}

/// Whether a direction points towards positive coordinates.
pub const fn positive(dir: Direction) -> bool {
    matches!(dir, Direction::Up | Direction::South | Direction::East)
}

/// Vanilla directional face brightness (`BlockAndTintGetter.getShade` in the overworld).
pub const fn face_shade(dir: Direction) -> f32 {
    match dir {
        Direction::Down => 0.5,
        Direction::Up => 1.0,
        Direction::North | Direction::South => 0.8,
        Direction::West | Direction::East => 0.6,
    }
}

/// Rounds a float to the nearest `i32`, saturating at the range ends (NaN → 0).
#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "float-to-int `as` saturates, which is the intent"
)]
pub const fn round_i32(v: f32) -> i32 {
    v.round() as i32
}

/// Rounds and clamps to `i8`.
pub fn to_i8(v: f32) -> i8 {
    i8::try_from(round_i32(v).clamp(-128, 127)).unwrap_or(0)
}

/// Rounds and clamps to `u8`.
pub fn to_u8(v: f32) -> u8 {
    u8::try_from(round_i32(v).clamp(0, 255)).unwrap_or(0)
}

/// Rounds and clamps to `u16`.
pub fn to_u16(v: f32) -> u16 {
    u16::try_from(round_i32(v).clamp(0, 65535)).unwrap_or(0)
}

/// Exact conversion of a small integer (block coordinates within a section) to `f32`.
pub fn small_f32(v: i32) -> f32 {
    i16::try_from(v).map_or(0.0, f32::from)
}
