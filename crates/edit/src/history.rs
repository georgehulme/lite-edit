//! Undo/redo history with grouping, a memory budget and a saved-state marker.

use schematic::Schematic;

use crate::{Edit, EditError, Touched};

#[derive(Debug, Clone)]
struct Group {
    id: u64,
    edits: Vec<Edit>,
    bytes: usize,
}

impl Group {
    fn revert(&self, schem: &mut Schematic) -> Result<Touched, EditError> {
        let mut touched = Touched::default();
        for (done, edit) in self.edits.iter().rev().enumerate() {
            match edit.revert(schem) {
                Ok(t) => touched.merge(t),
                Err(e) => {
                    for redo in self.edits.iter().rev().take(done).rev() {
                        let _ = redo.apply(schem);
                    }
                    return Err(e);
                }
            }
        }
        Ok(touched)
    }

    fn apply(&self, schem: &mut Schematic) -> Result<Touched, EditError> {
        let mut touched = Touched::default();
        for (done, edit) in self.edits.iter().enumerate() {
            match edit.apply(schem) {
                Ok(t) => touched.merge(t),
                Err(e) => {
                    for undo in self.edits.iter().take(done).rev() {
                        let _ = undo.revert(schem);
                    }
                    return Err(e);
                }
            }
        }
        Ok(touched)
    }
}

/// Undo/redo stacks of edit groups.
///
/// Each [`History::apply`] outside a group becomes one undo step; edits applied between
/// [`History::begin_group`] and [`History::end_group`] (e.g. a brush stroke) form a single step.
/// When the estimated size of the stored undo data exceeds the byte budget, the oldest steps
/// are dropped (the most recent step is always kept).
#[derive(Debug, Clone)]
pub struct History {
    undo: Vec<Group>,
    redo: Vec<Group>,
    open: Option<Group>,
    depth: u32,
    budget: usize,
    bytes: usize,
    next_id: u64,
    /// Id of the state at the bottom of the undo stack.
    base_id: u64,
    saved_id: u64,
}

impl Default for History {
    /// A history with a 256 MiB budget.
    fn default() -> Self {
        Self::new(256 << 20)
    }
}

impl History {
    /// An empty history whose undo data is kept under roughly `budget_bytes`. The initial
    /// state counts as saved.
    #[must_use]
    pub const fn new(budget_bytes: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            open: None,
            depth: 0,
            budget: budget_bytes,
            bytes: 0,
            next_id: 1,
            base_id: 0,
            saved_id: 0,
        }
    }

    const fn new_group(&mut self) -> Group {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        Group {
            id,
            edits: Vec::new(),
            bytes: 0,
        }
    }

    fn current_id(&self) -> u64 {
        self.undo.last().map_or(self.base_id, |g| g.id)
    }

    /// Applies `edit` and records it. Empty edits are not recorded. Clears the redo stack.
    ///
    /// # Errors
    /// Any error from [`Edit::apply`]; the document and history are then unchanged.
    pub fn apply(&mut self, schem: &mut Schematic, edit: Edit) -> Result<Touched, EditError> {
        if edit.is_empty() {
            return Ok(Touched::default());
        }
        let touched = edit.apply(schem)?;
        self.clear_redo();
        let bytes = edit.estimated_bytes();
        let mut group = self.open.take().unwrap_or_else(|| self.new_group());
        group.edits.push(edit);
        group.bytes = group.bytes.saturating_add(bytes);
        self.bytes = self.bytes.saturating_add(bytes);
        if self.depth > 0 {
            self.open = Some(group);
        } else {
            self.undo.push(group);
            self.enforce_budget();
        }
        Ok(touched)
    }

    /// Starts a group; groups nest, and only the outermost [`History::end_group`] closes it.
    pub const fn begin_group(&mut self) {
        self.depth = self.depth.saturating_add(1);
    }

    /// Ends a group started with [`History::begin_group`].
    pub fn end_group(&mut self) {
        self.depth = self.depth.saturating_sub(1);
        if self.depth == 0 {
            self.close_open();
        }
    }

    fn close_open(&mut self) {
        self.depth = 0;
        if let Some(g) = self.open.take()
            && !g.edits.is_empty()
        {
            self.undo.push(g);
            self.enforce_budget();
        }
    }

    fn clear_redo(&mut self) {
        for g in self.redo.drain(..) {
            self.bytes = self.bytes.saturating_sub(g.bytes);
        }
    }

    fn enforce_budget(&mut self) {
        while self.bytes > self.budget && self.undo.len() > 1 {
            let dropped = self.undo.remove(0);
            self.bytes = self.bytes.saturating_sub(dropped.bytes);
            self.base_id = dropped.id;
        }
    }

    /// Undoes the most recent step (closing an open group first).
    ///
    /// Returns `Ok(None)` if there is nothing to undo.
    ///
    /// # Errors
    /// Any error from [`Edit::revert`]; the step is then re-applied and kept.
    pub fn undo(&mut self, schem: &mut Schematic) -> Result<Option<Touched>, EditError> {
        self.close_open();
        let Some(group) = self.undo.pop() else {
            return Ok(None);
        };
        match group.revert(schem) {
            Ok(t) => {
                self.redo.push(group);
                Ok(Some(t))
            }
            Err(e) => {
                self.undo.push(group);
                Err(e)
            }
        }
    }

    /// Redoes the most recently undone step. Returns `Ok(None)` if there is nothing to redo.
    ///
    /// # Errors
    /// Any error from [`Edit::apply`]; the step is then kept on the redo stack.
    pub fn redo(&mut self, schem: &mut Schematic) -> Result<Option<Touched>, EditError> {
        self.close_open();
        let Some(group) = self.redo.pop() else {
            return Ok(None);
        };
        match group.apply(schem) {
            Ok(t) => {
                self.undo.push(group);
                Ok(Some(t))
            }
            Err(e) => {
                self.redo.push(group);
                Err(e)
            }
        }
    }

    /// Whether [`History::undo`] would do something.
    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty() || self.open.as_ref().is_some_and(|g| !g.edits.is_empty())
    }

    /// Whether [`History::redo`] would do something.
    #[must_use]
    pub const fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Number of undo steps (an open group counts once it holds an edit).
    #[must_use]
    pub fn undo_len(&self) -> usize {
        let open = usize::from(self.open.as_ref().is_some_and(|g| !g.edits.is_empty()));
        self.undo.len().saturating_add(open)
    }

    /// Number of redo steps.
    #[must_use]
    pub const fn redo_len(&self) -> usize {
        self.redo.len()
    }

    /// Estimated bytes of stored undo/redo data.
    #[must_use]
    pub const fn bytes(&self) -> usize {
        self.bytes
    }

    /// Whether the document differs from the last saved state.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.open.as_ref().is_some_and(|g| !g.edits.is_empty())
            || self.current_id() != self.saved_id
    }

    /// Marks the current state as saved (closing any open group).
    pub fn mark_saved(&mut self) {
        self.close_open();
        self.saved_id = self.current_id();
    }

    /// Drops all undo and redo data; the current state stays saved or unsaved as before.
    pub fn clear(&mut self) {
        let dirty = self.is_dirty();
        self.undo.clear();
        self.redo.clear();
        self.open = None;
        self.depth = 0;
        self.bytes = 0;
        self.base_id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        if !dirty {
            self.saved_id = self.base_id;
        }
    }
}
