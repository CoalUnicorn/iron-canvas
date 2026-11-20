//! Pixel scroll state and checked view changes for one host view.
//!
//! The controller owns the accepted scroll position. It reads rounded axis
//! runs, normalizes the position, and mirrors changed engine indices through
//! a short mutable model borrow.

use crate::{
    GridCommand, GridError, LAST_COLUMN, LAST_ROW, NavigationController, Outcome, Pane,
    RevealOutcome, RevealTarget, SelectionMode, SelectionReveal, SingleSelection, SkipReason,
    ViewIdentity,
    selection::{SelectionModelExt, in_bounds},
};
use iron_canvas_core::{
    AxisExtents, AxisScroll, CellCoord, RunAxis, ScrollAxisWindow, ScrollExtents, ScrollPosition,
    navigation::NavigationIntent,
};
use iron_canvas_ironcalc::{SheetId, SheetIndex, WorksheetAxes};
use ironcalc_base::UserModel;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy)]
pub(crate) struct ViewState {
    position: ScrollPosition,
    fractional_x: f64,
    fractional_y: f64,
    generation: u64,
}

impl ViewState {
    fn new(position: ScrollPosition) -> Self {
        Self {
            position,
            fractional_x: 0.0,
            fractional_y: 0.0,
            generation: 0,
        }
    }
}

pub(crate) type ViewMap = HashMap<ViewIdentity, ViewState>;

/// Build dimensions from the current sheet. Resolve its stable ID before use.
fn current_axes(model: &UserModel<'_>, identity: ViewIdentity) -> Result<WorksheetAxes, GridError> {
    let sheet = sheet_index(model, identity.sheet_id)?;
    WorksheetAxes::from_model(model, sheet).map_err(|error| GridError::Engine(error.to_string()))
}

fn row_window(axes: &WorksheetAxes, frozen: i32) -> ScrollAxisWindow {
    ScrollAxisWindow::after_frozen(frozen, axes.rows.last_index())
}

fn column_window(axes: &WorksheetAxes, frozen: i32) -> ScrollAxisWindow {
    ScrollAxisWindow::after_frozen(frozen, axes.cols.last_index())
}

fn distance(axis: &RunAxis, window: ScrollAxisWindow, first: i32, offset: i32) -> i64 {
    if window.is_empty() {
        return 0;
    }
    let first = first.clamp(window.first, window.last);
    (axis.extent_before(first) - axis.extent_before(window.first) + i64::from(offset)).max(0)
}

fn located(axis: &RunAxis, window: ScrollAxisWindow, distance: i64) -> AxisScroll {
    match axis.locate(distance, window) {
        Some((first, offset)) => AxisScroll { first, offset },
        None => AxisScroll {
            first: window.first,
            offset: 0,
        },
    }
}

/// Split a fractional delta into a whole-pixel part and a signed remainder.
/// An extreme finite value clamps to the reachable distance and clears its
/// remainder so reverse movement responds at once.
fn split_delta(total: f64, limit: i64) -> (i32, f64) {
    let whole = total.trunc();
    let bound = limit.clamp(0, i64::from(i32::MAX)) as f64;
    let clamped = whole.clamp(-bound, bound);
    let remainder = if clamped == whole { total - whole } else { 0.0 };
    (clamped as i32, remainder)
}

impl NavigationController {
    /// Attach the selected sheet as the primary view. Keep the previous
    /// primary view when the new attachment fails.
    pub fn attach_primary(
        &mut self,
        model: &mut UserModel<'_>,
        identity: ViewIdentity,
        pane: Pane,
    ) -> Result<Outcome, GridError> {
        if selected_sheet_id(model)? != identity.sheet_id {
            return Err(GridError::IdentityMismatch);
        }
        let previous = self.primary.replace(identity);
        let outcome = self.attach(model, identity, pane, None);
        if outcome.is_err() {
            self.primary = previous;
        }
        outcome
    }

    /// Import a view, or restore its saved position.
    pub fn attach(
        &mut self,
        model: &mut UserModel<'_>,
        identity: ViewIdentity,
        pane: Pane,
        origin: Option<CellCoord>,
    ) -> Result<Outcome, GridError> {
        let current = current_axes(model, identity)?;
        let axes = &current;
        let existing = self.views.get(&identity).copied();
        if let Some(state) = existing {
            let position = self.normalize(state.position, axes, pane, true);
            let changed = position != state.position;
            let mut state = state;
            state.position = position;
            if changed {
                state.generation = state
                    .generation
                    .checked_add(1)
                    .ok_or(GridError::GenerationExhausted)?;
            }
            // Restore the engine indices when this view is primary, even when
            // the saved position did not change.
            let mirrored = self.mirror(model, identity, position)?;
            self.views.insert(identity, state);
            return Ok(Outcome {
                position,
                generation: state.generation,
                mirrored,
                changed,
                reveal: RevealOutcome::NotRequested,
            });
        }
        if selected_sheet_id(model)? != identity.sheet_id {
            return Err(GridError::IdentityMismatch);
        }
        let engine_position = origin.unwrap_or_else(|| {
            let view = model.get_selected_view();
            CellCoord {
                row: view.top_row.max(1),
                col: view.left_column.max(1),
            }
        });
        let aligned = ScrollPosition::aligned(engine_position);
        let position = aligned.normalized(ScrollExtents::new(
            &axes.rows,
            row_window(axes, pane.frozen_rows),
            &axes.cols,
            column_window(axes, pane.frozen_columns),
        ));
        let mut state = ViewState::new(position);
        let changed = position != aligned;
        if changed {
            state.generation = state
                .generation
                .checked_add(1)
                .ok_or(GridError::GenerationExhausted)?;
        }
        let generation = state.generation;
        let mirrored = self.mirror(model, identity, position)?;
        self.views.insert(identity, state);
        Ok(Outcome {
            position,
            generation,
            mirrored,
            changed,
            reveal: RevealOutcome::NotRequested,
        })
    }

    /// Validate the view and the selected sheet before an engine read or write.
    ///
    /// The engine holds one selected sheet. A command for another view must not
    /// change the visible selection, so validate first and return the state.
    fn validated_state(
        &self,
        model: &UserModel<'_>,
        identity: ViewIdentity,
    ) -> Result<ViewState, GridError> {
        let Some(state) = self.views.get(&identity).copied() else {
            return Err(GridError::UnknownView(identity));
        };
        if selected_sheet_id(model)? != identity.sheet_id {
            return Err(GridError::IdentityMismatch);
        }
        Ok(state)
    }

