//! Copy/paste of selections through a detached mini region.

use blockdata::{Mirror, Rotation};
use schematic::{Region, Schematic};

use crate::delta::DeltaBuilder;
use crate::ops::{Planned, place_from_source, region_ref};
use crate::selection::Selection;
use crate::transform::{Iso, entity_cell, neg3, transform_entity};
use crate::{Edit, EditError};

/// Copied blocks, block entities and entities, independent of any document.
///
/// Positions are stored relative to the copied selection's bounding-box minimum; `anchor` is
/// the point (in the same space) that lands on the paste position.
#[derive(Debug, Clone, PartialEq)]
pub struct Clipboard {
    contents: Region,
    cells: Selection,
    anchor: [i32; 3],
}

/// How to paste a [`Clipboard`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PasteOptions {
    /// Mirror applied first ([`Mirror::FrontBack`] flips X, [`Mirror::LeftRight`] flips Z).
    pub mirror: Option<Mirror>,
    /// Rotation about the anchor, applied after the mirror.
    pub rotation: Option<Rotation>,
    /// Leave destination blocks alone where the clipboard has air.
    pub skip_air: bool,
}

impl Clipboard {
    /// Copies the selected part of its region. `anchor` is region-local (commonly the
    /// selection's minimum corner or the block under the cursor).
    ///
    /// # Errors
    /// [`EditError::NoSuchRegion`], [`EditError::EmptySelection`] if nothing selected lies in
    /// the region, [`EditError::Overflow`], [`EditError::Schematic`].
    pub fn copy(schem: &Schematic, sel: &Selection, anchor: [i32; 3]) -> Result<Self, EditError> {
        let region = region_ref(schem, sel.region)?;
        let inside = sel.clipped_to(region.size());
        let bounds = inside.bounds().ok_or(EditError::EmptySelection)?;
        let to_local = Iso::translation(neg3(bounds.min).ok_or(EditError::Overflow)?);
        let size = {
            let [a0, a1, a2] = bounds.min;
            let [b0, b1, b2] = bounds.max;
            let ext = |lo: i32, hi: i32| {
                hi.checked_sub(lo)
                    .and_then(|d| d.checked_add(1))
                    .ok_or(EditError::Overflow)
            };
            [ext(a0, b0)?, ext(a1, b1)?, ext(a2, b2)?]
        };
        let mut contents = Region::new("clipboard", [0; 3], size)?;
        for pos in inside.positions() {
            let (Some(state), Some(local)) = (region.block(pos), to_local.apply(pos)) else {
                continue;
            };
            if !state.is_air() {
                contents.set_block(local, state)?;
            }
            if let Some(be) = region.block_entity(pos) {
                contents.set_block_entity(local, be.clone())?;
            }
        }
        for e in &region.entities {
            if entity_cell(e).is_some_and(|c| inside.contains(c)) {
                let mut e = e.clone();
                if transform_entity(&mut e, &to_local).is_some() {
                    contents.entities.push(e);
                }
            }
        }
        let cells = inside.mapped(&to_local).ok_or(EditError::Overflow)?;
        let anchor = to_local.apply(anchor).ok_or(EditError::Overflow)?;
        Ok(Self {
            contents,
            cells,
            anchor,
        })
    }

    /// Size of the copied bounding box.
    #[must_use]
    pub const fn size(&self) -> [i32; 3] {
        self.contents.size()
    }

    /// The anchor, relative to the copied bounding-box minimum.
    #[must_use]
    pub const fn anchor(&self) -> [i32; 3] {
        self.anchor
    }

    /// Moves the anchor (relative to the copied bounding-box minimum).
    pub const fn set_anchor(&mut self, anchor: [i32; 3]) {
        self.anchor = anchor;
    }

    /// The copied blocks, block entities and entities (positions relative to the box minimum).
    #[must_use]
    pub const fn contents(&self) -> &Region {
        &self.contents
    }

    /// Copied positions, relative to the box minimum (its `region` field is meaningless).
    #[must_use]
    pub const fn cells(&self) -> &Selection {
        &self.cells
    }

    /// Plans pasting into region `region` so the anchor lands on region-local `at`. Entities are
    /// duplicated without UUIDs. The resulting selection covers the pasted positions.
    ///
    /// # Errors
    /// [`EditError::NoSuchRegion`], [`EditError::Overflow`].
    pub fn paste(
        &self,
        schem: &Schematic,
        region: usize,
        at: [i32; 3],
        options: PasteOptions,
    ) -> Result<Planned, EditError> {
        let target = region_ref(schem, region)?;
        let iso = Iso::new(self.anchor, at, options.mirror, options.rotation);
        let mut b = DeltaBuilder::new(target);
        let (clipped, clipped_entities) =
            place_from_source(&mut b, &self.contents, &self.cells, &iso, options.skip_air)?;
        let clipped = clipped.saturating_add(b.clipped);
        let mut selection = self.cells.mapped(&iso).ok_or(EditError::Overflow)?;
        selection.region = region;
        let selection = selection.clipped_to(target.size());
        let mut edit = Edit::default();
        edit.push_blocks(region, b.finish());
        Ok(Planned {
            edit,
            clipped,
            clipped_entities,
            selection: Some(selection),
        })
    }
}
