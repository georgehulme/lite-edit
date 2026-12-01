//! Block selections: disjoint boxes plus a per-section voxel bitmask, and magic select.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use schematic::{BlockState, Region};

use crate::transform::Iso;

/// An axis-aligned box of block positions with inclusive corners.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BlockBox {
    /// Minimum corner (inclusive).
    pub min: [i32; 3],
    /// Maximum corner (inclusive).
    pub max: [i32; 3],
}

impl BlockBox {
    /// The box spanned by two opposite corners, in any order.
    #[must_use]
    pub fn new(a: [i32; 3], b: [i32; 3]) -> Self {
        let [ax, ay, az] = a;
        let [bx, by, bz] = b;
        Self {
            min: [ax.min(bx), ay.min(by), az.min(bz)],
            max: [ax.max(bx), ay.max(by), az.max(bz)],
        }
    }

    /// A single block.
    #[must_use]
    pub const fn point(pos: [i32; 3]) -> Self {
        Self { min: pos, max: pos }
    }

    /// The box `[0, size - 1]` covering a region of `size`, or `None` if any axis is empty.
    #[must_use]
    pub fn of_size(size: [i32; 3]) -> Option<Self> {
        let [x, y, z] = size;
        Some(Self {
            min: [0; 3],
            max: [
                x.checked_sub(1).filter(|&v| v >= 0)?,
                y.checked_sub(1).filter(|&v| v >= 0)?,
                z.checked_sub(1).filter(|&v| v >= 0)?,
            ],
        })
    }

    /// Whether `pos` lies inside the box.
    #[must_use]
    pub fn contains(&self, pos: [i32; 3]) -> bool {
        (0..3).all(|i| {
            matches!(
                (pos.get(i), self.min.get(i), self.max.get(i)),
                (Some(p), Some(lo), Some(hi)) if p >= lo && p <= hi
            )
        })
    }

    /// The overlap of two boxes.
    #[must_use]
    pub fn intersect(&self, other: &Self) -> Option<Self> {
        let [a0, a1, a2] = self.min;
        let [b0, b1, b2] = self.max;
        let [c0, c1, c2] = other.min;
        let [d0, d1, d2] = other.max;
        let min = [a0.max(c0), a1.max(c1), a2.max(c2)];
        let max = [b0.min(d0), b1.min(d1), b2.min(d2)];
        let [n0, n1, n2] = min;
        let [x0, x1, x2] = max;
        (n0 <= x0 && n1 <= x1 && n2 <= x2).then_some(Self { min, max })
    }

    /// Number of blocks (saturating at `u64::MAX`).
    #[must_use]
    pub fn volume(&self) -> u64 {
        let extent = |lo: i32, hi: i32| -> u64 {
            u64::try_from(
                i64::from(hi)
                    .saturating_sub(i64::from(lo))
                    .saturating_add(1),
            )
            .unwrap_or_default()
        };
        let [a0, a1, a2] = self.min;
        let [b0, b1, b2] = self.max;
        extent(a0, b0)
            .saturating_mul(extent(a1, b1))
            .saturating_mul(extent(a2, b2))
    }

    /// `self` minus `other`, as at most six disjoint boxes.
    #[must_use]
    pub fn subtract(&self, other: &Self) -> Vec<Self> {
        let Some(cut) = self.intersect(other) else {
            return vec![*self];
        };
        let mut out = Vec::new();
        let mut rest = *self;
        for axis in 0..3 {
            let (Some(&lo), Some(&hi), Some(&cut_lo), Some(&cut_hi)) = (
                rest.min.get(axis),
                rest.max.get(axis),
                cut.min.get(axis),
                cut.max.get(axis),
            ) else {
                continue;
            };
            if lo < cut_lo
                && let Some(below_hi) = cut_lo.checked_sub(1)
            {
                let mut piece = rest;
                set_axis(&mut piece.max, axis, below_hi);
                out.push(piece);
            }
            if hi > cut_hi
                && let Some(above_lo) = cut_hi.checked_add(1)
            {
                let mut piece = rest;
                set_axis(&mut piece.min, axis, above_lo);
                out.push(piece);
            }
            set_axis(&mut rest.min, axis, cut_lo);
            set_axis(&mut rest.max, axis, cut_hi);
        }
        out
    }

