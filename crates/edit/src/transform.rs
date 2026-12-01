//! Integer isometries (translate, quarter-turn rotation, mirror) applied to cells, block states,
//! block entities and entities.

use std::collections::HashMap;

use blockdata::{Mirror, Rotation};
use schematic::BlockState;
use schematic::nbt::{Compound, List, Tag};

/// `p ↦ rotate(mirror(p - from)) + to`, where the mirror is applied first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Iso {
    from: [i32; 3],
    to: [i32; 3],
    mirror: Option<Mirror>,
    rotation: Option<Rotation>,
}

fn sub3(a: [i32; 3], b: [i32; 3]) -> Option<[i32; 3]> {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    Some([
        ax.checked_sub(bx)?,
        ay.checked_sub(by)?,
        az.checked_sub(bz)?,
    ])
}

pub fn add3(a: [i32; 3], b: [i32; 3]) -> Option<[i32; 3]> {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    Some([
        ax.checked_add(bx)?,
        ay.checked_add(by)?,
        az.checked_add(bz)?,
    ])
}

pub fn neg3(a: [i32; 3]) -> Option<[i32; 3]> {
    let [x, y, z] = a;
    Some([x.checked_neg()?, y.checked_neg()?, z.checked_neg()?])
}

impl Iso {
    pub(crate) const fn translation(offset: [i32; 3]) -> Self {
        Self {
            from: [0; 3],
            to: offset,
            mirror: None,
            rotation: None,
        }
    }

    pub(crate) const fn new(
        from: [i32; 3],
        to: [i32; 3],
        mirror: Option<Mirror>,
        rotation: Option<Rotation>,
    ) -> Self {
        Self {
            from,
            to,
            mirror,
            rotation,
        }
    }

    fn linear(&self, d: [i32; 3]) -> Option<[i32; 3]> {
        let [mut x, y, mut z] = d;
        match self.mirror {
            Some(Mirror::FrontBack) => x = x.checked_neg()?,
            Some(Mirror::LeftRight) => z = z.checked_neg()?,
            None => {}
        }
        Some(match self.rotation {
            None => [x, y, z],
            Some(Rotation::Cw90) => [z.checked_neg()?, y, x],
            Some(Rotation::Cw180) => [x.checked_neg()?, y, z.checked_neg()?],
            Some(Rotation::Ccw90) => [z, y, x.checked_neg()?],
        })
    }

    fn linear_f64(&self, d: [f64; 3]) -> [f64; 3] {
        let [mut x, y, mut z] = d;
        match self.mirror {
            Some(Mirror::FrontBack) => x = -x,
            Some(Mirror::LeftRight) => z = -z,
            None => {}
        }
        match self.rotation {
            None => [x, y, z],
            Some(Rotation::Cw90) => [-z, y, x],
            Some(Rotation::Cw180) => [-x, y, -z],
            Some(Rotation::Ccw90) => [z, y, -x],
        }
    }

    /// Maps a block cell; `None` on overflow.
    pub(crate) fn apply(&self, p: [i32; 3]) -> Option<[i32; 3]> {
        add3(self.linear(sub3(p, self.from)?)?, self.to)
    }

    /// Maps a continuous point so that block centres map to block centres.
    pub(crate) fn apply_f64(&self, v: [f64; 3]) -> [f64; 3] {
        let from = self.from.map(|c| f64::from(c) + 0.5);
        let to = self.to.map(|c| f64::from(c) + 0.5);
        let [vx, vy, vz] = v;
        let [fx, fy, fz] = from;
        let [tx, ty, tz] = to;
        let [x, y, z] = self.linear_f64([vx - fx, vy - fy, vz - fz]);
        [x + tx, y + ty, z + tz]
    }

    /// Maps an entity yaw (degrees, 0 = south, 90 = west), wrapped to `[-180, 180)`.
    pub(crate) fn yaw(&self, yaw: f32) -> f32 {
        let mut y = yaw;
        match self.mirror {
            Some(Mirror::FrontBack) => y = -y,
            Some(Mirror::LeftRight) => y = 180.0 - y,
            None => {}
        }
        match self.rotation {
            None => {}
            Some(Rotation::Cw90) => y += 90.0,
            Some(Rotation::Cw180) => y += 180.0,
            Some(Rotation::Ccw90) => y -= 90.0,
        }
        if (-180.0..180.0).contains(&y) {
            y
        } else {
            (y + 180.0).rem_euclid(360.0) - 180.0
        }
    }

    pub(crate) const fn changes_states(&self) -> bool {
        self.mirror.is_some() || self.rotation.is_some()
    }
}

/// Transforms block states through an [`Iso`], caching results.
#[derive(Debug)]
pub struct StateMapper {
    iso: Iso,
    cache: HashMap<BlockState, BlockState>,
}

impl StateMapper {
    pub(crate) fn new(iso: Iso) -> Self {
        Self {
            iso,
            cache: HashMap::new(),
        }
    }

