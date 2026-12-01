//! Block and sky light for a schematic region.
//!
//! Schematics store no light, so it is computed here, approximating vanilla's light engine:
//!
//! - **Block light** floods out from emitters ([`BlockTable::light_emission`]); every step into a
//!   neighbour costs `max(1, opacity)` where opacity is [`BlockTable::light_opacity`].
//! - **Sky light** is 15 above the region's top face. It travels straight down without loss
//!   through blocks with opacity 0, then floods sideways (and downwards past occluders) with the
//!   same per-step cost as block light. Nothing enters through the region's sides or bottom.
//!
//! Light is stored per 16x16x16 section as one byte per block holding two nibbles
//! (`block << 4 | sky`); sections whose every block has the default value (sky 15, block 0, i.e.
//! open air under open sky) are not allocated. [`LightData::fill_view`] copies a section plus a
//! one-block border into a flat array for the mesher.
//!
//! ## Incremental updates
//! [`LightData::update`] relights only a box around the changed positions: their bounding box
//! grown by 15 blocks horizontally and upwards and extended down to the region's floor. Every
//! step away from a changed block costs at least one level except sky light falling straight
//! down at level 15, so no light value outside that box can depend on the changed blocks. Inside
//! the box the light is reset and re-flooded from emitters, the open sky (or the stored light of
//! the cells just above the box) and the stored light of the cells bordering the box, which is
//! exactly the fixpoint a full recompute would reach.

use blockdata::BlockTable;
use schematic::{Region, SECTION_VOLUME};

use crate::util::{Pos, add};

/// Packed light of open air: block 0, sky 15.
const OPEN_AIR: u8 = 0x0F;
/// Packed full-bright light: block 15, sky 15.
const FULL_BRIGHT: u8 = 0xFF;
/// Edge length of a section view including its one-block border.
pub const VIEW_SIZE: usize = 18;
/// Cells in a section view (`18^3`), indexed `(x+1) + (z+1)*18 + (y+1)*324`.
pub const VIEW_VOLUME: usize = VIEW_SIZE * VIEW_SIZE * VIEW_SIZE;

const NEIGHBOURS: [Pos; 6] = [
    [0, -1, 0],
    [0, 1, 0],
    [0, 0, -1],
    [0, 0, 1],
    [-1, 0, 0],
    [1, 0, 0],
];

/// Per-block byte storage in lazily allocated sections, with a default for missing sections.
#[derive(Debug, Clone)]
struct Grid {
    dims: [i32; 3],
    sections: Vec<Option<Box<[u8; SECTION_VOLUME]>>>,
    default: u8,
}

impl Grid {
    fn new(size: [i32; 3], default: u8) -> Self {
        let dims = size.map(|s| s.max(0).wrapping_add(15).wrapping_shr(4));
        let count = dims
            .iter()
            .map(|&d| usize::try_from(d).unwrap_or(0))
            .fold(1_usize, usize::saturating_mul);
        Self {
            dims,
            sections: vec![None; count],
            default,
        }
    }

    fn locate(&self, pos: Pos) -> Option<(usize, usize)> {
        let [x, y, z] = pos;
        if x < 0 || y < 0 || z < 0 {
            return None;
        }
        let [sx, sy, sz] = [x, y, z].map(|c| c.wrapping_shr(4));
        let [dx, dy, dz] = self.dims;
        if sx >= dx || sy >= dy || sz >= dz {
            return None;
        }
        let section = sx.wrapping_add(dx.wrapping_mul(sz.wrapping_add(dz.wrapping_mul(sy))));
        let index = (x & 15) | (z & 15).wrapping_shl(4) | (y & 15).wrapping_shl(8);
        Some((usize::try_from(section).ok()?, usize::try_from(index).ok()?))
    }

    fn get(&self, pos: Pos) -> u8 {
        self.locate(pos)
            .and_then(|(s, i)| self.sections.get(s)?.as_ref()?.get(i).copied())
            .unwrap_or(self.default)
    }

    fn set(&mut self, pos: Pos, value: u8) {
        let Some((s, i)) = self.locate(pos) else {
            return;
        };
        let default = self.default;
        let Some(slot) = self.sections.get_mut(s) else {
            return;
        };
        if slot.is_none() && value == default {
            return;
        }
        if let Some(cell) = slot
            .get_or_insert_with(|| Box::new([default; SECTION_VOLUME]))
            .get_mut(i)
        {
            *cell = value;
        }
    }
}

/// Which light channel a flood fill works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Channel {
    Block,
    Sky,
}

