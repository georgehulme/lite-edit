//! Planning functions for block edits. Each reads the current document and returns a
//! [`Planned`] edit without modifying anything; apply it with [`crate::History::apply`].

use blockdata::{Mirror, Rotation};
use schematic::nbt::Compound;
use schematic::{BlockState, Region, Schematic};

use crate::delta::DeltaBuilder;
use crate::selection::{BlockBox, Selection};
use crate::transform::{Iso, StateMapper, entity_cell, strip_uuid, transform_entity};
use crate::{Edit, EditError};

/// A planned edit plus what was dropped while planning it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Planned {
    /// The edit to apply.
    pub edit: Edit,
    /// Block writes (or selected positions) dropped because they fell outside the region.
    pub clipped: u64,
    /// Entities dropped because they would end up outside the region.
    pub clipped_entities: u64,
    /// The selection after the operation (e.g. moved or rotated with the blocks), when the
    /// operation has a natural resulting selection.
    pub selection: Option<Selection>,
}

pub fn region_ref(schem: &Schematic, index: usize) -> Result<&Region, EditError> {
    schem
        .regions()
        .get(index)
        .ok_or(EditError::NoSuchRegion(index))
}

/// The selection clipped to its region, and the number of positions dropped.
fn clip(region: &Region, sel: &Selection) -> (Selection, u64) {
    let inside = sel.clipped_to(region.size());
    let clipped = sel.count().saturating_sub(inside.count());
    (inside, clipped)
}

/// A block to place with [`place`].
#[derive(Debug, Clone, PartialEq)]
pub struct BlockPlacement {
    /// Region-local position.
    pub pos: [i32; 3],
    /// The state to place.
    pub state: BlockState,
    /// Block entity to place with it. `None` keeps an existing block entity if the block name
    /// is unchanged and removes it otherwise.
    pub block_entity: Option<Compound>,
}

/// Places individual blocks in region `region`. Later entries win over earlier ones at the same
/// position.
///
/// # Errors
/// [`EditError::NoSuchRegion`].
pub fn place(
    schem: &Schematic,
    region: usize,
    blocks: &[BlockPlacement],
) -> Result<Planned, EditError> {
    let target = region_ref(schem, region)?;
    let mut b = DeltaBuilder::new(target);
    for p in blocks {
        match &p.block_entity {
            Some(be) => b.set_block_with_entity(p.pos, &p.state, Some(be.clone()))?,
            None => b.set_block(p.pos, &p.state)?,
        }
    }
    let clipped = b.clipped;
    let mut edit = Edit::default();
    edit.push_blocks(region, b.finish());
    Ok(Planned {
        edit,
        clipped,
        ..Planned::default()
    })
}

fn per_position(
    schem: &Schematic,
    sel: &Selection,
    mut f: impl FnMut(&mut DeltaBuilder<'_>, [i32; 3]) -> Result<(), EditError>,
) -> Result<Planned, EditError> {
    let region = region_ref(schem, sel.region)?;
    let (inside, clipped) = clip(region, sel);
    let mut b = DeltaBuilder::new(region);
    for pos in inside.positions() {
        f(&mut b, pos)?;
    }
    let mut edit = Edit::default();
    edit.push_blocks(sel.region, b.finish());
    Ok(Planned {
        edit,
        clipped,
        clipped_entities: 0,
        selection: Some(inside),
    })
}

/// Sets every selected position to `state`. Block entities survive only where the block name
/// does not change.
///
/// # Errors
/// [`EditError::NoSuchRegion`].
pub fn fill(schem: &Schematic, sel: &Selection, state: &BlockState) -> Result<Planned, EditError> {
    per_position(schem, sel, |b, pos| b.set_block(pos, state))
}

/// Sets every selected position to air, removing block entities.
///
/// # Errors
/// [`EditError::NoSuchRegion`].
pub fn erase(schem: &Schematic, sel: &Selection) -> Result<Planned, EditError> {
    fill(schem, sel, &BlockState::air())
}

/// Which blocks [`replace`] affects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Matcher {
    /// Exactly this state.
    Exact(BlockState),
    /// Any state of this block name. Replacing carries over the matched block's values for
    /// properties that the target state also has.
    Name(String),
    /// Any of these matchers.
    AnyOf(Vec<Self>),
}