    /// Section coordinates of every 16³ section the box overlaps.
    fn section_keys(&self) -> impl Iterator<Item = [i32; 3]> + use<> {
        let [a0, a1, a2] = self.min.map(section_of);
        let [b0, b1, b2] = self.max.map(section_of);
        (a0..=b0).flat_map(move |x| (a1..=b1).flat_map(move |y| (a2..=b2).map(move |z| [x, y, z])))
    }
}

fn set_axis(v: &mut [i32; 3], axis: usize, value: i32) {
    if let Some(slot) = v.get_mut(axis) {
        *slot = value;
    }
}

/// Section coordinate of a block coordinate (floor division by 16).
pub const fn section_of(c: i32) -> i32 {
    c.wrapping_shr(4)
}

/// The block box covered by section `key`.
pub fn section_box(key: [i32; 3]) -> BlockBox {
    let min = key.map(|k| k.wrapping_shl(4));
    BlockBox {
        min,
        max: min.map(|m| m | 15),
    }
}

/// One bit per block of a 16³ section, indexed `x + z * 16 + y * 256` (the region layout).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionMask {
    words: [u64; 64],
}

impl Default for SectionMask {
    fn default() -> Self {
        Self::new()
    }
}

impl SectionMask {
    /// An empty mask.
    #[must_use]
    pub const fn new() -> Self {
        Self { words: [0; 64] }
    }

    /// The raw words: bit `i % 64` of word `i / 64` is block index `i`.
    #[must_use]
    pub const fn words(&self) -> &[u64; 64] {
        &self.words
    }

    fn slot(local: [i32; 3]) -> Option<(usize, u32)> {
        let [x, y, z] = local;
        if !(0..16).contains(&x) || !(0..16).contains(&y) || !(0..16).contains(&z) {
            return None;
        }
        let index = u32::try_from(x | z.wrapping_shl(4) | y.wrapping_shl(8)).ok()?;
        Some((usize::try_from(index.wrapping_shr(6)).ok()?, index & 63))
    }

    /// Whether the block at section-local `local` (each axis `0..16`) is set.
    #[must_use]
    pub fn get(&self, local: [i32; 3]) -> bool {
        Self::slot(local)
            .and_then(|(w, b)| self.words.get(w).map(|word| word.wrapping_shr(b) & 1 == 1))
            .unwrap_or(false)
    }

    /// Sets or clears a section-local position; out-of-range positions are ignored.
    pub fn set(&mut self, local: [i32; 3], value: bool) {
        if let Some((w, b)) = Self::slot(local)
            && let Some(word) = self.words.get_mut(w)
        {
            let bit = 1_u64.wrapping_shl(b);
            if value {
                *word |= bit;
            } else {
                *word &= !bit;
            }
        }
    }

    /// Number of set blocks.
    #[must_use]
    pub fn count(&self) -> u32 {
        self.words.iter().map(|w| w.count_ones()).sum()
    }

    /// Whether no block is set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.words.iter().all(|&w| w == 0)
    }

    /// Section-local positions of set blocks in index order (`y`, then `z`, then `x`).
    pub fn iter(&self) -> impl Iterator<Item = [i32; 3]> + '_ {
        self.words.iter().zip(0_i32..).flat_map(|(&word, wi)| {
            let mut bits = word;
            std::iter::from_fn(move || {
                if bits == 0 {
                    return None;
                }
                let tz = i32::try_from(bits.trailing_zeros()).unwrap_or_default();
                bits &= bits.wrapping_sub(1);
                let index = wi.wrapping_shl(6) | tz;
                Some([
                    index & 15,
                    index.wrapping_shr(8) & 15,
                    index.wrapping_shr(4) & 15,
                ])
            })
        })
    }

    /// Sets every block of the section-local box `[min, max]` (clamped to the section).
    fn set_box(&mut self, min: [i32; 3], max: [i32; 3]) {
        let [x0, y0, z0] = min.map(|c| c.clamp(0, 15));
        let [x1, y1, z1] = max.map(|c| c.clamp(0, 15));
        if x0 > x1 {
            return;
        }
        let len = u32::try_from(x1.wrapping_sub(x0).wrapping_add(1)).unwrap_or_default();
        let run = 1_u64.wrapping_shl(len).wrapping_sub(1);
        for y in y0..=y1 {
            for z in z0..=z1 {
                let row = z | y.wrapping_shl(4);
                let Ok(w) = usize::try_from(row.wrapping_shr(2)) else {
                    continue;
                };
                let shift = u32::try_from((row & 3).wrapping_shl(4) | x0).unwrap_or_default();
                if let Some(word) = self.words.get_mut(w) {
                    *word |= run.wrapping_shl(shift);
                }
            }
        }
    }

    fn or_assign(&mut self, other: &Self) {
        for (a, b) in self.words.iter_mut().zip(&other.words) {
            *a |= b;
        }
    }

    fn and_assign(&mut self, other: &Self) {
        for (a, b) in self.words.iter_mut().zip(&other.words) {
            *a &= b;
        }
    }

    fn and_not_assign(&mut self, other: &Self) {
        for (a, b) in self.words.iter_mut().zip(&other.words) {
            *a &= !b;
        }
    }
}

