//! Selections, edit operations, undo/redo history, and the clipboard.
//!
//! Everything is headless and works on [`schematic::Schematic`] in region-local coordinates.
//!
//! - [`Selection`]: disjoint boxes plus a per-section voxel bitmask, with exact set algebra;
//!   [`magic_select`] flood-fills or globally matches blocks.
//! - Planning functions ([`fill`], [`replace`], [`brush`], [`move_selection`],
//!   [`rotate_selection`], [`create_region`], …) read the document and return a [`Planned`]
//!   [`Edit`]: sparse per-section `pos → (old, new)` deltas plus block-entity and entity
//!   changes. Writes outside the region are clipped and counted.
//! - [`History`] applies edits, groups them into undo steps, bounds memory and tracks the saved
//!   state. Applying, undoing or redoing reports the [`Touched`] sections (including border
//!   neighbours) so the mesher rebuilds only those.
//! - [`Clipboard`] copies a selection into a detached mini region and pastes it with
//!   mirror/rotation.

mod clipboard;
mod delta;
mod error;
mod history;
mod ops;
mod region_ops;
mod selection;
mod transform;

pub use blockdata::{Mirror, Rotation};
pub use clipboard::{Clipboard, PasteOptions};
pub use delta::{Edit, Touched};
pub use error::EditError;
pub use history::History;
pub use ops::{
    BlockPlacement, Brush, BrushShape, Matcher, Planned, array_selection, brush, copy_selection,
    erase, fill, mirror_selection, move_selection, place, replace, rotate_selection,
};
pub use region_ops::{create_region, delete_region, move_region, rename_region, resize_region};
pub use selection::{
    BlockBox, MagicOptions, MagicScope, MatchMode, SectionMask, Selection, magic_select,
};