    pub(crate) fn map(&mut self, state: &BlockState) -> BlockState {
        if !self.iso.changes_states() || state.properties().is_empty() {
            return state.clone();
        }
        if let Some(s) = self.cache.get(state) {
            return s.clone();
        }
        let mut props = state.properties().to_vec();
        if let Some(m) = self.iso.mirror {
            props = blockdata::mirror(state.name(), &props, m).properties;
        }
        if let Some(r) = self.iso.rotation {
            props = blockdata::rotate(state.name(), &props, r).properties;
        }
        let out = BlockState::new(state.name_arc().clone(), props);
        self.cache.insert(state.clone(), out.clone());
        out
    }
}

/// Writes a block entity's `x`/`y`/`z`.
pub fn set_block_entity_pos(be: &mut Compound, pos: [i32; 3]) {
    let [x, y, z] = pos;
    be.insert("x".to_owned(), Tag::Int(x));
    be.insert("y".to_owned(), Tag::Int(y));
    be.insert("z".to_owned(), Tag::Int(z));
}

/// An entity's `Pos`, if it is a list of three numbers.
pub fn entity_pos(entity: &Compound) -> Option<[f64; 3]> {
    let list = entity.get("Pos")?.as_list()?;
    let v: Vec<f64> = list.iter().map(Tag::as_f64).collect::<Option<_>>()?;
    <[f64; 3]>::try_from(v).ok()
}

/// The block cell containing an entity's `Pos`.
pub fn entity_cell(entity: &Compound) -> Option<[i32; 3]> {
    let [x, y, z] = entity_pos(entity)?;
    Some([floor_i32(x)?, floor_i32(y)?, floor_i32(z)?])
}

#[expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "range-checked float-to-int conversion; std has no TryFrom<f64> for i32"
)]
fn floor_i32(v: f64) -> Option<i32> {
    let f = v.floor();
    (f >= f64::from(i32::MIN) && f <= f64::from(i32::MAX)).then_some(f as i32)
}

fn int_tag(entity: &Compound, key: &str) -> Option<i32> {
    entity.get(key).and_then(Tag::as_i32)
}

/// Moves an entity through `iso`: `Pos`, `Rotation` yaw, and hanging-entity `TileX/Y/Z`.
///
/// Returns the new block cell, or `None` if the entity has no usable `Pos` or a coordinate
/// overflows (the entity is then left unchanged).
pub fn transform_entity(entity: &mut Compound, iso: &Iso) -> Option<[i32; 3]> {
    let pos = entity_pos(entity)?;
    let tile = match (
        int_tag(entity, "TileX"),
        int_tag(entity, "TileY"),
        int_tag(entity, "TileZ"),
    ) {
        (Some(x), Some(y), Some(z)) => Some(iso.apply([x, y, z])?),
        _ => None,
    };
    let [x, y, z] = iso.apply_f64(pos);
    let cell = [floor_i32(x)?, floor_i32(y)?, floor_i32(z)?];
    entity.insert("Pos".to_owned(), Tag::List(List::of_doubles([x, y, z])));
    if let Some([tx, ty, tz]) = tile {
        entity.insert("TileX".to_owned(), Tag::Int(tx));
        entity.insert("TileY".to_owned(), Tag::Int(ty));
        entity.insert("TileZ".to_owned(), Tag::Int(tz));
    }
    if let Some(Tag::List(rot)) = entity.get("Rotation")
        && let [Tag::Float(yaw), rest @ ..] = rot.items()
    {
        let mut items = vec![Tag::Float(iso.yaw(*yaw))];
        items.extend(rest.iter().cloned());
        if let Ok(list) = List::from_tags(items) {
            entity.insert("Rotation".to_owned(), Tag::List(list));
        }
    }
    Some(cell)
}

/// Removes UUID tags so the game assigns fresh ones to a duplicated entity.
pub fn strip_uuid(entity: &mut Compound) {
    for key in ["UUID", "UUIDMost", "UUIDLeast"] {
        entity.shift_remove(key);
    }
}

/// Rough heap size of an NBT compound, for history memory accounting.
pub fn compound_bytes(c: &Compound) -> usize {
    c.iter().fold(64, |acc, (k, v)| {
        acc.saturating_add(k.len())
            .saturating_add(tag_bytes(v))
            .saturating_add(32)
    })
}

fn tag_bytes(tag: &Tag) -> usize {
    match tag {
        Tag::ByteArray(v) => v.len(),
        Tag::String(s) => s.len(),
        Tag::List(l) => l.iter().fold(32, |acc, t| {
            acc.saturating_add(tag_bytes(t)).saturating_add(16)
        }),
        Tag::Compound(c) => compound_bytes(c),
        Tag::IntArray(v) => v.len().saturating_mul(4),
        Tag::LongArray(v) => v.len().saturating_mul(8),
        _ => 8,
    }
}