impl Matcher {
    /// `None` if `state` does not match; otherwise whether properties should be carried over.
    fn test(&self, state: &BlockState) -> Option<bool> {
        match self {
            Self::Exact(s) => (s == state).then_some(false),
            Self::Name(n) => (n == state.name()).then_some(true),
            Self::AnyOf(list) => list.iter().find_map(|m| m.test(state)),
        }
    }

    /// Whether `state` matches.
    #[must_use]
    pub fn matches(&self, state: &BlockState) -> bool {
        self.test(state).is_some()
    }
}

/// `to` with each property also present on `from` set to `from`'s value.
fn carry_properties(from: &BlockState, to: &BlockState) -> BlockState {
    let props = to
        .properties()
        .iter()
        .map(|(k, v)| {
            let value = from.property(k).unwrap_or(v);
            (k.clone(), value.to_owned())
        })
        .collect();
    BlockState::new(to.name_arc().clone(), props)
}

/// Replaces selected blocks matching `from` with `to`. With a name-only match, properties of
/// the old block that `to` also has keep their old values.
///
/// # Errors
/// [`EditError::NoSuchRegion`].
pub fn replace(
    schem: &Schematic,
    sel: &Selection,
    from: &Matcher,
    to: &BlockState,
) -> Result<Planned, EditError> {
    per_position(schem, sel, |b, pos| {
        let Some(current) = b.state(pos) else {
            return Ok(());
        };
        match from.test(current) {
            Some(true) => {
                let target = carry_properties(current, to);
                b.set_block(pos, &target)
            }
            Some(false) => b.set_block(pos, to),
            None => Ok(()),
        }
    })
}

/// Brush footprint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BrushShape {
    /// Positions with squared distance from the centre at most `radius²`.
    #[default]
    Sphere,
    /// Positions within `radius` of the centre on every axis.
    Cube,
}

/// A brush dab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brush {
    /// Footprint.
    pub shape: BrushShape,
    /// Radius in blocks (0 = a single block).
    pub radius: u16,
    /// The state painted.
    pub state: BlockState,
    /// Only paint over air.
    pub only_replace_air: bool,
}

/// Paints one brush dab centred on `center` (region-local). Group several dabs with
/// [`crate::History::begin_group`] to undo a stroke in one step.
///
/// # Errors
/// [`EditError::NoSuchRegion`], [`EditError::Overflow`].
pub fn brush(
    schem: &Schematic,
    region: usize,
    center: [i32; 3],
    brush: &Brush,
) -> Result<Planned, EditError> {
    let target = region_ref(schem, region)?;
    let mut builder = DeltaBuilder::new(target);
    let radius = i32::from(brush.radius);
    let lo = 0_i32.saturating_sub(radius);
    let radius_sq = i64::from(radius).saturating_mul(i64::from(radius));
    let [cx, cy, cz] = center;
    let mut clipped = 0_u64;
    for dy in lo..=radius {
        for dz in lo..=radius {
            for dx in lo..=radius {
                if brush.shape == BrushShape::Sphere {
                    let d2 = [dx, dy, dz]
                        .map(|d| i64::from(d).saturating_mul(i64::from(d)))
                        .iter()
                        .fold(0_i64, |a, &v| a.saturating_add(v));
                    if d2 > radius_sq {
                        continue;
                    }
                }
                let (Some(px), Some(py), Some(pz)) =
                    (cx.checked_add(dx), cy.checked_add(dy), cz.checked_add(dz))
                else {
                    clipped = clipped.saturating_add(1);
                    continue;
                };
                let pos = [px, py, pz];
                if brush.only_replace_air && builder.state(pos).is_some_and(|s| !s.is_air()) {
                    continue;
                }
                builder.set_block(pos, &brush.state)?;
            }
        }
    }
    let clipped = clipped.saturating_add(builder.clipped);
    let mut edit = Edit::default();
    edit.push_blocks(region, builder.finish());
    Ok(Planned {
        edit,
        clipped,
        ..Planned::default()
    })
}