fn local_in_section(pos: [i32; 3]) -> ([i32; 3], [i32; 3]) {
    (pos.map(section_of), pos.map(|c| c & 15))
}

fn world_pos(key: [i32; 3], local: [i32; 3]) -> [i32; 3] {
    let [kx, ky, kz] = key.map(|k| k.wrapping_shl(4));
    let [lx, ly, lz] = local;
    [kx | lx, ky | ly, kz | lz]
}

/// A set of block positions in one region's local coordinates.
///
/// Stored as pairwise-disjoint boxes plus a voxel set (per-section bitmasks) disjoint from the
/// boxes, so [`Selection::count`] is exact however the selection was built. Set operations
/// are purely geometric; the `region` of the other operand is ignored.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Selection {
    /// Index of the region (in [`schematic::Schematic::regions`]) the positions refer to.
    pub region: usize,
    boxes: Vec<BlockBox>,
    voxels: BTreeMap<[i32; 3], Box<SectionMask>>,
}

impl Selection {
    /// An empty selection in region `region`.
    #[must_use]
    pub const fn new(region: usize) -> Self {
        Self {
            region,
            boxes: Vec::new(),
            voxels: BTreeMap::new(),
        }
    }

    /// A selection of one box.
    #[must_use]
    pub fn from_box(region: usize, bx: BlockBox) -> Self {
        Self {
            region,
            boxes: vec![bx],
            voxels: BTreeMap::new(),
        }
    }

    /// The disjoint boxes (the voxel part is not included).
    #[must_use]
    pub fn boxes(&self) -> &[BlockBox] {
        &self.boxes
    }

