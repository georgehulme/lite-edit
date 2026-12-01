//! A box of blocks with block entities, entities and preserved extra data.

use std::collections::BTreeMap;

use crate::nbt::{Compound, List, TagType};
use crate::{BlockState, Palette, SchematicError};

/// Edge length of a block section.
pub const SECTION_SIZE: i32 = 16;
/// Blocks per section (`16^3`). Entries are indexed `x + z * 16 + y * 256`.
pub const SECTION_VOLUME: usize = 4096;

#[derive(Debug, Clone)]
struct Section {
    generation: u64,
    non_air: u32,
    blocks: Option<Box<[u32]>>,
}

impl Section {
    const fn empty() -> Self {
        Self {
            generation: 0,
            non_air: 0,
            blocks: None,
        }
    }
}

/// A read-only view of one 16x16x16 section.
#[derive(Debug, Clone, Copy)]
pub struct SectionRef<'a> {
    /// Section coordinates (region-local block coordinates divided by 16).
    pub coord: [i32; 3],
    /// Region generation at which this section last changed.
    pub generation: u64,
    /// Number of non-air blocks.
    pub non_air: u32,
    /// Block ids indexed `x + z * 16 + y * 256`; `None` when the section is all air.
    pub blocks: Option<&'a [u32]>,
}

/// A named box of blocks, positioned relative to the schematic origin.
///
/// Blocks are palette ids stored in 16x16x16 sections that are allocated only once they contain a
/// non-air block. Every block or block-entity change bumps the region's generation counter and
/// stamps it on the touched section; a section that becomes all air keeps its entry (with no
/// storage) so the change stays visible to [`Region::sections`].
#[derive(Debug, Clone)]
pub struct Region {
    name: String,
    position: [i32; 3],
    size: [i32; 3],
    negative: [bool; 3],
    volume: u64,
    palette: Palette,
    sections: BTreeMap<[i32; 3], Section>,
    generation: u64,
    non_air: u64,
    block_entities: BTreeMap<[i32; 3], Compound>,
    /// Entity compounds; `Pos` is region-local.
    pub entities: Vec<Compound>,
    /// Litematica `PendingBlockTicks`, kept verbatim (`None` if the source had none).
    pub pending_block_ticks: Option<List>,
    /// Litematica `PendingFluidTicks`, kept verbatim (`None` if the source had none).
    pub pending_fluid_ticks: Option<List>,
    /// Unrecognised region tags, re-emitted when writing the same format.
    pub extra: Compound,
    /// Element types of empty `TileEntities`/`Entities` lists in the source file, so writing
    /// them back is byte-exact (writers differ: `End` or `Compound`).
    pub(crate) empty_list_types: [TagType; 2],
}

impl Region {
    /// Creates an all-air region from a Litematica-style position and signed size.
    ///
    /// A negative size component means the region extends towards negative coordinates from
    /// `position`; it is normalised to a minimum corner and positive extent, and the sign is
    /// remembered so [`Region::litematica_position`]/[`Region::litematica_size`] reproduce the
    /// input.
    ///
    /// # Errors
    /// [`SchematicError::TooLarge`] if the corner or volume overflows.
    pub fn new(
        name: impl Into<String>,
        position: [i32; 3],
        size: [i32; 3],
    ) -> Result<Self, SchematicError> {
        let too_large = || SchematicError::TooLarge(size.map(i64::from));
        let normalise = |pos: i32, signed: i32| -> Option<(i32, i32, bool)> {
            if signed < 0 {
                let min = pos.checked_add(signed)?.checked_add(1)?;
                Some((min, signed.checked_neg()?, true))
            } else {
                Some((pos, signed, false))
            }
        };
        let per_axis = [0, 1, 2].map(|i| match (position.get(i), size.get(i)) {
            (Some(&pos), Some(&signed)) => normalise(pos, signed),
            _ => None,
        });
        let [Some(ax), Some(ay), Some(az)] = per_axis else {
            return Err(too_large());
        };
        let min = [ax.0, ay.0, az.0];
        let extent = [ax.1, ay.1, az.1];
        let negative = [ax.2, ay.2, az.2];
        let [ex, ey, ez] = extent.map(|e| u64::from(e.unsigned_abs()));
        let volume = ex
            .checked_mul(ey)
            .and_then(|v| v.checked_mul(ez))
            .ok_or_else(too_large)?;
        Ok(Self {
            name: name.into(),
            position: min,
            size: extent,
            negative,
            volume,
            palette: Palette::new(),
            sections: BTreeMap::new(),
            generation: 0,
            non_air: 0,
            block_entities: BTreeMap::new(),
            entities: Vec::new(),
            pending_block_ticks: None,
            pending_fluid_ticks: None,
            extra: Compound::new(),
            empty_list_types: [TagType::End; 2],
        })
    }