    fn scroll_pixels(
        &mut self,
        model: &mut UserModel<'_>,
        identity: ViewIdentity,
        dx: f64,
        dy: f64,
        axes: &WorksheetAxes,
        pane: Pane,
    ) -> Result<Outcome, GridError> {
        let Some(mut state) = self.views.get(&identity).copied() else {
            return Err(GridError::UnknownView(identity));
        };
        if !dx.is_finite() || !dy.is_finite() {
            return Err(GridError::InvalidDelta);
        }
        let mut position = state.position;
        let row_window = row_window(axes, pane.frozen_rows);
        let column_window = column_window(axes, pane.frozen_columns);
        let row_limit = row_window.scrolling_extent(&axes.rows) + i64::from(pane.height.max(0));
        let column_limit =
            column_window.scrolling_extent(&axes.cols) + i64::from(pane.width.max(0));
        let total_y = state.fractional_y + dy;
        let total_x = state.fractional_x + dx;
        let (whole_y, remainder_y) = split_delta(total_y, row_limit);
        let (whole_x, remainder_x) = split_delta(total_x, column_limit);
        state.fractional_y = remainder_y;
        state.fractional_x = remainder_x;
        let next = position.moved(
            whole_x,
            whole_y,
            ScrollExtents::new(&axes.rows, row_window, &axes.cols, column_window),
            pane.width,
            pane.height,
        );
        // Clear only input that pushes outward from a boundary. A half-pixel
        // event that moves away from the boundary must stay for the next event.
        if clears_fraction(
            &axes.rows,
            row_window,
            next.first_cell.row,
            next.offset_y,
            pane.height,
            total_y,
        ) {
            state.fractional_y = 0.0;
        }
        if clears_fraction(
            &axes.cols,
            column_window,
            next.first_cell.col,
            next.offset_x,
            pane.width,
            total_x,
        ) {
            state.fractional_x = 0.0;
        }
        let changed = next != position;
        position = next;
        state.position = position;
        let generation = if changed {
            state
                .generation
                .checked_add(1)
                .ok_or(GridError::GenerationExhausted)?
        } else {
            state.generation
        };
        state.generation = generation;
        let mirrored = if changed {
            self.mirror(model, identity, position)?
        } else {
            false
        };
        self.views.insert(identity, state);
        Ok(Outcome {
            position,
            generation,
            mirrored,
            changed,
            reveal: RevealOutcome::NotRequested,
        })
    }

    /// Apply a command through the legacy API. For new input routes, use
    /// [`Self::dispatch`] to check the primary view and report selection changes.
    pub fn command(
        &mut self,
        model: &mut UserModel<'_>,
        identity: ViewIdentity,
        command: GridCommand,
        pane: Pane,
    ) -> Result<Outcome, GridError> {
        self.execute_command(model, identity, command, pane, false)
    }

    pub(crate) fn execute_command(
        &mut self,
        model: &mut UserModel<'_>,
        identity: ViewIdentity,
        mut command: GridCommand,
        pane: Pane,
        require_primary: bool,
    ) -> Result<Outcome, GridError> {
        let state = if matches!(command, GridCommand::Scroll { .. }) {
            self.views
                .get(&identity)
                .copied()
                .ok_or(GridError::UnknownView(identity))?
        } else {
            self.validated_state(model, identity)?
        };
        // Keep the old command API during migration. Dispatch requires an
        // active primary view before it can write to the engine selection.
        let check_primary = match command {
            GridCommand::Navigate(NavigationIntent::Cancel) => false,
            GridCommand::Navigate(_) => require_primary,
            GridCommand::Select { .. }
            | GridCommand::SelectRange { .. }
            | GridCommand::AddArea { .. }
            | GridCommand::ExtendArea { .. }
            | GridCommand::ToggleSelectionMode(_) => true,
            GridCommand::Scroll { .. } | GridCommand::Reveal(_) => false,
        };
        if check_primary && self.primary != Some(identity) {
            return Err(GridError::ReadOnlyView);
        }
        let unchanged = || Outcome {
            position: state.position,
            generation: state.generation,
            mirrored: false,
            changed: false,
            reveal: RevealOutcome::NotRequested,
        };
        // Mode changes use the current selection and preserve the viewport.
        let requested_mode = match command {
            GridCommand::Navigate(NavigationIntent::Cancel) => Some(SelectionMode::Normal),
            GridCommand::Navigate(NavigationIntent::ExtendMode) => Some(SelectionMode::Extend),
            GridCommand::Navigate(NavigationIntent::AddMode) => Some(SelectionMode::Add),
            GridCommand::ToggleSelectionMode(mode) => Some(mode),
            _ => None,
        };
        if let Some(mode) = requested_mode {
            if self.primary == Some(identity) {
                self.toggle_selection_mode(model, identity, mode)?;
            }
            return Ok(unchanged());
        }
        if matches!(command, GridCommand::Navigate(NavigationIntent::Page(_))) && pane.height <= 0 {
            return Ok(unchanged());
        }
        let current = current_axes(model, identity)?;
        let axes = &current;
        if self.primary == Some(identity) && !matches!(command, GridCommand::Scroll { .. }) {
            self.forget_stale_selection(model, identity);
            if let GridCommand::Navigate(intent) = &mut command {
                *intent = self.resolve_extension_intent(identity, *intent);
            }
            if let Some(change) = self.plan_areas(model, identity, command, axes)? {
                let mut position = state.position;
                let reveal = if let Some(focus) = change.reveal {
                    let target = RevealTarget {
                        first: focus,
                        last: focus,
                        focus: None,
                    };
                    self.reveal_target(model, identity, &mut position, &target, axes, pane)?
                } else {
                    RevealOutcome::NotRequested
                };
                if change.project {
                    let snapshot = &change.areas.snapshot;
                    model
                        .project_selection(SingleSelection {
                            active_cell: snapshot.active_cell(),
                            range: snapshot.active_target().range(),
                        })
                        .map_err(GridError::Navigation)?;
                }
                self.selections.insert(identity, change.areas);
                if !change.project && change.reveal.is_none() {
                    return Ok(unchanged());
                }
                return self.commit(model, identity, state, position, reveal);
            }
        }
        match command {
            GridCommand::ToggleSelectionMode(_) => unreachable!("handled before reading axes"),
            GridCommand::AddArea { .. } | GridCommand::ExtendArea { .. } => {
                Err(GridError::ReadOnlyView)
            }
            GridCommand::Scroll { dx, dy } => {
                self.scroll_pixels(model, identity, dx, dy, axes, pane)
            }
            GridCommand::Navigate(intent) => {
                let result = (|| {
                    let navigation = self
                        .apply(model, intent, pane.height)
                        .map_err(GridError::Navigation)?;
                    self.remember_single_selection(model, identity, command);
                    let mut position = self.reconcile(model, state.position, axes, pane);
                    let reveal = self.reveal_target(
                        model,
                        identity,
                        &mut position,
                        &navigation.target,
                        axes,
                        pane,
                    )?;
                    self.commit(model, identity, state, position, reveal)
                })();
                if result.is_err() {
                    // The engine can move before a later step fails. Import
                    // its current origin so the caller can present the result.
                    let _ = self.sync(model, identity, pane);
                }
                result
            }
            GridCommand::Select { focus, reveal, .. }
            | GridCommand::SelectRange {
                active: focus,
                reveal,
                ..
            } => {
                let mut position = state.position;
                let reveal = match reveal {
                    SelectionReveal::PreserveViewport => RevealOutcome::NotRequested,
                    SelectionReveal::RevealFocus => {
                        let target = RevealTarget {
                            first: focus,
                            last: focus,
                            focus: None,
                        };
                        validate_reveal_target(&target)?;
                        self.reveal_target(model, identity, &mut position, &target, axes, pane)?
                    }
                };
                // Check reveal before changing the area. The selection setters
                // leave the engine origin alone if a selection write fails.
                match command {
                    GridCommand::Select { anchor, .. } => model.select_area(anchor, focus),
                    GridCommand::SelectRange { range, .. } => {
                        model.project_selection(SingleSelection {
                            active_cell: focus,
                            range,
                        })
                    }
                    _ => unreachable!("selection command checked above"),
                }
                .map_err(GridError::Navigation)?;
                self.remember_single_selection(model, identity, command);
                self.commit(model, identity, state, position, reveal)
            }
            GridCommand::Reveal(target) => {
                validate_reveal_target(&target)?;
                let mut position = state.position;
                let reveal =
                    self.reveal_target(model, identity, &mut position, &target, axes, pane)?;
                self.commit(model, identity, state, position, reveal)
            }
        }
    }

