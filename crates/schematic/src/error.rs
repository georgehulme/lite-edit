use crate::nbt::NbtError;

/// Errors from the document model and the schematic codecs.
#[derive(Debug, thiserror::Error)]
pub enum SchematicError {
    /// The underlying NBT could not be read or written.
    #[error(transparent)]
    Nbt(#[from] NbtError),
    /// A required tag is absent.
    #[error("missing required tag `{0}`")]
    Missing(String),
    /// A tag has the wrong type or an invalid value.
    #[error("invalid value at `{path}`: {reason}")]
    Invalid {
        /// Tag path, e.g. `Regions.main.Size`.
        path: String,
        /// What is wrong with it.
        reason: String,
    },
    /// The file declares a format version this crate does not understand.
    #[error("unsupported {format} version {version}")]
    UnsupportedVersion {
        /// Format name.
        format: &'static str,
        /// Declared version.
        version: i32,
    },
    /// The NBT does not look like any supported schematic format.
    #[error("unrecognised schematic format")]
    UnknownFormat,
    /// A region with this name already exists.
    #[error("duplicate region name `{0}`")]
    DuplicateRegion(String),
    /// No region with this name exists.
    #[error("no region named `{0}`")]
    NoSuchRegion(String),
    /// The schematic has no regions to export.
    #[error("schematic has no regions")]
    NoRegions,
    /// A position lies outside the region.
    #[error("position {0:?} is outside the region")]
    OutOfBounds([i32; 3]),
    /// A block id is not present in the region's palette.
    #[error("block id {0} is not in the palette")]
    UnknownBlockId(u32),
    /// Dimensions overflow the format's or the platform's limits.
    #[error("dimensions {0:?} are too large")]
    TooLarge([i64; 3]),
    /// Flattening found two regions placing different blocks at one position.
    #[error("regions overlap with conflicting content at {0:?}")]
    RegionOverlap([i32; 3]),
}
