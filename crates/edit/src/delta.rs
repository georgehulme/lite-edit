//! Recorded edits (sparse deltas), application/reversal, and touched-section reporting.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use schematic::nbt::Compound;
use schematic::{BlockState, Region, Schematic};

use crate::EditError;
use crate::selection::section_of;
use crate::transform::{compound_bytes, set_block_entity_pos};

/// Sections (and other parts of the document) changed by applying or reverting an edit.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Touched {
    /// Per region index: section coordinates whose blocks changed, plus every neighbouring
    /// section (faces, edges and corners) sharing a border with a changed block, clipped to the
    /// region. Re-meshing exactly these sections is sufficient.
    pub sections: BTreeMap<usize, BTreeSet<[i32; 3]>>,
    /// Regions whose geometry, origin or name changed: rebuild them entirely.
    pub regions: BTreeSet<usize>,
    /// Regions whose entity list changed.
    pub entities: BTreeSet<usize>,
    /// Regions were inserted or removed, so region indices may have shifted.
    pub layout_changed: bool,
}

impl Touched {
    /// Whether nothing changed.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.sections.is_empty()
            && self.regions.is_empty()
            && self.entities.is_empty()
            && !self.layout_changed
    }

    /// Adds everything from `other`.
    pub fn merge(&mut self, other: Self) {
        for (region, set) in other.sections {
            self.sections.entry(region).or_default().extend(set);
        }
        self.regions.extend(other.regions);
        self.entities.extend(other.entities);
        self.layout_changed |= other.layout_changed;
    }

    fn touch_block(&mut self, region: usize, size: [i32; 3], pos: [i32; 3]) {
        let max_key = size.map(|s| section_of(s.saturating_sub(1)));
        let offsets = |c: i32, axis_max: i32| -> Vec<i32> {
            let key = section_of(c);
            let mut v = vec![key];
            if c.trailing_zeros() >= 4 && key > 0 {
                v.push(key.saturating_sub(1));
            }
            if c & 15 == 15 && key < axis_max {
                v.push(key.saturating_add(1));
            }
            v
        };
        let [x, y, z] = pos;
        let [mx, my, mz] = max_key;
        let set = self.sections.entry(region).or_default();
        for &kx in &offsets(x, mx) {
            for &ky in &offsets(y, my) {
                for &kz in &offsets(z, mz) {
                    set.insert([kx, ky, kz]);
                }
            }
        }
    }
}

type SectionBlocks = BTreeMap<[i32; 3], BTreeMap<[i32; 3], (u32, u32)>>;
type BlockEntityChange = (Option<Compound>, Option<Compound>);

/// Block, block-entity and entity changes to one region. States are stored as ids into an
/// edit-local table, and block changes are grouped by section.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RegionDelta {
    states: Vec<BlockState>,
    blocks: SectionBlocks,
    block_entities: BTreeMap<[i32; 3], BlockEntityChange>,
    entities: Option<(Vec<Compound>, Vec<Compound>)>,
}

impl RegionDelta {
    const fn is_empty(&self) -> bool {
        self.blocks.is_empty() && self.block_entities.is_empty() && self.entities.is_none()
    }

    fn block_count(&self) -> usize {
        self.blocks.values().map(BTreeMap::len).sum()
    }

    fn estimated_bytes(&self) -> usize {
        let states = self.states.iter().fold(0_usize, |acc, s| {
            s.properties()
                .iter()
                .fold(acc.saturating_add(64), |a, (k, v)| {
                    a.saturating_add(k.len()).saturating_add(v.len())
                })
        });
        let blocks = self.block_count().saturating_mul(48);
        let bes = self.block_entities.values().fold(0_usize, |acc, (a, b)| {
            acc.saturating_add(64)
                .saturating_add(a.as_ref().map_or(0, compound_bytes))
                .saturating_add(b.as_ref().map_or(0, compound_bytes))
        });
        let entities = self.entities.as_ref().map_or(0, |(a, b)| {
            a.iter()
                .chain(b)
                .fold(0_usize, |acc, c| acc.saturating_add(compound_bytes(c)))
        });
        states
            .saturating_add(blocks)
            .saturating_add(bes)
            .saturating_add(entities)
    }

