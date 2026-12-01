use schematic::SchematicError;

/// Errors from planning or applying edits.
#[derive(Debug, thiserror::Error)]
pub enum EditError {
    /// The document model rejected a change.
    #[error(transparent)]
    Schematic(#[from] SchematicError),
    /// No region exists at this index.
    #[error("no region at index {0}")]
    NoSuchRegion(usize),
    /// A region with this name already exists.
    #[error("a region named `{0}` already exists")]
    DuplicateRegionName(String),
    /// Region names must not be empty.
    #[error("region name must not be empty")]
    EmptyRegionName,
    /// Region sizes must be at least one block on every axis.
    #[error("invalid region size {0:?}")]
    InvalidSize([i32; 3]),
    /// The selection contains no blocks inside the region.
    #[error("the selection is empty")]
    EmptySelection,
    /// A coordinate computation overflowed `i32`.
    #[error("coordinate overflow")]
    Overflow,
    /// The edit does not fit the document it is applied to (e.g. applied to a different document
    /// than it was planned against).
    #[error("edit does not match the document: {0}")]
    Mismatch(&'static str),
}