    /// The region's name (unique within a schematic).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn set_name(&mut self, name: String) {
        self.name = name;
    }

    /// Minimum corner relative to the schematic origin.
    #[must_use]
    pub const fn position(&self) -> [i32; 3] {
        self.position
    }

    /// Moves the region so its minimum corner is at `min`.
    pub const fn set_position(&mut self, min: [i32; 3]) {
        self.position = min;
    }

    /// Positive extent on each axis.
    #[must_use]
    pub const fn size(&self) -> [i32; 3] {
        self.size
    }

    /// Number of blocks in the box.
    #[must_use]
    pub const fn volume(&self) -> u64 {
        self.volume
    }

    /// The Litematica `Position`: the corner the signed size is measured from.
    #[must_use]
    pub fn litematica_position(&self) -> [i32; 3] {
        let mut out = self.position;
        for ((o, &s), &neg) in out.iter_mut().zip(&self.size).zip(&self.negative) {
            if neg {
                *o = o.saturating_add(s).saturating_sub(1);
            }
        }
        out
    }

    /// The Litematica `Size`, negative on axes that were negative in the source.
    #[must_use]
    pub fn litematica_size(&self) -> [i32; 3] {
        let mut out = self.size;
        for (o, &neg) in out.iter_mut().zip(&self.negative) {
            if neg {
                *o = o.saturating_neg();
            }
        }
        out
    }

    /// Whether `pos` (region-local) is inside the box.
    #[must_use]
    pub fn contains(&self, pos: [i32; 3]) -> bool {
        pos.iter().zip(&self.size).all(|(&p, &s)| p >= 0 && p < s)
    }

    /// The region's block palette (id 0 is air).
    #[must_use]
    pub const fn palette(&self) -> &Palette {
        &self.palette
    }

    /// Interns a state into the palette without placing it.
    ///
    /// # Errors
    /// [`SchematicError::TooLarge`] if the palette is full.
    pub fn intern(&mut self, state: &BlockState) -> Result<u32, SchematicError> {
        self.palette
            .intern(state)
            .ok_or(SchematicError::TooLarge([0; 3]))
    }

    /// Region generation: incremented on every block or block-entity change.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Number of non-air blocks.
    #[must_use]
    pub const fn non_air_count(&self) -> u64 {
        self.non_air
    }

    fn split(pos: [i32; 3]) -> ([i32; 3], usize) {
        let [x, y, z] = pos;
        let key = [x.wrapping_shr(4), y.wrapping_shr(4), z.wrapping_shr(4)];
        let index = (x & 15) | (z & 15).wrapping_shl(4) | (y & 15).wrapping_shl(8);
        (key, usize::try_from(index).unwrap_or_default())
    }

    /// The palette id at a region-local position, or `None` outside the box.
    #[must_use]
    pub fn block_id(&self, pos: [i32; 3]) -> Option<u32> {
        if !self.contains(pos) {
            return None;
        }
        let (key, index) = Self::split(pos);
        Some(
            self.sections
                .get(&key)
                .and_then(|s| s.blocks.as_ref())
                .and_then(|b| b.get(index).copied())
                .unwrap_or(0),
        )
    }

    /// The block state at a region-local position, or `None` outside the box.
    #[must_use]
    pub fn block(&self, pos: [i32; 3]) -> Option<&BlockState> {
        self.palette.get(self.block_id(pos)?)
    }

    /// Places `state` at a region-local position, interning it.
    ///
    /// A block entity at `pos` is removed if the block name changes (property-only changes keep
    /// it).
    ///
    /// # Errors
    /// [`SchematicError::OutOfBounds`] outside the box.
    pub fn set_block(&mut self, pos: [i32; 3], state: &BlockState) -> Result<(), SchematicError> {
        if !self.contains(pos) {
            return Err(SchematicError::OutOfBounds(pos));
        }
        let id = self.intern(state)?;
        self.set_block_id(pos, id)
    }

    /// Places palette id `id` at a region-local position, removing the block entity there if the
    /// block name changes.
    ///
    /// # Errors
    /// [`SchematicError::OutOfBounds`] outside the box, [`SchematicError::UnknownBlockId`] if `id`
    /// is not in the palette.
    pub fn set_block_id(&mut self, pos: [i32; 3], id: u32) -> Result<(), SchematicError> {
        let old = self.block_id(pos).ok_or(SchematicError::OutOfBounds(pos))?;
        let new_name = self
            .palette
            .get(id)
            .ok_or(SchematicError::UnknownBlockId(id))?
            .name_arc();
        if old == id {
            return Ok(());
        }
        if self.palette.get(old).map(BlockState::name_arc) != Some(new_name) {
            self.block_entities.remove(&pos);
        }
        let (key, index) = Self::split(pos);
        let next_generation = self.generation.wrapping_add(1);
        let section = self.sections.entry(key).or_insert_with(Section::empty);
        let blocks = section
            .blocks
            .get_or_insert_with(|| vec![0; SECTION_VOLUME].into_boxed_slice());
        if let Some(slot) = blocks.get_mut(index) {
            *slot = id;
        }
        if old == 0 {
            section.non_air = section.non_air.saturating_add(1);
            self.non_air = self.non_air.saturating_add(1);
        } else if id == 0 {
            section.non_air = section.non_air.saturating_sub(1);
            self.non_air = self.non_air.saturating_sub(1);
        }
        if section.non_air == 0 {
            section.blocks = None;
        }
        section.generation = next_generation;
        self.generation = next_generation;
        Ok(())
    }

    /// Stamps a new generation on the section containing `pos` (creating an empty entry if
    /// needed) without changing its blocks.
    fn touch(&mut self, pos: [i32; 3]) {
        let (key, _) = Self::split(pos);
        let next_generation = self.generation.wrapping_add(1);
        self.sections
            .entry(key)
            .or_insert_with(Section::empty)
            .generation = next_generation;
        self.generation = next_generation;
    }

    /// Block entities keyed by region-local position. Each compound also carries `x`/`y`/`z`
    /// (rewritten from the key on export) and usually `id`.
    #[must_use]
    pub const fn block_entities(&self) -> &BTreeMap<[i32; 3], Compound> {
        &self.block_entities
    }

    /// The block entity at a region-local position.
    #[must_use]
    pub fn block_entity(&self, pos: [i32; 3]) -> Option<&Compound> {
        self.block_entities.get(&pos)
    }

    /// Stores a block entity at `pos` (its `x`/`y`/`z` are set to `pos`) and bumps the
    /// section's generation. Returns the previous block entity there.
    ///
    /// # Errors
    /// [`SchematicError::OutOfBounds`] outside the box.
    pub fn set_block_entity(
        &mut self,
        pos: [i32; 3],
        mut block_entity: Compound,
    ) -> Result<Option<Compound>, SchematicError> {
        if !self.contains(pos) {
            return Err(SchematicError::OutOfBounds(pos));
        }
        crate::nbt_util::set_block_entity_pos(&mut block_entity, pos);
        self.touch(pos);
        Ok(self.block_entities.insert(pos, block_entity))
    }

    /// Removes the block entity at `pos`, bumping the section's generation if one was removed.
    pub fn remove_block_entity(&mut self, pos: [i32; 3]) -> Option<Compound> {
        let removed = self.block_entities.remove(&pos)?;
        if self.contains(pos) {
            self.touch(pos);
        }
        Some(removed)
    }

    /// Inserts a block entity as read from a file: no generation bump, and positions outside
    /// the box are kept so they survive a round trip.
    pub(crate) fn insert_block_entity_raw(&mut self, pos: [i32; 3], block_entity: Compound) {
        self.block_entities.insert(pos, block_entity);
    }

    /// Iterates non-air blocks as `(region-local position, palette id)`, section by section.
    pub fn non_air_blocks(&self) -> impl Iterator<Item = ([i32; 3], u32)> + '_ {
        self.sections.iter().flat_map(|(key, section)| {
            let [sx, sy, sz] = key.map(|c| c.wrapping_shl(4));
            section
                .blocks
                .iter()
                .flat_map(|b| b.iter().copied().enumerate())
                .filter(|&(_, id)| id != 0)
                .map(move |(i, id)| {
                    let i = i32::try_from(i).unwrap_or_default();
                    let pos = [
                        sx | (i & 15),
                        sy | (i.wrapping_shr(8) & 15),
                        sz | (i.wrapping_shr(4) & 15),
                    ];
                    (pos, id)
                })
        })
    }

    /// Iterates every section that has ever held a non-air block, in coordinate order.
    pub fn sections(&self) -> impl Iterator<Item = SectionRef<'_>> + '_ {
        self.sections.iter().map(|(&coord, s)| SectionRef {
            coord,
            generation: s.generation,
            non_air: s.non_air,
            blocks: s.blocks.as_deref(),
        })
    }

    /// The section at section coordinates `coord`, if it was ever allocated.
    #[must_use]
    pub fn section(&self, coord: [i32; 3]) -> Option<SectionRef<'_>> {
        self.sections.get(&coord).map(|s| SectionRef {
            coord,
            generation: s.generation,
            non_air: s.non_air,
            blocks: s.blocks.as_deref(),
        })
    }

    /// Block counts indexed by palette id (index 0 counts air).
    #[must_use]
    pub fn block_counts(&self) -> Vec<u64> {
        let mut counts = vec![0_u64; self.palette.len()];
        for (_, id) in self.non_air_blocks() {
            if let Some(c) = usize::try_from(id).ok().and_then(|i| counts.get_mut(i)) {
                *c = c.saturating_add(1);
            }
        }
        if let Some(air) = counts.first_mut() {
            *air = self.volume.saturating_sub(self.non_air);
        }
        counts
    }

    /// Visits all blocks in `x + z*sizeX + y*sizeX*sizeZ` order, one section lookup per run of up
    /// to 16 blocks along x.
    pub(crate) fn for_each_ordered(&self, mut f: impl FnMut(u32)) {
        let [sx, sy, sz] = self.size;
        for y in 0..sy {
            for z in 0..sz {
                let mut x = 0;
                while x < sx {
                    let run_end = (x | 15).saturating_add(1).min(sx);
                    let (key, base) = Self::split([x, y, z]);
                    let blocks = self.sections.get(&key).and_then(|s| s.blocks.as_deref());
                    for i in 0..run_end.saturating_sub(x) {
                        let index = base.saturating_add(usize::try_from(i).unwrap_or_default());
                        f(blocks.and_then(|b| b.get(index).copied()).unwrap_or(0));
                    }
                    x = run_end;
                }
            }
        }
    }

    /// Fills the region in [`Region::for_each_ordered`] order from `next`, which must yield ids
    /// already present in the palette.
    pub(crate) fn fill_ordered<E>(
        &mut self,
        mut next: impl FnMut() -> Result<u32, E>,
    ) -> Result<(), E> {
        let [sx, sy, sz] = self.size;
        let generation = self.generation.wrapping_add(1);
        let mut run = [0_u32; 16];
        for y in 0..sy {
            for z in 0..sz {
                let mut x = 0;
                while x < sx {
                    let run_end = (x | 15).saturating_add(1).min(sx);
                    let len = usize::try_from(run_end.saturating_sub(x)).unwrap_or_default();
                    let ids = run.get_mut(..len).unwrap_or_default();
                    let mut placed = 0_u32;
                    for slot in ids.iter_mut() {
                        *slot = next()?;
                        if *slot != 0 {
                            placed = placed.saturating_add(1);
                        }
                    }
                    if placed > 0 {
                        let (key, base) = Self::split([x, y, z]);
                        let section = self.sections.entry(key).or_insert_with(Section::empty);
                        let blocks = section
                            .blocks
                            .get_or_insert_with(|| vec![0; SECTION_VOLUME].into_boxed_slice());
                        if let Some(dst) = blocks.get_mut(base..base.saturating_add(len)) {
                            for (d, &s) in dst.iter_mut().zip(ids.iter()) {
                                let was = *d;
                                *d = s;
                                if was != 0 && s == 0 {
                                    section.non_air = section.non_air.saturating_sub(1);
                                    self.non_air = self.non_air.saturating_sub(1);
                                } else if was == 0 && s != 0 {
                                    section.non_air = section.non_air.saturating_add(1);
                                    self.non_air = self.non_air.saturating_add(1);
                                }
                            }
                        }
                        section.generation = generation;
                    }
                    x = run_end;
                }
            }
        }
        self.generation = generation;
        Ok(())
    }

    /// The states actually used (air first) and a map from palette id to index in that list.
    pub(crate) fn compact_palette(&self) -> (Vec<BlockState>, Vec<u32>) {
        let counts = self.block_counts();
        let mut states = vec![BlockState::air()];
        let mut map = vec![0_u32; counts.len()];
        for ((id, &count), slot) in counts.iter().enumerate().zip(map.iter_mut()).skip(1) {
            if count == 0 {
                continue;
            }
            if let Some(state) = u32::try_from(id).ok().and_then(|i| self.palette.get(i)) {
                *slot = u32::try_from(states.len()).unwrap_or_default();
                states.push(state.clone());
            }
        }
        (states, map)
    }
}

/// Logical equality: same name, geometry, block states at every position, and identical
/// block entities, entities, ticks and extra tags. Palette order and generations are ignored.
impl PartialEq for Region {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.position == other.position
            && self.size == other.size
            && self.negative == other.negative
            && self.non_air == other.non_air
            && self.block_entities == other.block_entities
            && self.entities == other.entities
            && self.pending_block_ticks == other.pending_block_ticks
            && self.pending_fluid_ticks == other.pending_fluid_ticks
            && self.extra == other.extra
            && self
                .non_air_blocks()
                .all(|(pos, id)| self.palette.get(id) == other.block(pos))
    }
}
