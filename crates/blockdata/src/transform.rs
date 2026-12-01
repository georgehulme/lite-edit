//! Rotation and mirroring of block states, driven purely by property names and values.
//!
//! Directions follow Minecraft: north is -Z, east is +X. Rotations are clockwise when viewed from
//! above (north → east → south → west).

use crate::table::prop;

/// Rotation about the vertical axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rotation {
    /// 90° clockwise seen from above (north → east).
    Cw90,
    /// 180°.
    Cw180,
    /// 90° counter-clockwise seen from above (north → west).
    Ccw90,
}

/// Mirror plane, named as in Minecraft's structure blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mirror {
    /// Flips the Z axis: north ↔ south (Minecraft `LEFT_RIGHT`).
    LeftRight,
    /// Flips the X axis: east ↔ west (Minecraft `FRONT_BACK`).
    FrontBack,
}

/// Result of transforming a block state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transformed {
    /// The transformed properties, in the input order.
    pub properties: Vec<(String, String)>,
    /// `true` if some property or value was not recognised and was left unchanged.
    pub unknown: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Rotate(Rotation),
    Mirror(Mirror),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dir {
    North,
    East,
    South,
    West,
    Up,
    Down,
}

impl Dir {
    const HORIZONTAL: [Self; 4] = [Self::North, Self::East, Self::South, Self::West];

    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "north" => Self::North,
            "east" => Self::East,
            "south" => Self::South,
            "west" => Self::West,
            "up" => Self::Up,
            "down" => Self::Down,
            _ => return None,
        })
    }

    const fn name(self) -> &'static str {
        match self {
            Self::North => "north",
            Self::East => "east",
            Self::South => "south",
            Self::West => "west",
            Self::Up => "up",
            Self::Down => "down",
        }
    }

    const fn cw(self) -> Self {
        match self {
            Self::North => Self::East,
            Self::East => Self::South,
            Self::South => Self::West,
            Self::West => Self::North,
            vertical => vertical,
        }
    }

    const fn apply(self, op: Op) -> Self {
        match op {
            Op::Rotate(Rotation::Cw90) => self.cw(),
            Op::Rotate(Rotation::Cw180) => self.cw().cw(),
            Op::Rotate(Rotation::Ccw90) => self.cw().cw().cw(),
            Op::Mirror(Mirror::LeftRight) => match self {
                Self::North => Self::South,
                Self::South => Self::North,
                other => other,
            },
            Op::Mirror(Mirror::FrontBack) => match self {
                Self::East => Self::West,
                Self::West => Self::East,
                other => other,
            },
        }
    }

    const fn is_z(self) -> bool {
        matches!(self, Self::North | Self::South)
    }
}

/// Properties that do not depend on horizontal orientation.
const INVARIANT: &[&str] = &[
    "age",
    "attached",
    "attachment",
    "berries",
    "bites",
    "bloom",
    "bottom",
    "can_summon",
    "candles",
    "charges",
    "conditional",
    "copper_golem_pose",
    "cracked",
    "crafting",
    "creaking_heart_state",
    "delay",
    "disarmed",
    "distance",
    "drag",
    "dusted",
    "eggs",
    "enabled",
    "extended",
    "eye",
    "face",
    "flower_amount",
    "half",
    "hanging",
    "has_book",
    "has_bottle_0",
    "has_bottle_1",
    "has_bottle_2",
    "has_record",
    "hatch",
    "honey_level",
    "hydration",
    "in_wall",
    "instrument",
    "inverted",
    "layers",
    "leaves",
    "level",
    "lit",
    "locked",
    "mode",
    "moisture",
    "natural",
    "note",
    "occupied",
    "ominous",
    "open",
    "part",
    "persistent",
    "pickles",
    "power",
    "powered",
    "sculk_sensor_phase",
    "segment_amount",
    "short",
    "shrieking",
    "signal_fire",
    "slot_0_occupied",
    "slot_1_occupied",
    "slot_2_occupied",
    "slot_3_occupied",
    "slot_4_occupied",
    "slot_5_occupied",
    "snowy",
    "stage",
    "thickness",
    "tilt",
    "tip",
    "trial_spawner_state",
    "triggered",
    "unstable",
    "vault_state",
    "vertical_direction",
    "waterlogged",
    // Vertical faces of multiface blocks, mushroom blocks, fire, walls.
    "up",
    "down",
];

/// Rotates a block state about the vertical axis.
///
/// Handles `facing` (horizontal and 6-way), `axis`, `rotation` (0-15), `north`/`east`/`south`/
/// `west` connection values, rail `shape`s, jigsaw/crafter `orientation`; orientation-independent
/// properties are copied. Anything unrecognised is copied and reported via
/// [`Transformed::unknown`].
#[must_use]
pub fn rotate<K: AsRef<str>, V: AsRef<str>>(
    name: &str,
    props: &[(K, V)],
    rotation: Rotation,
) -> Transformed {
    transform(name, props, Op::Rotate(rotation))
}

/// Mirrors a block state.
///
/// In addition to the direction-valued properties handled by [`rotate`], mirroring swaps
/// handedness: stair `shape` (`inner_left` ↔ `inner_right`, `outer_left` ↔ `outer_right`), door
/// `hinge`, chest `type` (`left` ↔ `right`) and shelf `side_chain`.
#[must_use]
pub fn mirror<K: AsRef<str>, V: AsRef<str>>(
    name: &str,
    props: &[(K, V)],
    mirror: Mirror,
) -> Transformed {
    transform(name, props, Op::Mirror(mirror))
}

