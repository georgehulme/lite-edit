//! On-disk layout of the generated per-version block tables (postcard-encoded).
//!
//! This file is shared verbatim with `crates/xtask` (via `#[path]`), which writes the tables. Bump
//! [`FORMAT_VERSION`] whenever the layout changes and regenerate the data.

use serde::{Deserialize, Serialize};

/// Layout version stored at the start of every table.
pub const FORMAT_VERSION: u32 = 1;

/// Block is see-through (minecraft-data `transparent`).
pub const FLAG_TRANSPARENT: u8 = 1;
/// Block has a full or partial collision box (minecraft-data `boundingBox == "block"`).
pub const FLAG_SOLID_BOX: u8 = 1 << 1;
/// Block always contains water (water, bubble columns, kelp, seagrass).
pub const FLAG_WATER: u8 = 1 << 2;
/// Block always contains lava.
pub const FLAG_LAVA: u8 = 1 << 3;

/// One generated table for a single Minecraft version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableFile {
    /// Must equal [`FORMAT_VERSION`].
    pub format_version: u32,
    /// Minecraft release name, e.g. `1.20.4`.
    pub minecraft_version: String,
    /// Minecraft `DataVersion` of that release.
    pub data_version: i32,
    /// Deduplicated property definitions referenced by [`BlockRecord::properties`].
    pub properties: Vec<PropertyRecord>,
    /// Item names referenced by [`BlockRecord::item`].
    pub items: Vec<String>,
    /// Blocks in minecraft-data (numeric id) order.
    pub blocks: Vec<BlockRecord>,
}

/// A block state property and its value domain, in state-id order.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PropertyRecord {
    /// Property name, e.g. `facing`.
    pub name: String,
    /// Allowed values; state ids enumerate them in this order.
    pub values: Vec<String>,
}

/// One block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockRecord {
    /// Block name without namespace, e.g. `oak_stairs`.
    pub name: String,
    /// Indices into [`TableFile::properties`]; the last property varies fastest in state ids.
    pub properties: Vec<u16>,
    /// Default value index for each entry of `properties`.
    pub defaults: Vec<u8>,
    /// Global block state id of the first state of this block.
    pub min_state_id: u32,
    /// Light emitted by the block per minecraft-data (0-15; not state dependent).
    pub emit_light: u8,
    /// Light absorbed when passing through (0-15).
    pub filter_light: u8,
    /// `FLAG_*` bits.
    pub flags: u8,
    /// Index into [`TableFile::items`] of the item that places this block.
    pub item: Option<u16>,
}
