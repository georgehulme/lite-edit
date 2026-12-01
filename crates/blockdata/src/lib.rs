//! Per-version block tables: properties, light, fluids, items, and transform rules.
//!
//! Tables are generated from `PrismarineJS` minecraft-data (MIT, see
//! `data/LICENSE-minecraft-data.md`) by `cargo run -p xtask -- gen-blockdata`, embedded with
//! `include_bytes!` and decoded on first use. Pick a table with [`BlockTable::for_data_version`];
//! rotate and mirror states with [`rotate`] and [`mirror`], which need no table.

mod format;
mod table;
mod transform;

pub use table::{
    BlockDataError, BlockInfo, BlockTable, FIRST_FLATTENED_DATA_VERSION, Fluid, PropertyInfo,
    available_versions, data_version_for_minecraft_version, minecraft_version_for_data_version,
};
pub use transform::{Mirror, Rotation, Transformed, mirror, rotate};