    /// Reconcile an engine origin that moved outside the command path.
    pub fn sync(
        &mut self,
        model: &UserModel<'_>,
        identity: ViewIdentity,
        pane: Pane,
    ) -> Result<Outcome, GridError> {
        let state = self.validated_state(model, identity)?;
        let current = current_axes(model, identity)?;
        let axes = &current;
        let position = self.reconcile(model, state.position, axes, pane);
        let changed = position != state.position;
        let mut state = state;
        state.position = position;
        if changed {
            state.generation = state
                .generation
                .checked_add(1)
                .ok_or(GridError::GenerationExhausted)?;
        }
        self.views.insert(identity, state);
        Ok(Outcome {
            position,
            generation: state.generation,
            mirrored: false,
            changed,
            reveal: RevealOutcome::NotRequested,
        })
    }

    /// Normalize and end-clamp before the next frame.
    pub fn resize(
        &mut self,
        model: &mut UserModel<'_>,
        identity: ViewIdentity,
        pane: Pane,
    ) -> Result<Outcome, GridError> {
        let Some(state) = self.views.get(&identity).copied() else {
            return Err(GridError::UnknownView(identity));
        };
        let current = current_axes(model, identity)?;
        let axes = &current;
        let position = self.normalize(state.position, axes, pane, true);
        self.commit(
            model,
            identity,
            state,
            position,
            RevealOutcome::NotRequested,
        )
    }

    fn reconcile(
        &self,
        model: &UserModel<'_>,
        mut position: ScrollPosition,
        axes: &WorksheetAxes,
        pane: Pane,
    ) -> ScrollPosition {
        let view = model.get_selected_view();
        if view.top_row != position.first_cell.row {
            position.first_cell.row = view.top_row.max(1);
            position.offset_y = 0;
        }
        if view.left_column != position.first_cell.col {
            position.first_cell.col = view.left_column.max(1);
            position.offset_x = 0;
        }
        self.normalize(position, axes, pane, true)
    }

    fn commit(
        &mut self,
        model: &mut UserModel<'_>,
        identity: ViewIdentity,
        mut state: ViewState,
        position: ScrollPosition,
        reveal: RevealOutcome,
    ) -> Result<Outcome, GridError> {
        let changed = position != state.position;
        state.position = position;
        if changed {
            state.generation = state
                .generation
                .checked_add(1)
                .ok_or(GridError::GenerationExhausted)?;
        }
        let generation = state.generation;
        // Engine navigation can move the aligned origin before reveal restores
        // the accepted position. Check the model even when the pixels stay put.
        let mirrored = self.mirror(model, identity, position)?;
        self.views.insert(identity, state);
        Ok(Outcome {
            position,
            generation,
            mirrored,
            changed,
            reveal,
        })
    }

    fn reveal_target(
        &self,
        model: &UserModel<'_>,
        identity: ViewIdentity,
        position: &mut ScrollPosition,
        target: &RevealTarget,
        axes: &WorksheetAxes,
        pane: Pane,
    ) -> Result<RevealOutcome, GridError> {
        if let Some(reason) = skip_reason(target, pane) {
            return Ok(RevealOutcome::Skipped(reason));
        }
        let (first, last) = resolve_reveal(model, identity, target)?;
        let row = reveal_axis(
            position.first_cell.row,
            position.offset_y,
            first.row,
            last.row,
            &axes.rows,
            row_window(axes, pane.frozen_rows),
            pane.height,
        )?;
        let column = reveal_axis(
            position.first_cell.col,
            position.offset_x,
            first.col,
            last.col,
            &axes.cols,
            column_window(axes, pane.frozen_columns),
            pane.width,
        )?;
        let next = ScrollPosition {
            first_cell: CellCoord {
                row: row.first,
                col: column.first,
            },
            offset_x: column.offset,
            offset_y: row.offset,
        };
        let moved = next != *position;
        *position = next;
        Ok(if moved {
            RevealOutcome::Moved
        } else {
            RevealOutcome::AlreadyVisible
        })
    }
}

/// Reject a target outside the sheet or with an inconsistent focus.
///
/// A clamped reveal would report `AlreadyVisible` for a cell that does not
/// exist. Return `NotVisible` instead so the host sees the bad target.
fn validate_reveal_target(target: &RevealTarget) -> Result<(), GridError> {
    if !in_bounds(target.first)
        || !in_bounds(target.last)
        || target.first.row > target.last.row
        || target.first.col > target.last.col
    {
        return Err(GridError::NotVisible);
    }
    let focus_ok = match target.focus {
        None => true,
        Some(focus) => {
            in_bounds(focus)
                && focus.row >= target.first.row
                && focus.row <= target.last.row
                && focus.col >= target.first.col
                && focus.col <= target.last.col
        }
    };
    if !focus_ok {
        return Err(GridError::NotVisible);
    }
    Ok(())
}

fn skip_reason(target: &RevealTarget, pane: Pane) -> Option<SkipReason> {
    if pane.width <= 0 || pane.height <= 0 {
        return Some(SkipReason::EmptyPane);
    }
    if target.first.col == 1 && target.last.col == LAST_COLUMN {
        return Some(SkipReason::FullRow);
    }
    if target.first.row == 1 && target.last.row == LAST_ROW {
        return Some(SkipReason::FullColumn);
    }
    None
}

fn resolve_reveal(
    model: &UserModel<'_>,
    identity: ViewIdentity,
    target: &RevealTarget,
) -> Result<(CellCoord, CellCoord), GridError> {
    if let Some(focus) = target.focus {
        return merged_range(model, identity, focus, focus);
    }
    if target.first == target.last {
        merged_range(model, identity, target.first, target.last)
    } else {
        Ok((target.first, target.last))
    }
}

impl NavigationController {
    /// Current accepted position for a view.
    pub fn view_position(&self, identity: ViewIdentity) -> Option<ScrollPosition> {
        self.views.get(&identity).map(|state| state.position)
    }

    /// Drop an attachment when the host closes its view.
    pub fn remove_view(&mut self, identity: ViewIdentity) {
        self.views.remove(&identity);
        self.discard_selection(identity);
        if self.primary == Some(identity) {
            self.primary = None;
        }
    }

    /// Drop all positions for a deleted sheet.
    pub fn remove_sheet(&mut self, workbook_id: u64, sheet_id: SheetId) {
        let same_sheet = |identity: ViewIdentity| {
            identity.workbook_id == workbook_id && identity.sheet_id == sheet_id
        };
        self.views.retain(|identity, _| !same_sheet(*identity));
        self.selections.retain(|identity, _| !same_sheet(*identity));
        if self.primary.is_some_and(same_sheet) {
            self.primary = None;
        }
    }

    /// Clear all saved positions on workbook replacement.
    pub fn reset(&mut self) {
        self.views.clear();
        self.selections.clear();
        self.primary = None;
    }

