//! The top-level document: metadata plus ordered, uniquely named regions.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::nbt::Compound;
use crate::nbt_util::{set_block_entity_pos, shift_entity};
use crate::sponge::SpongeVersion;
use crate::{Region, SchematicError};

/// Data version written when a format requires one and the schematic has none (1.21).
pub const DEFAULT_DATA_VERSION: i32 = 3953;

/// The file format a schematic was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Litematica `.litematic`.
    Litematic,
    /// Sponge `.schem`.
    Sponge(SpongeVersion),
    /// Vanilla structure `.nbt`.
    Structure,
}

/// Descriptive schematic metadata (Litematica's `Metadata` compound and Sponge's equivalent).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Metadata {
    /// Display name.
    pub name: String,
    /// Author.
    pub author: String,
    /// Free-form description.
    pub description: String,
    /// Creation time, milliseconds since the Unix epoch.
    pub time_created: i64,
    /// Last modification time, milliseconds since the Unix epoch.
    pub time_modified: i64,
    /// Size of the box enclosing all regions.
    pub enclosing_size: [i32; 3],
    /// Number of non-air blocks.
    pub total_blocks: i64,
    /// Sum of region volumes.
    pub total_volume: i64,
    /// Litematica preview image (ARGB ints), if present.
    pub preview_image: Option<Vec<i32>>,
    /// Unrecognised metadata tags, preserved in order.
    pub extra: Compound,
}

/// The document model: metadata and an ordered list of uniquely named regions.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Schematic {
    /// Descriptive metadata.
    pub metadata: Metadata,
    pub(crate) regions: Vec<Region>,
    /// Format version of the source (`Version` in Litematica and Sponge).
    pub version: Option<i32>,
    /// Litematica `SubVersion`.
    pub sub_version: Option<i32>,
    /// Minecraft data version (`MinecraftDataVersion` / `DataVersion`).
    pub data_version: Option<i32>,
    /// Format the schematic was read from, if any.
    pub format: Option<Format>,
    /// Unrecognised root tags; re-emitted only when writing the same format.
    pub extra: Compound,
}

/// How multiple regions are merged for single-region formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlattenMode {
    /// Fail with [`SchematicError::RegionOverlap`] if two regions place different non-air blocks
    /// (or different block entities) at the same position. Air never conflicts.
    #[default]
    Strict,
    /// Later regions overwrite earlier ones where both have non-air blocks.
    Overwrite,
}

/// Options for exporting to single-region formats (Sponge, structure).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportOptions {
    /// How to merge multiple regions.
    pub flatten: FlattenMode,
    /// Structure files only: list air blocks explicitly (vanilla behaviour). When `false`, air
    /// positions are omitted and act as structure void.
    pub include_air: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            flatten: FlattenMode::Strict,
            include_air: true,
        }
    }
}

/// Current time in milliseconds since the Unix epoch (0 if the clock is before 1970).
#[must_use]
pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or_default()
}