impl Channel {
    const fn read(self, packed: u8) -> u8 {
        match self {
            Self::Block => packed >> 4,
            Self::Sky => packed & 15,
        }
    }

    const fn write(self, packed: u8, level: u8) -> u8 {
        match self {
            Self::Block => (packed & 0x0F) | (level << 4),
            Self::Sky => (packed & 0xF0) | (level & 15),
        }
    }
}

/// Light level after one step from `level` into a block with `opacity`.
fn step(level: u8, opacity: u8, channel: Channel, downwards: bool) -> u8 {
    if channel == Channel::Sky && downwards && level == 15 && opacity == 0 {
        15
    } else {
        level.saturating_sub(opacity.max(1))
    }
}

/// An inclusive box of region-local block positions.
#[derive(Debug, Clone, Copy)]
struct Bounds {
    lo: Pos,
    hi: Pos,
}

impl Bounds {
    fn contains(&self, p: Pos) -> bool {
        (0..3).all(|i| {
            let (Some(&c), Some(&lo), Some(&hi)) = (p.get(i), self.lo.get(i), self.hi.get(i))
            else {
                return false;
            };
            c >= lo && c <= hi
        })
    }

    fn positions(self) -> impl Iterator<Item = Pos> {
        let [lx, ly, lz] = self.lo;
        let [hx, hy, hz] = self.hi;
        (ly..=hy).flat_map(move |y| (lz..=hz).flat_map(move |z| (lx..=hx).map(move |x| [x, y, z])))
    }
}

/// Light opacity and emission of the blocks inside a relight box.
struct Materials {
    opacity: Grid,
    emitters: Vec<(Pos, u8)>,
}

impl Materials {
    fn gather(region: &Region, table: &BlockTable, bounds: Bounds) -> Self {
        let palette = region.palette();
        let per_id: Vec<(u8, u8)> = palette
            .states()
            .iter()
            .map(|s| {
                if s.is_air() {
                    (0, 0)
                } else {
                    (
                        table.light_opacity(s.name()),
                        table.light_emission(s.name(), s.properties()),
                    )
                }
            })
            .collect();
        let mut opacity = Grid::new(region.size(), 0);
        let mut emitters = Vec::new();
        let section_lo = bounds.lo.map(|c| c.wrapping_shr(4));
        let section_hi = bounds.hi.map(|c| c.wrapping_shr(4));
        for section in region.sections() {
            let inside = (0..3).all(|i| {
                matches!(
                    (section.coord.get(i), section_lo.get(i), section_hi.get(i)),
                    (Some(c), Some(lo), Some(hi)) if c >= lo && c <= hi
                )
            });
            let Some(blocks) = section.blocks.filter(|_| inside) else {
                continue;
            };
            let base = section.coord.map(|c| c.wrapping_shl(4));
            for (i, &id) in (0_i32..).zip(blocks) {
                if id == 0 {
                    continue;
                }
                let (op, emit) = usize::try_from(id)
                    .ok()
                    .and_then(|id| per_id.get(id).copied())
                    .unwrap_or((15, 0));
                let pos = add(
                    base,
                    [i & 15, i.wrapping_shr(8) & 15, i.wrapping_shr(4) & 15],
                );
                opacity.set(pos, op);
                if emit > 0 && bounds.contains(pos) {
                    emitters.push((pos, emit));
                }
            }
        }
        Self { opacity, emitters }
    }
}

/// Computed light for one region. Cheap to query from many threads.
#[derive(Debug, Clone)]
pub struct LightData {
    size: [i32; 3],
    grid: Grid,
    full_bright: bool,
}

impl LightData {
    /// Computes block and sky light for every block of `region`.
    #[must_use]
    pub fn compute(region: &Region, table: &BlockTable) -> Self {
        let size = region.size();
        let mut light = Self {
            size,
            grid: Grid::new(size, OPEN_AIR),
            full_bright: false,
        };
        if size.iter().all(|&s| s > 0) {
            let bounds = Bounds {
                lo: [0; 3],
                hi: size.map(|s| s.wrapping_sub(1)),
            };
            light.relight(region, table, bounds);
        }
        light
    }

    /// Light data that reports level 15 for both channels everywhere ("full bright").
    #[must_use]
    pub fn full_bright(region: &Region) -> Self {
        Self {
            size: region.size(),
            grid: Grid::new([0; 3], FULL_BRIGHT),
            full_bright: true,
        }
    }

    /// Whether this is [`Self::full_bright`] data.
    #[must_use]
    pub const fn is_full_bright(&self) -> bool {
        self.full_bright
    }