fn transform<K: AsRef<str>, V: AsRef<str>>(name: &str, props: &[(K, V)], op: Op) -> Transformed {
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    let has_all_sides = Dir::HORIZONTAL
        .iter()
        .all(|d| prop(props, d.name()).is_some());
    let mut unknown = false;
    let properties = props
        .iter()
        .map(|(key, value)| {
            let (key, value) = (key.as_ref(), value.as_ref());
            let mapped = map_property(name, props, key, value, op, has_all_sides);
            if mapped.is_none() {
                unknown = true;
            }
            (key.to_owned(), mapped.unwrap_or_else(|| value.to_owned()))
        })
        .collect();
    Transformed {
        properties,
        unknown,
    }
}

/// New value of one property, or `None` if it is not understood.
fn map_property<K: AsRef<str>, V: AsRef<str>>(
    name: &str,
    props: &[(K, V)],
    key: &str,
    value: &str,
    op: Op,
    has_all_sides: bool,
) -> Option<String> {
    let is_mirror = matches!(op, Op::Mirror(_));
    let swap_hand = |v: &str| -> Option<String> {
        Some(
            match (v, is_mirror) {
                ("left", true) => "right",
                ("right", true) => "left",
                ("left" | "right", false) => v,
                _ => return None,
            }
            .to_owned(),
        )
    };
    match key {
        "facing" => Dir::parse(value).map(|d| d.apply(op).name().to_owned()),
        "axis" => match (value, op) {
            ("x", Op::Rotate(Rotation::Cw90 | Rotation::Ccw90)) => Some("z".to_owned()),
            ("z", Op::Rotate(Rotation::Cw90 | Rotation::Ccw90)) => Some("x".to_owned()),
            ("x" | "y" | "z", _) => Some(value.to_owned()),
            _ => None,
        },
        "rotation" => {
            let r: u8 = value.parse().ok().filter(|r| *r < 16)?;
            let mapped = match op {
                Op::Rotate(Rotation::Cw90) => r.wrapping_add(4),
                Op::Rotate(Rotation::Cw180) => r.wrapping_add(8),
                Op::Rotate(Rotation::Ccw90) => r.wrapping_add(12),
                Op::Mirror(Mirror::LeftRight) => 24_u8.wrapping_sub(r),
                Op::Mirror(Mirror::FrontBack) => 16_u8.wrapping_sub(r),
            };
            Some((mapped % 16).to_string())
        }
        "north" | "east" | "south" | "west" => {
            if !has_all_sides {
                return None;
            }
            let target = Dir::parse(key)?;
            // The side that lands on `target` after the transform.
            let source = Dir::HORIZONTAL
                .into_iter()
                .find(|d| d.apply(op) == target)?;
            prop(props, source.name()).map(str::to_owned)
        }
        "shape" => map_shape(name, value, op),
        "hinge" | "side_chain" => match value {
            "center" | "unconnected" if key == "side_chain" => Some(value.to_owned()),
            _ => swap_hand(value),
        },
        "type" => match value {
            "single" | "top" | "bottom" | "double" | "normal" | "sticky" => Some(value.to_owned()),
            _ => swap_hand(value),
        },
        "orientation" => {
            let (front, top) = value.split_once('_')?;
            let (front, top) = (Dir::parse(front)?, Dir::parse(top)?);
            Some(format!(
                "{}_{}",
                front.apply(op).name(),
                top.apply(op).name()
            ))
        }
        _ if INVARIANT.contains(&key) => Some(value.to_owned()),
        _ => None,
    }
}

fn map_shape(name: &str, value: &str, op: Op) -> Option<String> {
    let is_stair_value = matches!(
        value,
        "straight" | "inner_left" | "inner_right" | "outer_left" | "outer_right"
    );
    if name.ends_with("_stairs") || (is_stair_value && !name.ends_with("rail")) {
        let mapped = match (value, op) {
            ("straight", _) | (_, Op::Rotate(_)) => value,
            ("inner_left", _) => "inner_right",
            ("inner_right", _) => "inner_left",
            ("outer_left", _) => "outer_right",
            ("outer_right", _) => "outer_left",
            _ => return None,
        };
        return is_stair_value.then(|| mapped.to_owned());
    }
    map_rail_shape(value, op)
}

fn map_rail_shape(value: &str, op: Op) -> Option<String> {
    if let Some(dir) = value.strip_prefix("ascending_") {
        let dir = Dir::parse(dir).filter(|d| Dir::HORIZONTAL.contains(d))?;
        return Some(format!("ascending_{}", dir.apply(op).name()));
    }
    let (a, b) = value.split_once('_')?;
    let (a, b) = (Dir::parse(a)?.apply(op), Dir::parse(b)?.apply(op));
    if a == b || !Dir::HORIZONTAL.contains(&a) || !Dir::HORIZONTAL.contains(&b) {
        return None;
    }
    let shape = match (a.is_z(), b.is_z()) {
        (true, true) => "north_south".to_owned(),
        (false, false) => "east_west".to_owned(),
        // Curves are spelled with the north/south part first.
        (true, false) => format!("{}_{}", a.name(), b.name()),
        (false, true) => format!("{}_{}", b.name(), a.name()),
    };
    Some(shape)
}