/// Whether the source blocks are removed (move/rotate/mirror) or kept (copy/array).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Lift,
    Copy,
}

fn transform_selection(
    schem: &Schematic,
    sel: &Selection,
    isos: &[Iso],
    mode: Mode,
) -> Result<Planned, EditError> {
    let region = region_ref(schem, sel.region)?;
    let size = region.size();
    let (src, mut clipped) = clip(region, sel);
    let mut b = DeltaBuilder::new(region);
    let air = BlockState::air();
    let mut out_sel = Selection::new(sel.region);
    if mode == Mode::Lift {
        for pos in src.positions() {
            b.set_block_with_entity(pos, &air, None)?;
        }
    } else {
        out_sel = src.clone();
    }
    for iso in isos {
        let mut state_map = StateMapper::new(*iso);
        for pos in src.positions() {
            let Some(dest) = iso.apply(pos) else {
                clipped = clipped.saturating_add(1);
                continue;
            };
            let Some(state) = region.block(pos) else {
                continue;
            };
            let mapped = state_map.map(state);
            let be = region.block_entity(pos).cloned();
            b.set_block_with_entity(dest, &mapped, be)?;
        }
        out_sel.union_with(&src.mapped(iso).ok_or(EditError::Overflow)?.clipped_to(size));
    }
    let mut clipped_entities = 0_u64;
    let selected: Vec<usize> = region
        .entities
        .iter()
        .enumerate()
        .filter(|(_, e)| entity_cell(e).is_some_and(|c| src.contains(c)))
        .map(|(i, _)| i)
        .collect();
    if !selected.is_empty() {
        let originals = region.entities.clone();
        let list = b.entities_mut();
        match mode {
            Mode::Lift => {
                let iso = isos.first().copied().unwrap_or(Iso::translation([0; 3]));
                let mut kept = Vec::with_capacity(originals.len());
                for (i, mut e) in originals.into_iter().enumerate() {
                    if selected.contains(&i) {
                        match transform_entity(&mut e, &iso) {
                            Some(cell) if region.contains(cell) => kept.push(e),
                            _ => clipped_entities = clipped_entities.saturating_add(1),
                        }
                    } else {
                        kept.push(e);
                    }
                }
                *list = kept;
            }
            Mode::Copy => {
                for iso in isos {
                    for &i in &selected {
                        let Some(mut e) = originals.get(i).cloned() else {
                            continue;
                        };
                        strip_uuid(&mut e);
                        match transform_entity(&mut e, iso) {
                            Some(cell) if region.contains(cell) => list.push(e),
                            _ => clipped_entities = clipped_entities.saturating_add(1),
                        }
                    }
                }
            }
        }
    }
    clipped = clipped.saturating_add(b.clipped);
    let mut edit = Edit::default();
    edit.push_blocks(sel.region, b.finish());
    Ok(Planned {
        edit,
        clipped,
        clipped_entities,
        selection: Some(out_sel),
    })
}

/// Moves the selected blocks (with block entities and the entities standing in them) by
/// `offset`. Source and destination may overlap; vacated positions become air.
///
/// # Errors
/// [`EditError::NoSuchRegion`], [`EditError::Overflow`].
pub fn move_selection(
    schem: &Schematic,
    sel: &Selection,
    offset: [i32; 3],
) -> Result<Planned, EditError> {
    transform_selection(schem, sel, &[Iso::translation(offset)], Mode::Lift)
}

/// Copies the selected blocks (with block entities, and entities duplicated without UUIDs)
/// by `offset`, leaving the source unchanged.
///
/// # Errors
/// [`EditError::NoSuchRegion`], [`EditError::Overflow`].
pub fn copy_selection(
    schem: &Schematic,
    sel: &Selection,
    offset: [i32; 3],
) -> Result<Planned, EditError> {
    transform_selection(schem, sel, &[Iso::translation(offset)], Mode::Copy)
}