    /// Updates the light after the blocks at `changed` (region-local) were modified, relighting
    /// only the affected neighbourhood (see the module docs). Recomputes everything if the region
    /// was resized. Returns the section coordinates whose meshes may need rebuilding (the relit
    /// box plus a one-block margin, since section views include a border).
    pub fn update(&mut self, region: &Region, table: &BlockTable, changed: &[Pos]) -> Vec<Pos> {
        let size = region.size();
        if self.full_bright {
            self.size = size;
            return Vec::new();
        }
        let top = size.map(|s| s.wrapping_sub(1));
        if size != self.size {
            *self = Self::compute(region, table);
            return section_range([0; 3], top);
        }
        let mut in_region = changed.iter().copied().filter(|&p| region.contains(p));
        let Some(first) = in_region.next() else {
            return Vec::new();
        };
        let (lo, hi) = in_region.fold((first, first), |(lo, hi), p| (min3(lo, p), max3(hi, p)));
        let bounds = Bounds {
            lo: [
                lo[0].saturating_sub(15).max(0),
                0,
                lo[2].saturating_sub(15).max(0),
            ],
            hi: min3(add(hi, [15; 3]), top),
        };
        self.relight(region, table, bounds);
        section_range(add(bounds.lo, [-1; 3]), add(bounds.hi, [1; 3]))
    }

    /// Block and sky light (`(block, sky)`, each 0-15) at a region-local position. Outside the
    /// region this is open air: `(0, 15)`.
    #[must_use]
    pub fn get(&self, pos: Pos) -> (u8, u8) {
        let packed = self.packed(pos);
        (packed >> 4, packed & 15)
    }

    fn packed(&self, pos: Pos) -> u8 {
        if self.full_bright {
            return FULL_BRIGHT;
        }
        let inside = pos.iter().zip(&self.size).all(|(&p, &s)| p >= 0 && p < s);
        if inside { self.grid.get(pos) } else { OPEN_AIR }
    }

    /// Copies the light of section `coord` plus a one-block border into `out` as packed bytes
    /// (`block << 4 | sky`), indexed `(x+1) + (z+1)*18 + (y+1)*324` for local `x, y, z` in
    /// `-1..=16`. `out` should hold [`VIEW_VOLUME`] bytes; extra bytes are left untouched.
    pub fn fill_view(&self, coord: Pos, out: &mut [u8]) {
        let base = coord.map(|c| c.wrapping_shl(4).wrapping_sub(1));
        let mut cells = out.iter_mut();
        for y in 0..18 {
            for z in 0..18 {
                for x in 0..18 {
                    if let Some(cell) = cells.next() {
                        *cell = self.packed(add(base, [x, y, z]));
                    }
                }
            }
        }
    }

    /// Recomputes both channels inside `bounds`, treating the light outside as fixed.
    fn relight(&mut self, region: &Region, table: &BlockTable, bounds: Bounds) {
        let materials = Materials::gather(region, table, bounds);
        for pos in bounds.positions() {
            self.grid.set(pos, 0);
        }
        self.sky_columns(&materials, bounds);
        for channel in [Channel::Sky, Channel::Block] {
            let mut queue = Buckets::default();
            if channel == Channel::Sky {
                self.seed_sky(&materials, bounds, &mut queue);
            } else {
                for &(pos, level) in &materials.emitters {
                    self.raise(pos, channel, level, &mut queue);
                }
            }
            self.seed_border(&materials, bounds, channel, &mut queue);
            self.flood(&materials, bounds, channel, &mut queue);
        }
    }

    fn level(&self, pos: Pos, channel: Channel) -> u8 {
        channel.read(self.grid.get(pos))
    }

    fn raise(&mut self, pos: Pos, channel: Channel, level: u8, queue: &mut Buckets) {
        let packed = self.grid.get(pos);
        if level > channel.read(packed) {
            self.grid.set(pos, channel.write(packed, level));
            queue.push(level, pos);
        }
    }

    /// Lets sky light fall straight down each column of the box.
    fn sky_columns(&mut self, materials: &Materials, bounds: Bounds) {
        let [lx, ly, lz] = bounds.lo;
        let [hx, hy, hz] = bounds.hi;
        for z in lz..=hz {
            for x in lx..=hx {
                let above = [x, hy.wrapping_add(1), z];
                let mut level = if above[1] >= self.size[1] {
                    15
                } else {
                    self.level(above, Channel::Sky)
                };
                for y in (ly..=hy).rev() {
                    let pos = [x, y, z];
                    level = step(level, materials.opacity.get(pos), Channel::Sky, true);
                    if level == 0 {
                        break;
                    }
                    let packed = self.grid.get(pos);
                    self.grid.set(pos, Channel::Sky.write(packed, level));
                }
            }
        }
    }

