//! Execute commands after the host input resolves to a grid command.

use super::{RevealRequest, ViewState, validate_reveal_target};
use crate::{
    GridCommand, GridError, NavigationController, Outcome, Pane, RevealOutcome, RevealTarget,
    SelectionMode, SelectionReveal, SingleSelection, ViewIdentity,
    areas::{AreaChange, AreaInput},
    selection::SelectionModelExt,
    view_model::ViewModelExt,
};
use iron_canvas_core::{ScrollPosition, navigation::NavigationIntent};
use ironcalc_base::UserModel;

/// Ownership rule for a `Navigate` command on the selected sheet.
pub(crate) enum NavigationAccess {
    PrimaryOnly,
    AttachedView,
}

impl NavigationController {
    /// Apply a classified command and report the viewport result.
    ///
    /// The legacy `Navigate` path accepts any attached view of the selected
    /// sheet. Mode shortcuts act on the primary view. Explicit selection
    /// commands require the primary view.
    ///
    /// Call [`Self::discard_sheet_selections`] after a selection write from
    /// a background view to clear any saved selection for that sheet.
    ///
    /// Use [`Self::dispatch`] for primary-view checks on keyboard navigation
    /// and for selection change reporting.
    pub fn command(
        &mut self,
        model: &mut UserModel<'_>,
        identity: ViewIdentity,
        command: GridCommand,
        pane: Pane,
    ) -> Result<Outcome, GridError> {
        self.execute_command(
            model,
            identity,
            command,
            pane,
            NavigationAccess::AttachedView,
        )
    }

    pub(crate) fn execute_command(
        &mut self,
        model: &mut UserModel<'_>,
        identity: ViewIdentity,
        command: GridCommand,
        pane: Pane,
        navigation_access: NavigationAccess,
    ) -> Result<Outcome, GridError> {
        let state = if matches!(command, GridCommand::Scroll { .. }) {
            self.views
                .get(&identity)
                .copied()
                .ok_or(GridError::UnknownView(identity))?
        } else {
            self.validated_state(model, identity)?
        };
        let requires_primary = match command {
            GridCommand::Navigate(NavigationIntent::Cancel) => false,
            GridCommand::Navigate(_) => matches!(navigation_access, NavigationAccess::PrimaryOnly),
            GridCommand::Select { .. }
            | GridCommand::SelectRange { .. }
            | GridCommand::AddArea { .. }
            | GridCommand::ExtendArea { .. }
            | GridCommand::ToggleSelectionMode(_) => true,
            GridCommand::Scroll { .. } | GridCommand::Reveal(_) => false,
        };
        if requires_primary && self.primary != Some(identity) {
            return Err(GridError::ReadOnlyView);
        }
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
            return Ok(state.unchanged());
        }
        if matches!(command, GridCommand::Navigate(NavigationIntent::Page(_))) && pane.height <= 0 {
            return Ok(state.unchanged());
        }
        match command {
            GridCommand::ToggleSelectionMode(_) => unreachable!("handled before reading axes"),
            GridCommand::AddArea { anchor, focus } => {
                self.apply_pointer_area(model, identity, state, AreaInput::Add { anchor, focus })
            }
            GridCommand::ExtendArea { focus } => {
                self.apply_pointer_area(model, identity, state, AreaInput::Extend { focus })
            }
            GridCommand::Scroll { dx, dy } => {
                let (_, axes) = model.worksheet_axes(identity.sheet_id)?;
                self.scroll_pixels(model, identity, dx, dy, &axes, pane)
            }
            GridCommand::Navigate(mut intent) => {
                let (sheet, axes) = model.worksheet_axes(identity.sheet_id)?;
                if self.primary == Some(identity) {
                    self.forget_stale_selection(model, identity);
                    intent = self.resolve_extension_intent(identity, intent);
                    if let Some(change) = self.plan_keyboard_area(model, identity, intent, &axes)? {
                        let mut position = state.position;
                        let reveal = if let AreaChange::Project {
                            reveal: Some(request),
                            ..
                        } = &change
                        {
                            self.reveal_target(model, sheet, &mut position, request, &axes, pane)?
                        } else {
                            RevealOutcome::NotRequested
                        };
                        return self
                            .apply_area_change(model, identity, state, change, position, reveal);
                    }
                }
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
                    self.remember_single_selection(model, identity, GridCommand::Navigate(intent));
                    let mut position = Self::reconcile(model, state.position, &axes, pane);
                    let reveal = match target {
                        Some(target) => self.reveal_target(
                            model,
                            sheet,
                            &mut position,
                            &RevealRequest::Target(target),
                            &axes,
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
                // A selection write uses cell coordinates. Read axis sizes
                // only when the command also asks to move the viewport.
                let reveal_axes = match reveal {
                    SelectionReveal::PreserveViewport => None,
                    SelectionReveal::RevealFocus => Some(model.worksheet_axes(identity.sheet_id)?),
                };
                self.forget_stale_selection(model, identity);
                let mut position = state.position;
                let reveal = if let Some((sheet, axes)) = reveal_axes {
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
                        &axes,
                        pane,
                    )?
                } else {
                    RevealOutcome::NotRequested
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
                let (sheet, axes) = model.worksheet_axes(identity.sheet_id)?;
                if self.primary == Some(identity) {
                    self.forget_stale_selection(model, identity);
                }
                validate_reveal_target(&target)?;
                let mut position = state.position;
                let reveal = self.reveal_target(
                    model,
                    sheet,
                    &mut position,
                    &RevealRequest::Target(target),
                    &axes,
                    pane,
                )?;
                self.commit(model, identity, state, position, reveal)
            }
        }
    }

    fn apply_pointer_area(
        &mut self,
        model: &mut UserModel<'_>,
        identity: ViewIdentity,
        state: ViewState,
        input: AreaInput<'_>,
    ) -> Result<Outcome, GridError> {
        self.forget_stale_selection(model, identity);
        let change = self.plan_area(model, identity, input)?;
        self.apply_area_change(
            model,
            identity,
            state,
            change,
            state.position,
            RevealOutcome::NotRequested,
        )
    }

    fn apply_area_change(
        &mut self,
        model: &mut UserModel<'_>,
        identity: ViewIdentity,
        state: ViewState,
        change: AreaChange,
        position: ScrollPosition,
        reveal: RevealOutcome,
    ) -> Result<Outcome, GridError> {
        let areas = match change {
            AreaChange::StateOnly(areas) => {
                self.selections.insert(identity, areas);
                return Ok(state.unchanged());
            }
            AreaChange::Project { areas, .. } => areas,
        };
        let snapshot = &areas.snapshot;
        model
            .project_selection(SingleSelection {
                active_cell: snapshot.active_cell(),
                range: snapshot.active_target().range(),
            })
            .map_err(GridError::Navigation)?;
        self.selections.insert(identity, areas);
        self.commit(model, identity, state, position, reveal)
    }
}