    fn write(
        &self,
        region: &mut Region,
        index: usize,
        forward: bool,
        touched: &mut Touched,
    ) -> Result<(), EditError> {
        let size = region.size();
        for positions in self.blocks.values() {
            for (&pos, &(old, new)) in positions {
                let id = if forward { new } else { old };
                let state = usize::try_from(id)
                    .ok()
                    .and_then(|i| self.states.get(i))
                    .ok_or(EditError::Mismatch("state id out of range"))?;
                region.set_block(pos, state)?;
                touched.touch_block(index, size, pos);
            }
        }
        for (&pos, (old, new)) in &self.block_entities {
            if !region.contains(pos) {
                return Err(EditError::Mismatch("block entity outside the region"));
            }
            match if forward { new } else { old } {
                Some(be) => {
                    region.set_block_entity(pos, be.clone())?;
                }
                None => {
                    region.remove_block_entity(pos);
                }
            }
            touched.touch_block(index, size, pos);
        }
        if let Some((old, new)) = &self.entities {
            region.entities = if forward { new.clone() } else { old.clone() };
            touched.entities.insert(index);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Change {
    Blocks {
        region: usize,
        delta: RegionDelta,
    },
    InsertRegion {
        index: usize,
        region: Box<Region>,
    },
    RemoveRegion {
        index: usize,
        region: Box<Region>,
    },
    Rename {
        index: usize,
        from: String,
        to: String,
    },
    SetOrigin {
        index: usize,
        from: [i32; 3],
        to: [i32; 3],
    },
    ReplaceRegion {
        index: usize,
        old: Box<Region>,
        new: Box<Region>,
    },
}

fn region_bytes(r: &Region) -> usize {
    let sections = r
        .sections()
        .filter(|s| s.blocks.is_some())
        .count()
        .saturating_mul(16 * 1024 + 64);
    let bes = r.block_entities().values().fold(0_usize, |acc, c| {
        acc.saturating_add(compound_bytes(c)).saturating_add(16)
    });
    let entities = r
        .entities
        .iter()
        .fold(0_usize, |acc, c| acc.saturating_add(compound_bytes(c)));
    sections
        .saturating_add(bes)
        .saturating_add(entities)
        .saturating_add(r.palette().len().saturating_mul(64))
        .saturating_add(256)
}

fn region_at(schem: &mut Schematic, index: usize) -> Result<&mut Region, EditError> {
    schem
        .regions_mut()
        .get_mut(index)
        .ok_or(EditError::NoSuchRegion(index))
}

fn insert_region(schem: &mut Schematic, index: usize, region: &Region) -> Result<(), EditError> {
    if index > schem.regions().len() {
        return Err(EditError::NoSuchRegion(index));
    }
    schem.add_region(region.clone())?;
    if let Some(tail) = schem.regions_mut().get_mut(index..) {
        tail.rotate_right(1);
    }
    Ok(())
}

fn remove_region(schem: &mut Schematic, index: usize) -> Result<(), EditError> {
    let name = schem
        .regions()
        .get(index)
        .ok_or(EditError::NoSuchRegion(index))?
        .name()
        .to_owned();
    schem.remove_region(&name);
    Ok(())
}

impl Change {
    fn run(&self, schem: &mut Schematic, forward: bool) -> Result<Touched, EditError> {
        let mut touched = Touched::default();
        match self {
            Self::Blocks { region, delta } => {
                delta.write(region_at(schem, *region)?, *region, forward, &mut touched)?;
            }
            Self::InsertRegion { index, region } | Self::RemoveRegion { index, region } => {
                let inserting = matches!(self, Self::InsertRegion { .. }) == forward;
                if inserting {
                    insert_region(schem, *index, region)?;
                } else {
                    remove_region(schem, *index)?;
                }
                touched.layout_changed = true;
            }
            Self::Rename { index, from, to } => {
                let (a, b) = if forward { (from, to) } else { (to, from) };
                let current = schem
                    .regions()
                    .get(*index)
                    .ok_or(EditError::NoSuchRegion(*index))?;
                if current.name() != a {
                    return Err(EditError::Mismatch("region name differs"));
                }
                schem.rename_region(a, b)?;
                touched.regions.insert(*index);
            }
            Self::SetOrigin { index, from, to } => {
                region_at(schem, *index)?.set_position(if forward { *to } else { *from });
                touched.regions.insert(*index);
            }
            Self::ReplaceRegion { index, old, new } => {
                let slot = region_at(schem, *index)?;
                *slot = if forward {
                    (**new).clone()
                } else {
                    (**old).clone()
                };
                touched.regions.insert(*index);
                touched.entities.insert(*index);
            }
        }
        Ok(touched)
    }

    fn estimated_bytes(&self) -> usize {
        match self {
            Self::Blocks { delta, .. } => delta.estimated_bytes(),
            Self::InsertRegion { region, .. } | Self::RemoveRegion { region, .. } => {
                region_bytes(region)
            }
            Self::Rename { from, to, .. } => from.len().saturating_add(to.len()).saturating_add(64),
            Self::SetOrigin { .. } => 64,
            Self::ReplaceRegion { old, new, .. } => {
                region_bytes(old).saturating_add(region_bytes(new))
            }
        }
    }
}

/// A recorded, reversible change to a [`Schematic`].
///
/// Edits are produced by the planning functions in this crate against the current document,
/// then applied with [`Edit::apply`] (usually through [`crate::History::apply`]). Block changes
/// are stored as sparse per-section deltas (`pos → (old, new)`), with old/new block-entity
/// NBT and, when entities change, the old/new entity lists.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Edit {
    changes: Vec<Change>,
}

impl Edit {
    /// Whether the edit changes nothing.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Number of block positions whose state changes.
    #[must_use]
    pub fn block_change_count(&self) -> usize {
        self.changes
            .iter()
            .map(|c| match c {
                Change::Blocks { delta, .. } => delta.block_count(),
                _ => 0,
            })
            .sum()
    }

    /// A rough estimate of the memory held by the edit's undo data, in bytes.
    #[must_use]
    pub fn estimated_bytes(&self) -> usize {
        self.changes
            .iter()
            .fold(64, |acc, c| acc.saturating_add(c.estimated_bytes()))
    }

    /// Applies the edit. On error, already-applied parts are rolled back.
    ///
    /// # Errors
    /// [`EditError::NoSuchRegion`], [`EditError::Mismatch`] or [`EditError::Schematic`] if the
    /// document does not match the one the edit was planned against.
    pub fn apply(&self, schem: &mut Schematic) -> Result<Touched, EditError> {
        self.run(schem, true)
    }

    /// Reverts the edit (the document must be in the state right after [`Edit::apply`]).
    ///
    /// # Errors
    /// As for [`Edit::apply`].
    pub fn revert(&self, schem: &mut Schematic) -> Result<Touched, EditError> {
        self.run(schem, false)
    }

    fn run(&self, schem: &mut Schematic, forward: bool) -> Result<Touched, EditError> {
        let mut touched = Touched::default();
        let order: Vec<&Change> = if forward {
            self.changes.iter().collect()
        } else {
            self.changes.iter().rev().collect()
        };
        for (done, change) in order.iter().enumerate() {
            match change.run(schem, forward) {
                Ok(t) => touched.merge(t),
                Err(e) => {
                    // Block deltas are idempotent, so the failing change is undone as well.
                    let failed_is_blocks = matches!(change, Change::Blocks { .. });
                    let undo_to = if failed_is_blocks {
                        done.saturating_add(1)
                    } else {
                        done
                    };
                    for c in order.iter().take(undo_to).rev() {
                        let _ = c.run(schem, !forward);
                    }
                    return Err(e);
                }
            }
        }
        Ok(touched)
    }

    pub(crate) fn push_blocks(&mut self, region: usize, delta: RegionDelta) {
        if !delta.is_empty() {
            self.changes.push(Change::Blocks { region, delta });
        }
    }

    pub(crate) fn insert_region(index: usize, region: Region) -> Self {
        Self {
            changes: vec![Change::InsertRegion {
                index,
                region: Box::new(region),
            }],
        }
    }

    pub(crate) fn remove_region(index: usize, region: Region) -> Self {
        Self {
            changes: vec![Change::RemoveRegion {
                index,
                region: Box::new(region),
            }],
        }
    }

    pub(crate) fn rename(index: usize, from: String, to: String) -> Self {
        Self {
            changes: if from == to {
                Vec::new()
            } else {
                vec![Change::Rename { index, from, to }]
            },
        }
    }

    pub(crate) fn set_origin(index: usize, from: [i32; 3], to: [i32; 3]) -> Self {
        Self {
            changes: if from == to {
                Vec::new()
            } else {
                vec![Change::SetOrigin { index, from, to }]
            },
        }
    }

    pub(crate) fn replace_region(index: usize, old: Region, new: Region) -> Self {
        Self {
            changes: vec![Change::ReplaceRegion {
                index,
                old: Box::new(old),
                new: Box::new(new),
            }],
        }
    }
}

/// Collects changes to one region against its current contents, reading old values lazily.
/// Later writes to the same position override earlier ones; the recorded old value is always
/// the region's original.
pub struct DeltaBuilder<'a> {
    region: &'a Region,
    states: Vec<BlockState>,
    ids: HashMap<BlockState, u32>,
    blocks: BTreeMap<[i32; 3], (u32, u32)>,
    block_entities: BTreeMap<[i32; 3], BlockEntityChange>,
    entities: Option<Vec<Compound>>,
    /// Writes dropped because they fell outside the region.
    pub(crate) clipped: u64,
}

impl<'a> DeltaBuilder<'a> {
    pub(crate) fn new(region: &'a Region) -> Self {
        Self {
            region,
            states: Vec::new(),
            ids: HashMap::new(),
            blocks: BTreeMap::new(),
            block_entities: BTreeMap::new(),
            entities: None,
            clipped: 0,
        }
    }

