//! Planning functions for region-level edits.

use schematic::nbt::{Compound, List, Tag};
use schematic::{Region, Schematic};

use crate::ops::{Planned, region_ref};
use crate::transform::{Iso, add3, neg3, set_block_entity_pos, transform_entity};
use crate::{Edit, EditError};

fn check_name(schem: &Schematic, name: &str, except: Option<usize>) -> Result<(), EditError> {
    if name.trim().is_empty() {
        return Err(EditError::EmptyRegionName);
    }
    let taken = schem
        .regions()
        .iter()
        .enumerate()
        .any(|(i, r)| Some(i) != except && r.name() == name);
    if taken {
        return Err(EditError::DuplicateRegionName(name.to_owned()));
    }
    Ok(())
}

fn check_size(size: [i32; 3]) -> Result<(), EditError> {
    if size.iter().all(|&s| s > 0) {
        Ok(())
    } else {
        Err(EditError::InvalidSize(size))
    }
}

/// Appends a new all-air region with minimum corner `position` and positive `size`.
///
/// # Errors
/// [`EditError::EmptyRegionName`], [`EditError::DuplicateRegionName`],
/// [`EditError::InvalidSize`], or [`EditError::Schematic`] if the volume overflows.
pub fn create_region(
    schem: &Schematic,
    name: &str,
    position: [i32; 3],
    size: [i32; 3],
) -> Result<Edit, EditError> {
    check_name(schem, name, None)?;
    check_size(size)?;
    let region = Region::new(name, position, size)?;
    Ok(Edit::insert_region(schem.regions().len(), region))
}

/// Deletes the region at `index` (later regions shift down by one).
///
/// # Errors
/// [`EditError::NoSuchRegion`].
pub fn delete_region(schem: &Schematic, index: usize) -> Result<Edit, EditError> {
    let region = region_ref(schem, index)?.clone();
    Ok(Edit::remove_region(index, region))
}

/// Renames the region at `index`; names must be unique and non-empty.
///
/// # Errors
/// [`EditError::NoSuchRegion`], [`EditError::EmptyRegionName`],
/// [`EditError::DuplicateRegionName`].
pub fn rename_region(schem: &Schematic, index: usize, name: &str) -> Result<Edit, EditError> {
    let region = region_ref(schem, index)?;
    check_name(schem, name, Some(index))?;
    Ok(Edit::rename(
        index,
        region.name().to_owned(),
        name.to_owned(),
    ))
}

/// Moves the region at `index` so its minimum corner is `position` (contents move with it).
///
/// # Errors
/// [`EditError::NoSuchRegion`].
pub fn move_region(schem: &Schematic, index: usize, position: [i32; 3]) -> Result<Edit, EditError> {
    let region = region_ref(schem, index)?;
    Ok(Edit::set_origin(index, region.position(), position))
}

/// Crops or extends the region at `index` to region-local box `new_min` + `new_size`.
///
/// Contents keep their schematic-space position; blocks, block entities, entities
/// and pending ticks outside the new box are dropped (`clipped` counts non-air blocks,
/// `clipped_entities` entities). A negative Litematica size sign is not preserved.
///
/// # Errors
/// [`EditError::NoSuchRegion`], [`EditError::InvalidSize`], [`EditError::Overflow`],
/// [`EditError::Schematic`].
pub fn resize_region(
    schem: &Schematic,
    index: usize,
    new_min: [i32; 3],
    new_size: [i32; 3],
) -> Result<Planned, EditError> {
    check_size(new_size)?;
    let old = region_ref(schem, index)?;
    let position = add3(old.position(), new_min).ok_or(EditError::Overflow)?;
    let mut new = Region::new(old.name(), position, new_size)?;
    let shift = neg3(new_min).ok_or(EditError::Overflow)?;
    let iso = Iso::translation(shift);
    let mut clipped = 0_u64;
    for (pos, id) in old.non_air_blocks() {
        let Some(state) = old.palette().get(id) else {
            continue;
        };
        match iso.apply(pos) {
            Some(p) if new.contains(p) => new.set_block(p, state)?,
            _ => clipped = clipped.saturating_add(1),
        }
    }
    for (&pos, be) in old.block_entities() {
        if let Some(p) = iso.apply(pos).filter(|&p| new.contains(p)) {
            new.set_block_entity(p, be.clone())?;
        }
    }
    let mut clipped_entities = 0_u64;
    for e in &old.entities {
        let mut e = e.clone();
        match transform_entity(&mut e, &iso) {
            Some(cell) if new.contains(cell) => new.entities.push(e),
            _ => clipped_entities = clipped_entities.saturating_add(1),
        }
    }
    let shift_ticks = |ticks: &Option<List>| -> Option<List> {
        let list = ticks.as_ref()?;
        let kept = list.compounds().filter_map(|t| {
            let get = |k: &str| t.get(k).and_then(Tag::as_i32);
            let p = iso.apply([get("x")?, get("y")?, get("z")?])?;
            new.contains(p).then(|| {
                let mut t: Compound = t.clone();
                set_block_entity_pos(&mut t, p);
                t
            })
        });
        Some(List::of_compounds(kept))
    };
    let block_ticks = shift_ticks(&old.pending_block_ticks);
    let fluid_ticks = shift_ticks(&old.pending_fluid_ticks);
    new.pending_block_ticks = block_ticks;
    new.pending_fluid_ticks = fluid_ticks;
    new.extra.clone_from(&old.extra);
    Ok(Planned {
        edit: Edit::replace_region(index, old.clone(), new),
        clipped,
        clipped_entities,
        selection: None,
    })
}