/// Rotates the selection about the vertical axis through block `pivot` (clockwise seen from
/// above). Block states, block-entity positions, entity positions and yaw rotate with it.
///
/// # Errors
/// [`EditError::NoSuchRegion`], [`EditError::Overflow`].
pub fn rotate_selection(
    schem: &Schematic,
    sel: &Selection,
    pivot: [i32; 3],
    rotation: Rotation,
) -> Result<Planned, EditError> {
    let iso = Iso::new(pivot, pivot, None, Some(rotation));
    transform_selection(schem, sel, &[iso], Mode::Lift)
}

/// Mirrors the selection in place within its bounding box: [`Mirror::FrontBack`] flips X,
/// [`Mirror::LeftRight`] flips Z.
///
/// # Errors
/// [`EditError::NoSuchRegion`], [`EditError::EmptySelection`], [`EditError::Overflow`].
pub fn mirror_selection(
    schem: &Schematic,
    sel: &Selection,
    mirror: Mirror,
) -> Result<Planned, EditError> {
    let region = region_ref(schem, sel.region)?;
    let bounds: BlockBox = sel
        .clipped_to(region.size())
        .bounds()
        .ok_or(EditError::EmptySelection)?;
    let mut to = bounds.min;
    let axis = match mirror {
        Mirror::FrontBack => 0,
        Mirror::LeftRight => 2,
    };
    if let (Some(slot), Some(&hi)) = (to.get_mut(axis), bounds.max.get(axis)) {
        *slot = hi;
    }
    let iso = Iso::new(bounds.min, to, Some(mirror), None);
    transform_selection(schem, sel, &[iso], Mode::Lift)
}

/// Stamps `count` copies of the selection at `offset`, `2 * offset`, … (source unchanged).
/// The resulting selection covers the source and all copies.
///
/// # Errors
/// [`EditError::NoSuchRegion`], [`EditError::Overflow`].
pub fn array_selection(
    schem: &Schematic,
    sel: &Selection,
    offset: [i32; 3],
    count: u32,
) -> Result<Planned, EditError> {
    let mut isos = Vec::new();
    for k in 1..=count {
        let k = i32::try_from(k).map_err(|_| EditError::Overflow)?;
        let [x, y, z] = offset;
        let step = [
            x.checked_mul(k).ok_or(EditError::Overflow)?,
            y.checked_mul(k).ok_or(EditError::Overflow)?,
            z.checked_mul(k).ok_or(EditError::Overflow)?,
        ];
        isos.push(Iso::translation(step));
    }
    transform_selection(schem, sel, &isos, Mode::Copy)
}

pub fn place_from_source(
    b: &mut DeltaBuilder<'_>,
    source: &Region,
    cells: &Selection,
    iso: &Iso,
    skip_air: bool,
) -> Result<(u64, u64), EditError> {
    let mut clipped = 0_u64;
    let mut clipped_entities = 0_u64;
    let mut state_map = StateMapper::new(*iso);
    for pos in cells.positions() {
        let Some(state) = source.block(pos) else {
            continue;
        };
        if skip_air && state.is_air() {
            continue;
        }
        let Some(dest) = iso.apply(pos) else {
            clipped = clipped.saturating_add(1);
            continue;
        };
        let mapped = state_map.map(state);
        let be = source.block_entity(pos).cloned();
        b.set_block_with_entity(dest, &mapped, be)?;
    }
    let target = b.region();
    let mut added = Vec::new();
    for e in &source.entities {
        let mut e = e.clone();
        strip_uuid(&mut e);
        match transform_entity(&mut e, iso) {
            Some(cell) if target.contains(cell) => added.push(e),
            _ => clipped_entities = clipped_entities.saturating_add(1),
        }
    }
    if !added.is_empty() {
        b.entities_mut().extend(added);
    }
    Ok((clipped, clipped_entities))
}