    fn normalize(
        &self,
        position: ScrollPosition,
        axes: &WorksheetAxes,
        pane: Pane,
        clamp_end: bool,
    ) -> ScrollPosition {
        let row_window = row_window(axes, pane.frozen_rows);
        let column_window = column_window(axes, pane.frozen_columns);
        let normalized = position.normalized(ScrollExtents::new(
            &axes.rows,
            row_window,
            &axes.cols,
            column_window,
        ));
        if clamp_end {
            clamp_end_position(
                normalized,
                axes,
                row_window,
                column_window,
                pane.width,
                pane.height,
            )
        } else {
            normalized
        }
    }

    fn mirror(
        &mut self,
        model: &mut UserModel<'_>,
        identity: ViewIdentity,
        position: ScrollPosition,
    ) -> Result<bool, GridError> {
        if self.primary != Some(identity) {
            // A secondary view keeps its own position and never changes the
            // selected engine sheet.
            return Ok(false);
        }
        let sheet_id = selected_sheet_id(model)?;
        if sheet_id != identity.sheet_id {
            return Ok(false);
        }
        let view = model.get_selected_view();
        if view.top_row == position.first_cell.row && view.left_column == position.first_cell.col {
            return Ok(false);
        }
        #[cfg(test)]
        if std::mem::take(&mut self.fail_next_engine_write) {
            return Err(GridError::Engine("injected setter failure".into()));
        }
        model
            .set_top_left_visible_cell(position.first_cell.row, position.first_cell.col)
            .map_err(|error| GridError::Engine(error.to_string()))?;
        Ok(true)
    }
}

pub(crate) fn selected_sheet_id(model: &UserModel<'_>) -> Result<SheetId, GridError> {
    let sheet = model.get_selected_sheet();
    model
        .get_model()
        .workbook
        .worksheet(sheet)
        .map(|worksheet| SheetId::new(worksheet.sheet_id))
        .map_err(|error| GridError::Engine(error.to_string()))
}

fn sheet_index(model: &UserModel<'_>, sheet_id: SheetId) -> Result<SheetIndex, GridError> {
    model
        .get_model()
        .workbook
        .worksheets
        .iter()
        .position(|worksheet| worksheet.sheet_id == sheet_id.get())
        .and_then(|index| u32::try_from(index).ok())
        .map(SheetIndex::new)
        .ok_or(GridError::IdentityMismatch)
}

/// Expand a single-cell target to its merged bounds.
fn merged_range(
    model: &UserModel<'_>,
    identity: ViewIdentity,
    first: CellCoord,
    last: CellCoord,
) -> Result<(CellCoord, CellCoord), GridError> {
    if first != last {
        return Ok((first, last));
    }
    let sheet = sheet_index(model, identity.sheet_id)?;
    let merges = model
        .get_merged_cells(sheet.get())
        .map_err(|error| GridError::Engine(error.to_string()))?;
    for merge in merges {
        if (merge.row..merge.row + merge.height).contains(&first.row)
            && (merge.column..merge.column + merge.width).contains(&first.col)
        {
            return Ok((
                CellCoord {
                    row: merge.row,
                    col: merge.column,
                },
                CellCoord {
                    row: merge.last_row(),
                    col: merge.last_column(),
                },
            ));
        }
    }
    Ok((first, last))
}

/// True when the axis cannot move in the input direction.
///
/// The fraction is discarded only when the input pushes past the start or end.
/// A zero delta keeps an existing remainder. A pane that cannot scroll has no
/// reachable boundary, so its fraction is always discarded.
fn clears_fraction(
    axis: &RunAxis,
    window: ScrollAxisWindow,
    first: i32,
    offset: i32,
    pane: i32,
    delta: f64,
) -> bool {
    if pane <= 0 || window.is_empty() {
        return true;
    }
    let total = window.scrolling_extent(axis);
    let max = (total - i64::from(pane)).max(0);
    let current = distance(axis, window, first, offset);
    (current <= 0 && delta < 0.0) || (current >= max && delta > 0.0)
}

fn clamp_end_position(
    position: ScrollPosition,
    axes: &WorksheetAxes,
    row_window: ScrollAxisWindow,
    column_window: ScrollAxisWindow,
    width: i32,
    height: i32,
) -> ScrollPosition {
    let row = clamp_axis(
        position.first_cell.row,
        position.offset_y,
        &axes.rows,
        row_window,
        height,
    );
    let column = clamp_axis(
        position.first_cell.col,
        position.offset_x,
        &axes.cols,
        column_window,
        width,
    );
    ScrollPosition {
        first_cell: CellCoord {
            row: row.first,
            col: column.first,
        },
        offset_x: column.offset,
        offset_y: row.offset,
    }
}

fn clamp_axis(
    first: i32,
    offset: i32,
    axis: &RunAxis,
    window: ScrollAxisWindow,
    pane: i32,
) -> AxisScroll {
    if pane <= 0 || window.is_empty() {
        return AxisScroll { first, offset };
    }
    let total = window.scrolling_extent(axis);
    if total <= 0 {
        return AxisScroll {
            first: window.first,
            offset: 0,
        };
    }
    let max = (total - i64::from(pane)).max(0);
    let current = distance(axis, window, first, offset);
    if current <= max {
        return AxisScroll { first, offset };
    }
    located(axis, window, max)
}