    /// Whether no position is selected.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.boxes.is_empty() && self.voxels.is_empty()
    }

    /// Whether `pos` is selected.
    #[must_use]
    pub fn contains(&self, pos: [i32; 3]) -> bool {
        if self.boxes.iter().any(|b| b.contains(pos)) {
            return true;
        }
        let (key, local) = local_in_section(pos);
        self.voxels.get(&key).is_some_and(|m| m.get(local))
    }

    /// Exact number of selected positions (saturating).
    #[must_use]
    pub fn count(&self) -> u64 {
        let boxes = self
            .boxes
            .iter()
            .map(BlockBox::volume)
            .fold(0_u64, u64::saturating_add);
        self.voxels
            .values()
            .map(|m| u64::from(m.count()))
            .fold(boxes, u64::saturating_add)
    }

    /// The smallest box containing every selected position.
    #[must_use]
    pub fn bounds(&self) -> Option<BlockBox> {
        let mut out: Option<BlockBox> = None;
        let mut grow = |b: BlockBox| {
            out = Some(out.map_or(b, |o| BlockBox {
                min: [0, 1, 2].map(|i| match (o.min.get(i), b.min.get(i)) {
                    (Some(&a), Some(&c)) => a.min(c),
                    _ => 0,
                }),
                max: [0, 1, 2].map(|i| match (o.max.get(i), b.max.get(i)) {
                    (Some(&a), Some(&c)) => a.max(c),
                    _ => 0,
                }),
            }));
        };
        for b in &self.boxes {
            grow(*b);
        }
        for (&key, mask) in &self.voxels {
            for local in mask.iter() {
                grow(BlockBox::point(world_pos(key, local)));
            }
        }
        out
    }

    /// Adds a box.
    pub fn add_box(&mut self, bx: BlockBox) {
        let mut pieces = vec![bx];
        for existing in &self.boxes {
            pieces = pieces.iter().flat_map(|p| p.subtract(existing)).collect();
            if pieces.is_empty() {
                break;
            }
        }
        self.clear_voxels_in(&bx);
        self.boxes.extend(pieces);
    }

    /// Removes a box.
    pub fn subtract_box(&mut self, bx: BlockBox) {
        self.boxes = self.boxes.iter().flat_map(|b| b.subtract(&bx)).collect();
        self.clear_voxels_in(&bx);
    }

    /// Adds a single position.
    pub fn insert(&mut self, pos: [i32; 3]) {
        if self.boxes.iter().any(|b| b.contains(pos)) {
            return;
        }
        let (key, local) = local_in_section(pos);
        self.voxels.entry(key).or_default().set(local, true);
    }

    /// Removes a single position.
    pub fn remove(&mut self, pos: [i32; 3]) {
        self.subtract_box(BlockBox::point(pos));
    }

    /// `self ∪ other`.
    pub fn union_with(&mut self, other: &Self) {
        for b in &other.boxes {
            self.add_box(*b);
        }
        for (&key, mask) in &other.voxels {
            let mut m = (**mask).clone();
            m.and_not_assign(&raster(&self.boxes, key));
            if !m.is_empty() {
                self.voxels.entry(key).or_default().or_assign(&m);
            }
        }
    }

    /// `self ∖ other`.
    pub fn subtract_selection(&mut self, other: &Self) {
        for b in &other.boxes {
            self.subtract_box(*b);
        }
        for (&key, mask) in &other.voxels {
            self.subtract_mask(key, mask);
        }
    }

    /// `self ∩ other`.
    pub fn intersect_with(&mut self, other: &Self) {
        let boxes: Vec<BlockBox> = self
            .boxes
            .iter()
            .flat_map(|a| other.boxes.iter().filter_map(|b| a.intersect(b)))
            .collect();
        let keys: BTreeSet<[i32; 3]> = self
            .voxels
            .keys()
            .chain(other.voxels.keys())
            .copied()
            .collect();
        let mut voxels = BTreeMap::new();
        for key in keys {
            let mut m = self.mask_at(key);
            m.and_assign(&other.mask_at(key));
            m.and_not_assign(&raster(&boxes, key));
            if !m.is_empty() {
                voxels.insert(key, Box::new(m));
            }
        }
        self.boxes = boxes;
        self.voxels = voxels;
    }

    /// Everything inside a region of `size` that is not selected.
    #[must_use]
    pub fn inverted(&self, size: [i32; 3]) -> Self {
        let mut out = Self::new(self.region);
        if let Some(full) = BlockBox::of_size(size) {
            out.boxes.push(full);
            out.subtract_selection(self);
        }
        out
    }

    /// The part of the selection inside a region of `size`.
    #[must_use]
    pub fn clipped_to(&self, size: [i32; 3]) -> Self {
        let mut out = self.clone();
        if let Some(full) = BlockBox::of_size(size) {
            out.intersect_with(&Self::from_box(self.region, full));
        } else {
            out.boxes.clear();
            out.voxels.clear();
        }
        out
    }

    /// The selection shifted by `offset`, or `None` on coordinate overflow.
    #[must_use]
    pub fn translated(&self, offset: [i32; 3]) -> Option<Self> {
        self.mapped(&Iso::translation(offset))
    }

    /// Selected positions grouped per section, as `(section coordinate, mask)` in section order.
    pub fn section_masks(&self) -> impl Iterator<Item = ([i32; 3], SectionMask)> + '_ {
        let mut keys: BTreeSet<[i32; 3]> = self.voxels.keys().copied().collect();
        for b in &self.boxes {
            keys.extend(b.section_keys());
        }
        keys.into_iter().filter_map(|key| {
            let m = self.mask_at(key);
            (!m.is_empty()).then_some((key, m))
        })
    }

    /// Every selected position, in a deterministic order: by section coordinate
    /// (lexicographic `[x, y, z]`), then by `y`, `z`, `x` within the section.
    pub fn positions(&self) -> impl Iterator<Item = [i32; 3]> + '_ {
        self.section_masks().flat_map(|(key, mask)| {
            mask.iter()
                .map(move |local| world_pos(key, local))
                .collect::<Vec<_>>()
        })
    }

    pub(crate) fn mapped(&self, iso: &Iso) -> Option<Self> {
        let mut out = Self::new(self.region);
        for b in &self.boxes {
            out.boxes
                .push(BlockBox::new(iso.apply(b.min)?, iso.apply(b.max)?));
        }
        for (&key, mask) in &self.voxels {
            for local in mask.iter() {
                let (k, l) = local_in_section(iso.apply(world_pos(key, local))?);
                out.voxels.entry(k).or_default().set(l, true);
            }
        }
        Some(out)
    }

    fn mask_at(&self, key: [i32; 3]) -> SectionMask {
        let mut m = raster(&self.boxes, key);
        if let Some(v) = self.voxels.get(&key) {
            m.or_assign(v);
        }
        m
    }

    fn clear_voxels_in(&mut self, bx: &BlockBox) {
        self.voxels.retain(|&key, mask| {
            mask.and_not_assign(&raster(std::slice::from_ref(bx), key));
            !mask.is_empty()
        });
    }

    fn subtract_mask(&mut self, key: [i32; 3], mask: &SectionMask) {
        let sb = section_box(key);
        let mut moved = SectionMask::new();
        let mut boxes = Vec::with_capacity(self.boxes.len());
        for b in &self.boxes {
            if let Some(inside) = b.intersect(&sb) {
                boxes.extend(b.subtract(&sb));
                moved.or_assign(&raster(std::slice::from_ref(&inside), key));
            } else {
                boxes.push(*b);
            }
        }
        self.boxes = boxes;
        let entry = self.voxels.entry(key).or_default();
        entry.or_assign(&moved);
        entry.and_not_assign(mask);
        if entry.is_empty() {
            self.voxels.remove(&key);
        }
    }
}

