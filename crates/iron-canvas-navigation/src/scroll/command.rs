//! Execute commands after the host input resolves to a grid command.

use super::{RevealRequest, validate_reveal_target};
use crate::{
    GridCommand, GridError, NavigationController, Outcome, Pane, RevealOutcome, RevealTarget,
    SelectionMode, SelectionReveal, SingleSelection, ViewIdentity, selection::SelectionModelExt,
    view_model::ViewModelExt,
};
use iron_canvas_core::navigation::NavigationIntent;
use ironcalc_base::UserModel;

impl NavigationController {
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
        let (sheet, current) = model.worksheet_axes(identity.sheet_id)?;
        let axes = &current;
        if self.primary == Some(identity) && !matches!(command, GridCommand::Scroll { .. }) {
            self.forget_stale_selection(model, identity);
            if let GridCommand::Navigate(intent) = &mut command {
                *intent = self.resolve_extension_intent(identity, *intent);
            }
            if let Some(change) = self.plan_areas(model, identity, command, axes)? {
                let mut position = state.position;
                let reveal = if let Some(request) = &change.reveal {
                    self.reveal_target(model, sheet, &mut position, request, axes, pane)?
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
                    let target = if let NavigationIntent::ExtendStep(direction) = intent {
                        // Exact-focus extension already ran through the area
                        // plan. For engine extension, use the engine origin.
                        // A merge can change the public range without moving
                        // the focus to a corner of that range.
                        model
                            .extend_selection_in_pane(direction, pane)
                            .map_err(GridError::Navigation)?;
                        None
                    } else {
                        Some(
                            self.apply(model, intent, pane.height)
                                .map_err(GridError::Navigation)?
                                .target,
                        )
                    };
                    self.remember_single_selection(model, identity, command);
                    let mut position = self.reconcile(model, state.position, axes, pane);
                    let reveal = match target {
                        Some(target) => self.reveal_target(
                            model,
                            sheet,
                            &mut position,
                            &RevealRequest::Target(target),
                            axes,
                            pane,
                        )?,
                        None if position != state.position => RevealOutcome::Moved,
                        None => RevealOutcome::NotRequested,
                    };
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
                        self.reveal_target(
                            model,
                            sheet,
                            &mut position,
                            &RevealRequest::Target(target),
                            axes,
                            pane,
                        )?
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
                let reveal = self.reveal_target(
                    model,
                    sheet,
                    &mut position,
                    &RevealRequest::Target(target),
                    axes,
                    pane,
                )?;
                self.commit(model, identity, state, position, reveal)
            }
        }
    }
}