    /// Queues sky-lit cells that can still brighten a neighbour.
    fn seed_sky(&self, materials: &Materials, bounds: Bounds, queue: &mut Buckets) {
        for pos in bounds.positions() {
            let level = self.level(pos, Channel::Sky);
            if level < 2 {
                continue;
            }
            let spreads = NEIGHBOURS.iter().any(|&d| {
                let n = add(pos, d);
                bounds.contains(n)
                    && step(level, materials.opacity.get(n), Channel::Sky, d[1] < 0)
                        > self.level(n, Channel::Sky)
            });
            if spreads {
                queue.push(level, pos);
            }
        }
    }

    /// Pulls in light from the fixed cells just outside the box (inside the region).
    fn seed_border(
        &mut self,
        materials: &Materials,
        bounds: Bounds,
        channel: Channel,
        queue: &mut Buckets,
    ) {
        let full = bounds.lo == [0; 3] && bounds.hi == self.size.map(|s| s.wrapping_sub(1));
        if full {
            return;
        }
        for axis in 0..3 {
            for (side, delta) in [(bounds.lo, -1), (bounds.hi, 1)] {
                let mut step_out = [0; 3];
                let mut face = bounds;
                for (((lo, hi), (s, d)), i) in face
                    .lo
                    .iter_mut()
                    .zip(&mut face.hi)
                    .zip(side.iter().zip(&mut step_out))
                    .zip(0..)
                {
                    if i == axis {
                        *lo = *s;
                        *hi = *s;
                        *d = delta;
                    }
                }
                for pos in face.positions() {
                    let outside = add(pos, step_out);
                    let inside_region = outside
                        .iter()
                        .zip(&self.size)
                        .all(|(&p, &s)| p >= 0 && p < s);
                    if !inside_region {
                        continue;
                    }
                    let source = self.level(outside, channel);
                    let downwards = axis == 1 && delta > 0;
                    let level = step(source, materials.opacity.get(pos), channel, downwards);
                    self.raise(pos, channel, level, queue);
                }
            }
        }
    }

    /// Flood-fills queued light inside the box, brightest first.
    fn flood(
        &mut self,
        materials: &Materials,
        bounds: Bounds,
        channel: Channel,
        queue: &mut Buckets,
    ) {
        while let Some((level, pos)) = queue.pop() {
            if self.level(pos, channel) != level {
                continue;
            }
            for d in NEIGHBOURS {
                let n = add(pos, d);
                if !bounds.contains(n) {
                    continue;
                }
                let next = step(level, materials.opacity.get(n), channel, d[1] < 0);
                self.raise(n, channel, next, queue);
            }
        }
    }
}

fn min3(a: Pos, b: Pos) -> Pos {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [ax.min(bx), ay.min(by), az.min(bz)]
}

fn max3(a: Pos, b: Pos) -> Pos {
    let [ax, ay, az] = a;
    let [bx, by, bz] = b;
    [ax.max(bx), ay.max(by), az.max(bz)]
}

/// Section coordinates of every section touching the inclusive block box `lo..=hi`.
fn section_range(lo: Pos, hi: Pos) -> Vec<Pos> {
    let [lx, ly, lz] = lo.map(|c| c.wrapping_shr(4));
    let [hx, hy, hz] = hi.map(|c| c.wrapping_shr(4));
    (ly..=hy)
        .flat_map(|y| (lz..=hz).flat_map(move |z| (lx..=hx).map(move |x| [x, y, z])))
        .collect()
}

/// A bucket queue keyed by light level (highest popped first).
#[derive(Default)]
struct Buckets {
    buckets: [Vec<Pos>; 16],
    top: usize,
}

impl Buckets {
    fn push(&mut self, level: u8, pos: Pos) {
        let level = usize::from(level.min(15));
        if let Some(bucket) = self.buckets.get_mut(level) {
            bucket.push(pos);
            self.top = self.top.max(level);
        }
    }

    fn pop(&mut self) -> Option<(u8, Pos)> {
        loop {
            let bucket = self.buckets.get_mut(self.top)?;
            if let Some(pos) = bucket.pop() {
                return Some((u8::try_from(self.top).unwrap_or(0), pos));
            }
            if self.top == 0 {
                return None;
            }
            self.top = self.top.wrapping_sub(1);
        }
    }
}