impl Schematic {
    /// An empty schematic with the given display name.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        let now = now_millis();
        Self {
            metadata: Metadata {
                name: name.into(),
                time_created: now,
                time_modified: now,
                ..Metadata::default()
            },
            ..Self::default()
        }
    }

    /// Regions in order.
    #[must_use]
    pub fn regions(&self) -> &[Region] {
        &self.regions
    }

    /// Mutable regions (names cannot be changed through this; use [`Schematic::rename_region`]).
    pub fn regions_mut(&mut self) -> &mut [Region] {
        &mut self.regions
    }

    /// The region named `name`.
    #[must_use]
    pub fn region(&self, name: &str) -> Option<&Region> {
        self.regions.iter().find(|r| r.name() == name)
    }

    /// The region named `name`, mutably.
    pub fn region_mut(&mut self, name: &str) -> Option<&mut Region> {
        self.regions.iter_mut().find(|r| r.name() == name)
    }

    /// Appends a region.
    ///
    /// # Errors
    /// [`SchematicError::DuplicateRegion`] if the name is taken.
    pub fn add_region(&mut self, region: Region) -> Result<(), SchematicError> {
        if self.region(region.name()).is_some() {
            return Err(SchematicError::DuplicateRegion(region.name().to_owned()));
        }
        self.regions.push(region);
        Ok(())
    }

    /// Removes and returns the region named `name`.
    pub fn remove_region(&mut self, name: &str) -> Option<Region> {
        let index = self.regions.iter().position(|r| r.name() == name)?;
        Some(self.regions.remove(index))
    }

    /// Renames a region.
    ///
    /// # Errors
    /// [`SchematicError::NoSuchRegion`] or [`SchematicError::DuplicateRegion`].
    pub fn rename_region(&mut self, from: &str, to: &str) -> Result<(), SchematicError> {
        if from != to && self.region(to).is_some() {
            return Err(SchematicError::DuplicateRegion(to.to_owned()));
        }
        let region = self
            .region_mut(from)
            .ok_or_else(|| SchematicError::NoSuchRegion(from.to_owned()))?;
        region.set_name(to.to_owned());
        Ok(())
    }

    /// Inclusive-exclusive bounds `(min, max)` of all non-empty regions, in schematic space.
    #[must_use]
    pub fn bounds(&self) -> Option<([i32; 3], [i32; 3])> {
        let mut out: Option<([i32; 3], [i32; 3])> = None;
        for region in &self.regions {
            let min = region.position();
            let mut max = min;
            for (m, s) in max.iter_mut().zip(region.size()) {
                *m = m.saturating_add(s);
            }
            out = Some(match out {
                None => (min, max),
                Some((a, b)) => (
                    [0, 1, 2].map(|i| min.get(i).min(a.get(i)).copied().unwrap_or_default()),
                    [0, 1, 2].map(|i| max.get(i).max(b.get(i)).copied().unwrap_or_default()),
                ),
            });
        }
        out
    }

    /// Metadata with derived fields (enclosing size, block and volume totals) recomputed and
    /// `time_modified` set to `now_ms`.
    #[must_use]
    pub fn computed_metadata(&self, now_ms: i64) -> Metadata {
        let mut m = self.metadata.clone();
        m.time_modified = now_ms;
        m.enclosing_size = self.bounds().map_or([0; 3], |(min, max)| {
            [0, 1, 2].map(|i| match (min.get(i), max.get(i)) {
                (Some(&lo), Some(&hi)) => hi.saturating_sub(lo),
                _ => 0,
            })
        });
        let sum =
            |f: fn(&Region) -> u64| self.regions.iter().map(f).fold(0_u64, u64::saturating_add);
        m.total_blocks = i64::try_from(sum(Region::non_air_count)).unwrap_or(i64::MAX);
        m.total_volume = i64::try_from(sum(Region::volume)).unwrap_or(i64::MAX);
        m
    }

    /// Applies [`Schematic::computed_metadata`] in place.
    pub fn recompute_metadata(&mut self, now_ms: i64) {
        self.metadata = self.computed_metadata(now_ms);
    }
}

/// Merges all regions into one region covering their union, positioned at the union's minimum.
///
/// A single region is returned unchanged (cloned). Block entities and entities are moved into
/// the merged region's local space; pending ticks and extra region tags are dropped when more
/// than one region is merged, since no single-region format stores them.
///
/// # Errors
/// [`SchematicError::NoRegions`], [`SchematicError::RegionOverlap`] in strict mode, or
/// [`SchematicError::TooLarge`].
pub fn flatten_regions(schematic: &Schematic, mode: FlattenMode) -> Result<Region, SchematicError> {
    if let [only] = schematic.regions() {
        return Ok(only.clone());
    }
    merge(schematic, mode)
}

fn merge(schematic: &Schematic, mode: FlattenMode) -> Result<Region, SchematicError> {
    let (min, max) = schematic.bounds().ok_or(SchematicError::NoRegions)?;
    let size = [0, 1, 2].map(|i| match (min.get(i), max.get(i)) {
        (Some(&lo), Some(&hi)) => hi.saturating_sub(lo),
        _ => 0,
    });
    let mut out = Region::new("Main", min, size)?;
    for region in schematic.regions() {
        let rp = region.position();
        let delta: [i32; 3] = [0, 1, 2].map(|i| match (rp.get(i), min.get(i)) {
            (Some(&a), Some(&b)) => a.saturating_sub(b),
            _ => 0,
        });
        let shift = |p: [i32; 3]| -> [i32; 3] {
            let [x, y, z] = p;
            let [dx, dy, dz] = delta;
            [
                x.saturating_add(dx),
                y.saturating_add(dy),
                z.saturating_add(dz),
            ]
        };
        let mut id_map = Vec::with_capacity(region.palette().len());
        for state in region.palette().states() {
            id_map.push(out.intern(state)?);
        }
        for (pos, id) in region.non_air_blocks() {
            let target = shift(pos);
            let new_id = usize::try_from(id)
                .ok()
                .and_then(|i| id_map.get(i).copied())
                .ok_or(SchematicError::UnknownBlockId(id))?;
            let existing = out.block_id(target).unwrap_or_default();
            if existing != 0 && existing != new_id && mode == FlattenMode::Strict {
                return Err(SchematicError::RegionOverlap(target));
            }
            out.set_block_id(target, new_id)?;
        }
        for (&pos, be) in region.block_entities() {
            let target = shift(pos);
            let mut be = be.clone();
            set_block_entity_pos(&mut be, target);
            if let Some(existing) = out.block_entity(target)
                && *existing != be
                && mode == FlattenMode::Strict
            {
                return Err(SchematicError::RegionOverlap(target));
            }
            out.insert_block_entity_raw(target, be);
        }
        for entity in &region.entities {
            let mut entity = entity.clone();
            shift_entity(&mut entity, delta);
            out.entities.push(entity);
        }
    }
    Ok(out)
}
