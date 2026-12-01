//! NBT I/O, schematic file codecs, and the in-memory document model.
//!
//! - [`nbt`]: lossless binary NBT (gzip or raw) and SNBT.
//! - [`Schematic`], [`Region`], [`BlockState`], [`Palette`]: the format-neutral document model.
//!   Regions store blocks as palette ids in lazily allocated 16x16x16 sections, each carrying a
//!   generation counter so a mesher can rebuild only changed sections.
//! - [`litematic`], [`sponge`], [`structure`]: codecs for `.litematic`, Sponge `.schem` (v1-3)
//!   and vanilla structure `.nbt` files. [`read_any`] detects the format.
//!
//! ## Coordinate conventions
//! Block positions inside a region are region-local (`0..size` on each axis, measured from the
//! region's minimum corner). Block entity compounds carry `x`/`y`/`z` and entity compounds carry
//! `Pos` in the same region-local space, whatever the source format used.

pub mod bits;
mod block;
mod error;
pub mod litematic;
pub mod nbt;
mod nbt_util;
mod region;
mod schematic;
pub mod sponge;
pub mod structure;

pub use block::{AIR, BlockState, Palette};
pub use error::SchematicError;
pub use region::{Region, SECTION_SIZE, SECTION_VOLUME, SectionRef};
pub use schematic::{
    DEFAULT_DATA_VERSION, ExportOptions, FlattenMode, Format, Metadata, Schematic, flatten_regions,
    now_millis,
};

/// Reads a schematic from bytes, detecting the format from the NBT structure.
///
/// # Errors
/// [`SchematicError::UnknownFormat`] if the NBT matches no supported format, or any error from the
/// matching codec.
pub fn read_any(bytes: &[u8]) -> Result<Schematic, SchematicError> {
    let (_, root, _) = nbt::read(bytes)?;
    match detect_format(&root) {
        Some(Format::Litematic) => litematic::from_nbt(&root),
        Some(Format::Sponge(_)) => sponge::from_nbt(&root),
        Some(Format::Structure) => structure::from_nbt(&root),
        None => Err(SchematicError::UnknownFormat),
    }
}

/// Guesses the schematic format of a decoded NBT root compound.
#[must_use]
pub fn detect_format(root: &nbt::Compound) -> Option<Format> {
    if root.contains_key("Regions") && root.contains_key("Version") {
        return Some(Format::Litematic);
    }
    if let Some(version) = sponge::detect_version(root) {
        return Some(Format::Sponge(version));
    }
    if root.contains_key("size")
        && root.contains_key("blocks")
        && (root.contains_key("palette") || root.contains_key("palettes"))
    {
        return Some(Format::Structure);
    }
    None
}