/// Reveal a target interval on one axis. `pane <= 0` keeps the position.
fn reveal_axis(
    first: i32,
    offset: i32,
    target_first: i32,
    target_last: i32,
    axis: &RunAxis,
    window: ScrollAxisWindow,
    pane: i32,
) -> Result<AxisScroll, GridError> {
    // A dimension change can move the offset into a different cell.
    let current = window.clamp_end(first, offset, axis, pane);
    if pane <= 0 {
        return Ok(current);
    }

    // Measure the whole target before clipping. Its frozen part can contain
    // all visible pixels when the rest of the target is hidden.
    let base = axis.extent_before(window.first);
    let target_start = axis.extent_before(target_first) - base;
    let target_end = axis.extent_before(target_last.saturating_add(1)) - base;
    if target_end <= target_start {
        return Err(GridError::NotVisible);
    }
    if target_end <= 0 {
        return Ok(current);
    }

    // The frozen part is already visible. Reveal the part in the scrolling pane.
    let target_start = target_start.max(0);
    let span = target_end - target_start;
    let start = distance(axis, window, current.first, current.offset);
    let pane = i64::from(pane);
    let total = window.scrolling_extent(axis);
    let max = (total - pane).max(0);
    let fully_visible = target_start >= start && target_end <= start + pane;
    if fully_visible {
        return Ok(current);
    }
    let next = if span > pane {
        // An oversized target that already covers the pane keeps position.
        if target_start <= start && target_end >= start + pane {
            return Ok(current);
        }
        let leading = (start - target_start).unsigned_abs();
        let trailing = (start + pane - target_end).unsigned_abs();
        if leading <= trailing {
            target_start
        } else {
            target_end - pane
        }
    } else if target_start < start {
        target_start
    } else {
        target_end - pane
    };
    Ok(located(axis, window, next.clamp(0, max)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_canvas_core::navigation::{Direction, NavigationIntent};

    fn model() -> UserModel<'static> {
        let mut model = UserModel::new_empty("scroll", "en", "UTC", "en").unwrap();
        model.set_rows_height(0, 1, 200, 20.0).unwrap();
        model.set_columns_width(0, 1, 200, 30.0).unwrap();
        model
    }

    fn scope(model: &UserModel<'_>, view_id: u64) -> ViewIdentity {
        ViewIdentity {
            workbook_id: 7,
            view_id,
            sheet_id: SheetId::new(model.get_model().workbook.worksheet(0).unwrap().sheet_id),
        }
    }

    fn pane(width: i32, height: i32) -> Pane {
        Pane {
            width,
            height,
            frozen_rows: 0,
            frozen_columns: 0,
        }
    }

    /// Move one view to a cell with pixel input from the current dimensions.
    fn move_to(
        controller: &mut NavigationController,
        model: &mut UserModel<'_>,
        scope: ViewIdentity,
        viewport: Pane,
        row: i32,
        col: i32,
    ) {
        let position = controller.view_position(scope).unwrap();
        let axes =
            WorksheetAxes::from_model(model, SheetIndex::new(model.get_selected_sheet())).unwrap();
        let dx = axes.cols.extent_before(col)
            - axes.cols.extent_before(position.first_cell.col)
            - i64::from(position.offset_x);
        let dy = axes.rows.extent_before(row)
            - axes.rows.extent_before(position.first_cell.row)
            - i64::from(position.offset_y);
        if dx == 0 && dy == 0 {
            return;
        }
        controller
            .command(
                model,
                scope,
                GridCommand::Scroll {
                    dx: dx as f64,
                    dy: dy as f64,
                },
                viewport,
            )
            .unwrap();
    }

    #[test]
    fn fractional_pixels_accumulate_and_keep_signed_remainders() {
        let mut model = model();
        let scope = scope(&model, 0);
        let viewport = pane(100, 100);
        let mut controller = NavigationController::default();
        controller.activate(scope);
        controller
            .attach(&mut model, scope, viewport, None)
            .unwrap();
        let update = controller
            .command(
                &mut model,
                scope,
                GridCommand::Scroll { dx: 0.0, dy: 7.6 },
                viewport,
            )
            .unwrap();
        assert_eq!(update.position.offset_y, 7);
        assert!(!update.mirrored);
        let update = controller
            .command(
                &mut model,
                scope,
                GridCommand::Scroll { dx: 0.0, dy: 7.6 },
                viewport,
            )
            .unwrap();
        assert_eq!(update.position.offset_y, 15);
        // Crossing a cell boundary mirrors the new engine row.
        let update = controller
            .command(
                &mut model,
                scope,
                GridCommand::Scroll { dx: 0.0, dy: 6.0 },
                viewport,
            )
            .unwrap();
        assert_eq!(update.position.first_cell.row, 2);
        assert_eq!(update.position.offset_y, 1);
        assert!(update.mirrored);
        assert_eq!(model.get_selected_view().top_row, 2);
        // A negative remainder is retained across events.
        let update = controller
            .command(
                &mut model,
                scope,
                GridCommand::Scroll { dx: 0.0, dy: -7.4 },
                viewport,
            )
            .unwrap();
        assert_eq!(update.position.first_cell.row, 1);
        assert_eq!(update.position.offset_y, 14);
    }

    #[test]
    fn pixels_cross_hidden_intervals_from_current_dimensions() {
        let mut model = model();
        model.set_rows_hidden(0, 2, 2_000, true).unwrap();
        let scope = scope(&model, 0);
        let viewport = pane(100, 100);
        let mut controller = NavigationController::default();
        model.set_top_left_visible_cell(2_000, 1).unwrap();
        controller
            .attach(&mut model, scope, viewport, None)
            .unwrap();
        assert_eq!(
            controller.view_position(scope).unwrap().first_cell.row,
            2_001
        );
        let update = controller
            .command(
                &mut model,
                scope,
                GridCommand::Scroll { dx: 0.0, dy: 10.0 },
                viewport,
            )
            .unwrap();
        assert_eq!(update.position.offset_y, 10);
        assert!(update.position.first_cell.row > 2_000);
    }

    #[test]
    fn exhausted_generation_rejects_the_change_before_the_engine_write() {
        let mut model = model();
        let scope = scope(&model, 0);
        let viewport = pane(100, 100);
        let mut controller = NavigationController::default();
        controller
            .attach(&mut model, scope, viewport, None)
            .unwrap();
        controller.views.get_mut(&scope).unwrap().generation = u64::MAX;
        let before = controller.view_position(scope).unwrap();
        assert_eq!(
            controller.command(
                &mut model,
                scope,
                GridCommand::Scroll {
                    dx: 120.0,
                    dy: 80.0
                },
                viewport,
            ),
            Err(GridError::GenerationExhausted)
        );
        assert_eq!(controller.view_position(scope), Some(before));
        assert_eq!(
            (
                model.get_selected_view().top_row,
                model.get_selected_view().left_column
            ),
            (1, 1)
        );
    }

    #[test]
    fn navigate_validates_the_view_and_sheet_before_the_engine_write() {
        let mut model = model();
        let scope = scope(&model, 0);
        let viewport = pane(100, 100);
        let mut controller = NavigationController::default();
        controller
            .attach(&mut model, scope, viewport, None)
            .unwrap();
        model.set_selected_cell(5, 5).unwrap();
        let before = model.get_selected_cell();

        // An unknown view must not move the selected sheet.
        let unknown = ViewIdentity {
            view_id: 99,
            ..scope
        };
        assert_eq!(
            controller.command(
                &mut model,
                unknown,
                GridCommand::Navigate(NavigationIntent::Step(Direction::Down)),
                viewport,
            ),
            Err(GridError::UnknownView(unknown))
        );
        assert_eq!(model.get_selected_cell(), before);

        // A view for another sheet must not move this sheet either.
        let other_sheet = ViewIdentity {
            sheet_id: SheetId::new(scope.sheet_id.get() + 1),
            view_id: 3,
            ..scope
        };
        controller.views.insert(
            other_sheet,
            ViewState::new(ScrollPosition::aligned(CellCoord { row: 1, col: 1 })),
        );
        assert_eq!(
            controller.command(
                &mut model,
                other_sheet,
                GridCommand::Navigate(NavigationIntent::Step(Direction::Down)),
                viewport,
            ),
            Err(GridError::IdentityMismatch)
        );
        assert_eq!(model.get_selected_cell(), before);
    }

    #[test]
    fn engine_setter_failure_keeps_the_accepted_position() {
        let mut model = model();
        let scope = scope(&model, 0);
        let viewport = pane(100, 100);
        let mut controller = NavigationController::default();
        controller.activate(scope);
        controller
            .attach(&mut model, scope, viewport, None)
            .unwrap();
        controller.fail_next_engine_write = true;
        let before = controller.view_position(scope).unwrap();
        let result = controller.command(
            &mut model,
            scope,
            GridCommand::Scroll {
                dx: 150.0,
                dy: 100.0,
            },
            viewport,
        );
        assert!(matches!(result, Err(GridError::Engine(_))));
        assert_eq!(controller.view_position(scope), Some(before));
        assert_eq!(model.get_selected_view().top_row, 1);
        assert_eq!(model.get_selected_view().left_column, 1);
    }

    #[test]
    fn views_keep_separate_positions_and_sheet_deletion_clears_them() {
        let mut model = model();
        let first = scope(&model, 0);
        let second = scope(&model, 1);
        let viewport = pane(100, 100);
        let mut controller = NavigationController::default();
        controller.activate(first);
        controller
            .attach(&mut model, first, viewport, None)
            .unwrap();
        controller
            .attach(&mut model, second, viewport, None)
            .unwrap();
        move_to(&mut controller, &mut model, first, viewport, 4, 3);
        // The primary view mirrors the engine; the secondary view keeps its
        // own origin and never moves the selected engine sheet.
        assert_eq!(controller.view_position(first).unwrap().first_cell.row, 4);
        assert_eq!(
            controller.view_position(second).unwrap().first_cell,
            CellCoord { row: 1, col: 1 }
        );
        assert_eq!(model.get_selected_view().top_row, 4);
        move_to(&mut controller, &mut model, second, viewport, 7, 2);
        assert_eq!(
            controller.view_position(second).unwrap().first_cell,
            CellCoord { row: 7, col: 2 }
        );
        assert_eq!(controller.view_position(first).unwrap().first_cell.row, 4);
        assert_eq!(model.get_selected_view().top_row, 4);
        // Re-import restores the saved position, not the engine origin.
        let restored = controller
            .attach(&mut model, first, viewport, None)
            .unwrap();
        assert_eq!(restored.position.first_cell.row, 4);
        controller.remove_sheet(first.workbook_id, first.sheet_id);
        assert!(controller.view_position(first).is_none());
        assert!(controller.view_position(second).is_none());
        let reimported = controller
            .attach(&mut model, first, viewport, None)
            .unwrap();
        assert_eq!(reimported.position.first_cell.row, 4);
        assert_eq!(reimported.generation, 0);
        controller.reset();
        assert!(controller.view_position(first).is_none());
    }

    #[test]
    fn restoring_a_primary_view_restores_the_engine_origin() {
        let mut model = model();
        let first = scope(&model, 0);
        let second = scope(&model, 1);
        let viewport = pane(100, 100);
        let mut controller = NavigationController::default();

        controller.activate(first);
        controller
            .attach(&mut model, first, viewport, None)
            .unwrap();
        move_to(&mut controller, &mut model, first, viewport, 10, 1);
        assert_eq!(model.get_selected_view().top_row, 10);

        controller
            .attach(&mut model, second, viewport, None)
            .unwrap();
        controller.activate(second);
        move_to(&mut controller, &mut model, second, viewport, 20, 1);
        assert_eq!(model.get_selected_view().top_row, 20);

        // The saved position stays equal, but the engine origin still belongs
        // to the other view. Restoring the primary view must move the engine.
        controller.activate(first);
        let restored = controller
            .attach(&mut model, first, viewport, None)
            .unwrap();
        assert_eq!(restored.position.first_cell.row, 10);
        assert!(!restored.changed);
        assert!(restored.mirrored);
        assert_eq!(model.get_selected_view().top_row, 10);
    }

    #[test]
    fn attach_reports_a_normalized_origin_change() {
        let mut model = model();
        model.set_rows_hidden(0, 2, 2, true).unwrap();
        model.set_top_left_visible_cell(2, 1).unwrap();
        let scope = scope(&model, 0);
        let viewport = pane(100, 100);
        let mut controller = NavigationController::default();
        controller.activate(scope);

        let update = controller
            .attach(&mut model, scope, viewport, None)
            .unwrap();

        assert_eq!(update.position.first_cell.row, 3);
        assert!(update.mirrored);
        assert!(update.changed);
        assert_eq!(update.generation, 1);
        assert_eq!(model.get_selected_view().top_row, 3);
    }

    #[test]
    fn aligned_attach_reports_generation_zero() {
        let mut model = model();
        let scope = scope(&model, 0);
        let viewport = pane(100, 100);
        let mut controller = NavigationController::default();
        let update = controller
            .attach(
                &mut model,
                scope,
                viewport,
                Some(CellCoord { row: 2, col: 2 }),
            )
            .unwrap();
        assert!(!update.changed);
        assert_eq!(update.generation, 0);
        assert_eq!(update.position.first_cell, CellCoord { row: 2, col: 2 });
    }

    #[test]
    fn operations_read_changed_dimensions_and_hidden_cells() {
        for operation in 0..4 {
            let mut model = model();
            let identity = scope(&model, 0);
            let viewport = pane(90, 60);
            let mut controller = NavigationController::default();
            controller.activate(identity);
            controller
                .attach(&mut model, identity, viewport, None)
                .unwrap();
            controller
                .command(
                    &mut model,
                    identity,
                    GridCommand::Scroll { dx: 15.0, dy: 15.0 },
                    viewport,
                )
                .unwrap();

            model.set_rows_height(0, 1, 1, 10.0).unwrap();
            model.set_columns_width(0, 1, 1, 10.0).unwrap();
            let apply = |controller: &mut NavigationController, model: &mut UserModel<'_>| {
                match operation {
                    0 => controller.attach(model, identity, viewport, None),
                    1 => controller.command(
                        model,
                        identity,
                        GridCommand::Scroll { dx: 0.0, dy: 0.0 },
                        viewport,
                    ),
                    2 => controller.sync(model, identity, viewport),
                    _ => controller.resize(model, identity, viewport),
                }
                .unwrap()
            };
            let resized = apply(&mut controller, &mut model);
            assert_eq!(resized.position.first_cell, CellCoord { row: 2, col: 2 });
            assert_eq!(
                (resized.position.offset_x, resized.position.offset_y),
                (5, 5)
            );
            assert_eq!(resized.generation, 2);

            model.set_rows_hidden(0, 2, 2, true).unwrap();
            model.set_columns_hidden(0, 2, 2, true).unwrap();
            model.set_top_left_visible_cell(2, 2).unwrap();
            let hidden = apply(&mut controller, &mut model);
            assert_eq!(hidden.position.first_cell, CellCoord { row: 3, col: 3 });
            assert_eq!((hidden.position.offset_x, hidden.position.offset_y), (5, 5));
            assert_eq!(hidden.generation, 3);
        }
    }

    #[test]
    fn background_view_uses_its_sheet_dimensions_without_changing_the_selected_sheet() {
        let mut model = model();
        let identity = scope(&model, 0);
        let viewport = pane(90, 60);
        let mut controller = NavigationController::default();
        controller.activate(identity);
        controller
            .attach(&mut model, identity, viewport, None)
            .unwrap();
        model.new_sheet().unwrap();
        model.set_rows_height(1, 1, 10, 80.0).unwrap();
        model.set_columns_width(1, 1, 10, 90.0).unwrap();
        model.set_selected_sheet(1).unwrap();
        model.set_selected_cell(4, 5).unwrap();
        model.set_top_left_visible_cell(3, 4).unwrap();
        let before = model.get_selected_view();

        // The primary view still belongs to sheet A while the engine shows B.
        let moved = controller
            .command(
                &mut model,
                identity,
                GridCommand::Scroll { dx: 35.0, dy: 25.0 },
                viewport,
            )
            .unwrap();
        assert_eq!(moved.position.first_cell, CellCoord { row: 2, col: 2 });
        assert_eq!((moved.position.offset_x, moved.position.offset_y), (5, 5));
        assert!(!moved.mirrored);

        model.set_rows_height(0, 2, 2, 3.0).unwrap();
        model.set_columns_width(0, 2, 2, 3.0).unwrap();
        let resized = controller.resize(&mut model, identity, viewport).unwrap();
        assert_eq!(resized.position.first_cell, CellCoord { row: 3, col: 3 });
        assert_eq!(
            (resized.position.offset_x, resized.position.offset_y),
            (2, 2)
        );
        assert!(!resized.mirrored);
        let restored = controller
            .attach(&mut model, identity, viewport, None)
            .unwrap();
        assert_eq!(restored.position, resized.position);
        assert!(!restored.mirrored);
        let after = model.get_selected_view();
        assert_eq!(
            (
                after.sheet,
                after.row,
                after.column,
                after.top_row,
                after.left_column
            ),
            (
                before.sheet,
                before.row,
                before.column,
                before.top_row,
                before.left_column
            )
        );
        assert_eq!(after.range, before.range);

        assert_eq!(
            controller.sync(&model, identity, viewport),
            Err(GridError::IdentityMismatch)
        );
        assert_eq!(
            controller.command(
                &mut model,
                identity,
                GridCommand::Navigate(NavigationIntent::Step(Direction::Down)),
                viewport,
            ),
            Err(GridError::IdentityMismatch)
        );
        assert_eq!(
            model.get_selected_cell(),
            (before.sheet, before.row, before.column)
        );
    }

    #[test]
    fn sheet_reordering_keeps_the_stable_identity_and_current_dimensions() {
        let mut model = model();
        model.set_rows_height(0, 1, 5, 40.0).unwrap();
        let identity = scope(&model, 0);
        let viewport = pane(90, 60);
        let mut controller = NavigationController::default();
        controller
            .attach(&mut model, identity, viewport, None)
            .unwrap();
        model.new_sheet().unwrap();
        model.move_sheet(0, 1).unwrap();
        model.set_selected_sheet(1).unwrap();

        let moved = controller
            .command(
                &mut model,
                identity,
                GridCommand::Scroll { dx: 0.0, dy: 30.0 },
                viewport,
            )
            .unwrap();
        assert_eq!(moved.position.first_cell.row, 1);
        assert_eq!(moved.position.offset_y, 30);
        assert_eq!(selected_sheet_id(&model).unwrap(), identity.sheet_id);
    }

    #[test]
    fn sync_handles_a_frozen_column_band_that_consumes_the_axis() {
        let mut model = model();
        let scope = scope(&model, 0);
        let viewport = Pane {
            width: 90,
            height: 100,
            frozen_rows: 0,
            frozen_columns: 16_384,
        };
        let mut controller = NavigationController::default();
        controller.activate(scope);
        controller
            .attach(&mut model, scope, viewport, None)
            .unwrap();
        let update = controller.sync(&model, scope, viewport).unwrap();
        assert_eq!(update.position.first_cell.col, 16_384);
        assert_eq!(update.position.offset_x, 0);
    }

    #[test]
    fn fractional_pixels_accumulate_away_from_the_top_boundary() {
        let mut model = model();
        let scope = scope(&model, 0);
        let viewport = pane(100, 100);
        let mut controller = NavigationController::default();
        controller.activate(scope);
        controller
            .attach(&mut model, scope, viewport, None)
            .unwrap();

        for _ in 0..2 {
            let update = controller
                .command(
                    &mut model,
                    scope,
                    GridCommand::Scroll { dx: 0.0, dy: 0.5 },
                    viewport,
                )
                .unwrap();
            assert_eq!(update.position.first_cell.row, 1);
        }

        assert_eq!(
            controller.view_position(scope).unwrap().offset_y,
            1,
            "two half-pixel events at the top must move one pixel"
        );
    }

    #[test]
    fn fractional_pixels_clear_only_the_outward_direction() {
        let mut model = model();
        let scope = scope(&model, 0);
        let viewport = pane(100, 100);
        let mut controller = NavigationController::default();
        controller.activate(scope);
        controller
            .attach(&mut model, scope, viewport, None)
            .unwrap();

        // A negative fraction at the top is outward and is discarded.
        controller
            .command(
                &mut model,
                scope,
                GridCommand::Scroll { dx: 0.0, dy: -0.5 },
                viewport,
            )
            .unwrap();
        let down = controller
            .command(
                &mut model,
                scope,
                GridCommand::Scroll { dx: 0.0, dy: 1.0 },
                viewport,
            )
            .unwrap();
        assert_eq!(down.position.offset_y, 1);

        // Set only the final ten rows. The sheet keeps its actual row limit.
        model
            .set_rows_height(0, LAST_ROW - 9, LAST_ROW, 20.0)
            .unwrap();
        move_to(
            &mut controller,
            &mut model,
            scope,
            viewport,
            LAST_ROW - 4,
            1,
        );
        controller
            .command(
                &mut model,
                scope,
                GridCommand::Scroll { dx: 0.0, dy: 0.5 },
                viewport,
            )
            .unwrap();
        let up = controller
            .command(
                &mut model,
                scope,
                GridCommand::Scroll { dx: 0.0, dy: -1.0 },
                viewport,
            )
            .unwrap();
        assert_eq!(up.position.first_cell.row, LAST_ROW - 5);
        assert_eq!(up.position.offset_y, 19);
    }

    #[test]
    fn resize_clamps_the_saved_position() {
        let mut model = model();
        model
            .set_rows_height(0, LAST_ROW - 9, LAST_ROW, 20.0)
            .unwrap();
        let scope = scope(&model, 0);
        let viewport = pane(90, 60);
        let mut controller = NavigationController::default();
        controller
            .attach(&mut model, scope, viewport, None)
            .unwrap();
        move_to(
            &mut controller,
            &mut model,
            scope,
            viewport,
            LAST_ROW - 4,
            1,
        );
        let resized = controller.resize(&mut model, scope, pane(90, 200)).unwrap();
        assert_eq!(resized.position.first_cell.row, LAST_ROW - 9);
        assert_eq!(resized.position.offset_y, 0);
    }

    #[test]
    fn command_reveals_a_same_origin_target_inline() {
        let mut model = model();
        let scope = scope(&model, 0);
        let pane = pane(100, 100);
        let mut controller = NavigationController::default();
        controller.activate(scope);
        controller.attach(&mut model, scope, pane, None).unwrap();
        let scrolled = controller
            .command(
                &mut model,
                scope,
                GridCommand::Scroll { dx: 0.0, dy: 5.0 },
                pane,
            )
            .unwrap();
        assert_eq!(scrolled.position.first_cell.row, 1);
        assert_eq!(scrolled.position.offset_y, 5);
        // SheetStart selects A1. The first cell does not change, but the
        // inline reveal must remove the offset.
        let update = controller
            .command(
                &mut model,
                scope,
                GridCommand::Navigate(NavigationIntent::SheetStart),
                pane,
            )
            .unwrap();
        assert_eq!(update.position.offset_y, 0);
        assert_eq!(update.reveal, RevealOutcome::Moved);
    }

    #[test]
    fn command_reveals_an_active_cell_target() {
        let mut model = model();
        let scope = scope(&model, 0);
        let pane = pane(100, 100);
        let mut controller = NavigationController::default();
        controller.attach(&mut model, scope, pane, None).unwrap();
        let update = controller
            .command(
                &mut model,
                scope,
                GridCommand::Reveal(RevealTarget {
                    first: CellCoord { row: 21, col: 1 },
                    last: CellCoord { row: 21, col: 1 },
                    focus: None,
                }),
                pane,
            )
            .unwrap();
        // Row 21 ends at 420. A 100-pixel pane puts the origin at row 17.
        assert_eq!(update.position.first_cell.row, 17);
        assert_eq!(update.reveal, RevealOutcome::Moved);
    }

    #[test]
    fn command_reveals_the_opposite_corner_target() {
        let mut model = model();
        let scope = scope(&model, 0);
        let pane = pane(100, 100);
        let mut controller = NavigationController::default();
        controller.attach(&mut model, scope, pane, None).unwrap();
        let update = controller
            .command(
                &mut model,
                scope,
                GridCommand::Reveal(RevealTarget {
                    first: CellCoord { row: 1, col: 1 },
                    last: CellCoord { row: 11, col: 1 },
                    focus: Some(CellCoord { row: 11, col: 1 }),
                }),
                pane,
            )
            .unwrap();
        // The focus at row 11 ends at 220. The pane starts at row 7.
        assert_eq!(update.position.first_cell.row, 7);
        assert_eq!(update.reveal, RevealOutcome::Moved);
    }

    #[test]
    fn reveal_rejects_targets_outside_the_sheet() {
        let mut model = model();
        let scope = scope(&model, 0);
        let viewport = pane(100, 100);
        let mut controller = NavigationController::default();
        controller
            .attach(&mut model, scope, viewport, None)
            .unwrap();
        let before = controller.view_position(scope).unwrap();
        let target = |row, col| RevealTarget {
            first: CellCoord { row, col },
            last: CellCoord { row, col },
            focus: None,
        };
        for invalid in [
            target(0, 1),
            target(LAST_ROW + 1, 1),
            target(1, 0),
            target(1, LAST_COLUMN + 1),
            RevealTarget {
                first: CellCoord { row: 4, col: 1 },
                last: CellCoord { row: 3, col: 1 },
                focus: None,
            },
            RevealTarget {
                first: CellCoord { row: 1, col: 1 },
                last: CellCoord { row: 3, col: 1 },
                focus: Some(CellCoord { row: 4, col: 1 }),
            },
        ] {
            assert_eq!(
                controller.command(&mut model, scope, GridCommand::Reveal(invalid), viewport,),
                Err(GridError::NotVisible)
            );
            assert_eq!(controller.view_position(scope), Some(before));
        }
        assert!(
            controller
                .command(
                    &mut model,
                    scope,
                    GridCommand::Reveal(target(80, 1)),
                    viewport,
                )
                .is_ok()
        );
    }

    #[test]
    fn command_skips_full_row_and_full_column_targets() {
        let mut model = model();
        let scope = scope(&model, 0);
        let pane = pane(100, 100);
        let mut controller = NavigationController::default();
        controller.attach(&mut model, scope, pane, None).unwrap();
        let full_row = controller
            .command(
                &mut model,
                scope,
                GridCommand::Reveal(RevealTarget {
                    first: CellCoord { row: 5, col: 1 },
                    last: CellCoord {
                        row: 5,
                        col: LAST_COLUMN,
                    },
                    focus: None,
                }),
                pane,
            )
            .unwrap();
        assert_eq!(full_row.reveal, RevealOutcome::Skipped(SkipReason::FullRow));
        let full_column = controller
            .command(
                &mut model,
                scope,
                GridCommand::Reveal(RevealTarget {
                    first: CellCoord { row: 1, col: 3 },
                    last: CellCoord {
                        row: LAST_ROW,
                        col: 3,
                    },
                    focus: None,
                }),
                pane,
            )
            .unwrap();
        assert_eq!(
            full_column.reveal,
            RevealOutcome::Skipped(SkipReason::FullColumn)
        );
    }

    #[test]
    fn sync_follows_the_engine_origin_without_revealing() {
        let mut model = model();
        let scope = scope(&model, 0);
        let pane = pane(100, 100);
        let mut controller = NavigationController::default();
        controller.attach(&mut model, scope, pane, None).unwrap();
        model.set_top_left_visible_cell(5, 1).unwrap();
        let update = controller.sync(&model, scope, pane).unwrap();
        assert_eq!(update.position.first_cell.row, 5);
        assert_eq!(update.position.offset_y, 0);
        assert_eq!(update.reveal, RevealOutcome::NotRequested);
    }

    #[test]
    fn attach_restores_the_saved_view_and_engine_origin() {
        let mut model = model();
        let first = scope(&model, 0);
        let second = scope(&model, 1);
        let pane = pane(100, 100);
        let mut controller = NavigationController::default();
        controller.activate(first);
        controller.attach(&mut model, first, pane, None).unwrap();
        controller
            .command(
                &mut model,
                first,
                GridCommand::Scroll { dx: 0.0, dy: 180.0 },
                pane,
            )
            .unwrap();
        assert_eq!(model.get_selected_view().top_row, 10);

        controller.attach(&mut model, second, pane, None).unwrap();
        controller.activate(second);
        controller
            .command(
                &mut model,
                second,
                GridCommand::Scroll { dx: 0.0, dy: 200.0 },
                pane,
            )
            .unwrap();
        assert_eq!(model.get_selected_view().top_row, 20);

        // The saved position survives the other primary view. Activation
        // restores it and mirrors the engine origin.
        controller.activate(first);
        let restored = controller.attach(&mut model, first, pane, None).unwrap();
        assert_eq!(restored.position.first_cell.row, 10);
        assert!(restored.mirrored);
        assert_eq!(model.get_selected_view().top_row, 10);
    }

    #[test]
    fn command_keeps_the_accepted_state_after_an_engine_failure() {
        let mut model = model();
        let scope = scope(&model, 0);
        let pane = pane(100, 100);
        let mut controller = NavigationController::default();
        controller.activate(scope);
        controller.attach(&mut model, scope, pane, None).unwrap();
        controller.fail_next_engine_write = true;
        let before = controller.view_position(scope).unwrap();
        let result = controller.command(
            &mut model,
            scope,
            GridCommand::Scroll { dx: 0.0, dy: 80.0 },
            pane,
        );
        assert!(matches!(result, Err(GridError::Engine(_))));
        assert_eq!(controller.view_position(scope), Some(before));
        assert_eq!(model.get_selected_view().top_row, 1);
    }

    #[test]
    fn dispatch_reports_selection_when_the_reveal_write_fails() {
        use crate::{DispatchOutcome, GridInput};

        let mut model = model();
        let identity = scope(&model, 0);
        let pane = pane(100, 100);
        let mut controller = NavigationController::default();
        controller.activate(identity);
        controller.attach(&mut model, identity, pane, None).unwrap();
        controller.fail_next_engine_write = true;

        let cell = CellCoord { row: 30, col: 1 };
        let input = GridInput::Command(GridCommand::Select {
            anchor: cell,
            focus: cell,
            reveal: SelectionReveal::RevealFocus,
        });
        let DispatchOutcome::Handled(update) =
            controller.dispatch_default(&mut model, identity, pane, input)
        else {
            panic!("expected a grid command result");
        };
        assert!(matches!(update.result, Err(GridError::Engine(_))));
        assert!(update.selection_changed);
        assert!(!update.viewport_changed);
        assert_eq!(update.view.unwrap().selection.unwrap().active_cell, cell);
        assert_eq!(model.get_selected_view().top_row, 1);
    }
}