    pub(crate) const fn region(&self) -> &'a Region {
        self.region
    }

    fn intern(&mut self, state: &BlockState) -> Result<u32, EditError> {
        if let Some(&id) = self.ids.get(state) {
            return Ok(id);
        }
        let id = u32::try_from(self.states.len()).map_err(|_| EditError::Overflow)?;
        self.states.push(state.clone());
        self.ids.insert(state.clone(), id);
        Ok(id)
    }

    /// The state at `pos` with pending changes applied.
    pub(crate) fn state(&self, pos: [i32; 3]) -> Option<&BlockState> {
        match self.blocks.get(&pos) {
            Some(&(_, new)) => usize::try_from(new).ok().and_then(|i| self.states.get(i)),
            None => self.region.block(pos),
        }
    }

    fn block_entity(&self, pos: [i32; 3]) -> Option<&Compound> {
        match self.block_entities.get(&pos) {
            Some((_, new)) => new.as_ref(),
            None => self.region.block_entity(pos),
        }
    }

    fn record_state(&mut self, pos: [i32; 3], state: &BlockState) -> Result<(), EditError> {
        let new = self.intern(state)?;
        if let Some(entry) = self.blocks.get_mut(&pos) {
            entry.1 = new;
        } else {
            let old_state = self
                .region
                .block(pos)
                .ok_or(EditError::Mismatch("position outside the region"))?;
            let old = self.intern(old_state)?;
            self.blocks.insert(pos, (old, new));
        }
        Ok(())
    }