fn raster(boxes: &[BlockBox], key: [i32; 3]) -> SectionMask {
    let sb = section_box(key);
    let mut m = SectionMask::new();
    for b in boxes {
        if let Some(i) = b.intersect(&sb) {
            let min = i.min.map(|c| c & 15);
            let max = i.max.map(|c| c & 15);
            m.set_box(min, max);
        }
    }
    m
}

/// How magic select compares blocks with the seed block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MatchMode {
    /// Same block state, properties included.
    #[default]
    ExactState,
    /// Same block name, properties ignored.
    BlockName,
}

/// Which matching blocks magic select collects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MagicScope {
    /// Blocks connected to the seed through face neighbours (6-connectivity).
    #[default]
    Connected,
    /// Every matching block in the region.
    Global,
}

/// Options for [`magic_select`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MagicOptions {
    /// Block comparison.
    pub mode: MatchMode,
    /// Connected flood fill or whole-region match.
    pub scope: MagicScope,
}

/// Selects blocks matching the block at `seed` (region-local) in region `region` of the
/// schematic. Returns `None` if `seed` lies outside the region.
#[must_use]
pub fn magic_select(
    region: &Region,
    region_index: usize,
    seed: [i32; 3],
    options: MagicOptions,
) -> Option<Selection> {
    let seed_state = region.block(seed)?;
    let matches_state = |s: &BlockState| match options.mode {
        MatchMode::ExactState => s == seed_state,
        MatchMode::BlockName => s.name() == seed_state.name(),
    };
    let table: Vec<bool> = region
        .palette()
        .states()
        .iter()
        .map(matches_state)
        .collect();
    let matches = |pos: [i32; 3]| {
        region
            .block_id(pos)
            .and_then(|id| usize::try_from(id).ok())
            .and_then(|i| table.get(i).copied())
            .unwrap_or(false)
    };
    let mut out = Selection::new(region_index);
    match options.scope {
        MagicScope::Global => {
            if table.first().copied().unwrap_or(false) {
                let [sx, sy, sz] = region.size();
                for y in 0..sy {
                    for z in 0..sz {
                        for x in 0..sx {
                            if matches([x, y, z]) {
                                out.insert([x, y, z]);
                            }
                        }
                    }
                }
            } else {
                for (pos, _) in region.non_air_blocks() {
                    if matches(pos) {
                        out.insert(pos);
                    }
                }
            }
        }
        MagicScope::Connected => {
            let mut queue = VecDeque::from([seed]);
            out.insert(seed);
            while let Some([x, y, z]) = queue.pop_front() {
                let neighbours = [
                    [x.checked_sub(1), Some(y), Some(z)],
                    [x.checked_add(1), Some(y), Some(z)],
                    [Some(x), y.checked_sub(1), Some(z)],
                    [Some(x), y.checked_add(1), Some(z)],
                    [Some(x), Some(y), z.checked_sub(1)],
                    [Some(x), Some(y), z.checked_add(1)],
                ];
                for n in neighbours {
                    let [Some(nx), Some(ny), Some(nz)] = n else {
                        continue;
                    };
                    let n = [nx, ny, nz];
                    if !out.contains(n) && matches(n) {
                        out.insert(n);
                        queue.push_back(n);
                    }
                }
            }
        }
    }
    Some(out)
}