    fn record_block_entity(&mut self, pos: [i32; 3], be: Option<Compound>) {
        if let Some(entry) = self.block_entities.get_mut(&pos) {
            entry.1 = be;
        } else {
            let old = self.region.block_entity(pos).cloned();
            self.block_entities.insert(pos, (old, be));
        }
    }

    /// Sets a block state. A block entity at `pos` is kept if the block name is unchanged and
    /// removed otherwise. Positions outside the region count as clipped.
    pub(crate) fn set_block(&mut self, pos: [i32; 3], state: &BlockState) -> Result<(), EditError> {
        if !self.region.contains(pos) {
            self.clipped = self.clipped.saturating_add(1);
            return Ok(());
        }
        let renamed = self.state(pos).is_none_or(|s| s.name() != state.name());
        if renamed && self.block_entity(pos).is_some() {
            self.record_block_entity(pos, None);
        }
        self.record_state(pos, state)
    }

    /// Sets a block state and its block entity (whose `x`/`y`/`z` are rewritten to `pos`).
    pub(crate) fn set_block_with_entity(
        &mut self,
        pos: [i32; 3],
        state: &BlockState,
        be: Option<Compound>,
    ) -> Result<(), EditError> {
        if !self.region.contains(pos) {
            self.clipped = self.clipped.saturating_add(1);
            return Ok(());
        }
        self.record_state(pos, state)?;
        let be = be.map(|mut c| {
            set_block_entity_pos(&mut c, pos);
            c
        });
        if be.is_some() || self.block_entity(pos).is_some() {
            self.record_block_entity(pos, be);
        }
        Ok(())
    }

    /// The region's entity list with pending changes, cloned on first access.
    pub(crate) fn entities_mut(&mut self) -> &mut Vec<Compound> {
        self.entities
            .get_or_insert_with(|| self.region.entities.clone())
    }

    /// Finishes the delta, dropping no-op entries.
    pub(crate) fn finish(self) -> RegionDelta {
        let Self {
            region,
            states,
            blocks,
            mut block_entities,
            entities,
            ..
        } = self;
        let blocks: BTreeMap<[i32; 3], (u32, u32)> =
            blocks.into_iter().filter(|(_, (o, n))| o != n).collect();
        // Keep unchanged block entities at changed blocks so they are re-inserted even if the
        // document drops block entities when a block changes.
        block_entities.retain(|pos, (o, n)| o != n || (o.is_some() && blocks.contains_key(pos)));
        let mut sectioned = SectionBlocks::new();
        for (pos, change) in blocks {
            sectioned
                .entry(pos.map(section_of))
                .or_default()
                .insert(pos, change);
        }
        let entities = entities
            .filter(|e| *e != region.entities)
            .map(|e| (region.entities.clone(), e));
        RegionDelta {
            states,
            blocks: sectioned,
            block_entities,
            entities,
        }
    }
}
