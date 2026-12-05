//! Resolve host input and report the accepted worksheet view.

use crate::{
    GridCommand, GridError, NavigationController, NavigationModifiers, Pane, RevealOutcome,
    SingleSelection, ViewIdentity, scroll::NavigationAccess, view_model::ViewModelExt,
};
use iron_canvas_core::ScrollPosition;
use iron_canvas_core::navigation::{BindingProfile, NavigationKey};
use ironcalc_base::UserModel;
use std::convert::Infallible;

/// A logical key and the modifiers that the host accepts for grid input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyInput<'a> {
    pub key: &'a str,
    pub modifiers: NavigationModifiers,
}

/// Route wheel deltas and resolved pointer targets as grid commands.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GridInput<'a> {
    Key(KeyInput<'a>),
    Command(GridCommand),
}

/// A host can override a default key, add a key, or return its own action.
#[derive(Debug, Clone, PartialEq)]
pub enum KeyBinding<A> {
    UseDefault,
    Grid(GridCommand),
    Host(A),
}

/// The accepted viewport and, for the primary view, its engine selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewSnapshot {
    pub identity: ViewIdentity,
    pub position: ScrollPosition,
    /// The IronCalc active cell and range for the exact primary view
    /// when its sheet is selected.
    pub selection: Option<SingleSelection>,
}

/// A command can change the selection before the engine reports an error.
/// Read `view` and both change flags on success and on error.
#[derive(Debug, Clone, PartialEq)]
pub struct GridUpdate {
    /// The accepted viewport and any available IronCalc selection after the command.
    pub view: Option<ViewSnapshot>,
    /// True when the area data, IronCalc active cell, or IronCalc range changes.
    /// A change to the selection mode alone gives `false`.
    pub selection_changed: bool,
    /// True when the accepted scroll position changes. This includes pixel offsets.
    pub viewport_changed: bool,
    /// The reveal outcome or the command error.
    pub result: Result<RevealOutcome, GridError>,
}

/// The result of resolving host input.
#[derive(Debug, Clone, PartialEq)]
pub enum DispatchOutcome<A> {
    /// Leave the key available to the host.
    Unhandled,
    /// Return a host action for the caller to run.
    Host(A),
    /// The grid used the input. The update can contain a command error.
    Handled(GridUpdate),
}

impl NavigationController {
    /// Read the accepted position for an attached view. Return `None` if
    /// the identity has no attachment.
    ///
    /// The snapshot includes the current IronCalc selection only for the
    /// exact primary view of the selected sheet. Use
    /// [`Self::selection_snapshot`] to read all selected areas.
    /// The host associates each workbook ID with its model and removes
    /// state when the model ends.
    pub fn view_state(
        &self,
        model: &UserModel<'_>,
        identity: ViewIdentity,
    ) -> Option<ViewSnapshot> {
        let position = self.view_position(identity)?;
        let selection = (self.primary == Some(identity)
            && model.selected_sheet_id().ok() == Some(identity.sheet_id))
        .then(|| SingleSelection::read(model));
        Some(ViewSnapshot {
            identity,
            position,
            selection,
        })
    }

    /// Apply grid input synchronously for an attached view. The primary
    /// view owns selection writes. An attached background view can scroll.
    ///
    /// The host handles editor input and composition before dispatch. For a
    /// key input, the host binding can use the shared key map, supply a
    /// command, or return a host action. Run a returned host action after
    /// this call. Use both change flags even when the command reports an error.
    pub fn dispatch<A>(
        &mut self,
        model: &mut UserModel<'_>,
        identity: ViewIdentity,
        pane: Pane,
        input: GridInput<'_>,
        host_binding: impl FnOnce(KeyInput<'_>) -> KeyBinding<A>,
    ) -> DispatchOutcome<A> {
        let command = match input {
            GridInput::Command(command) => command,
            GridInput::Key(key) => match host_binding(key) {
                KeyBinding::Grid(command) => command,
                KeyBinding::Host(action) => return DispatchOutcome::Host(action),
                KeyBinding::UseDefault => {
                    let intent = NavigationKey::from_key(key.key)
                        .and_then(|value| value.classify(key.modifiers, BindingProfile::Basic));
                    let Some(intent) = intent else {
                        return DispatchOutcome::Unhandled;
                    };
                    GridCommand::Navigate(intent)
                }
            },
        };

        let before = self.view_state(model, identity);
        let can_change_selection =
            !matches!(command, GridCommand::Scroll { .. } | GridCommand::Reveal(_));
        let before_areas = can_change_selection
            .then(|| self.selection_snapshot(model, identity))
            .flatten();
        let result = self
            .execute_command(
                model,
                identity,
                command,
                pane,
                NavigationAccess::PrimaryOnly,
            )
            .map(|outcome| outcome.reveal);
        let view = self.view_state(model, identity);
        let after_areas = can_change_selection
            .then(|| self.selection_snapshot(model, identity))
            .flatten();
        let areas_changed = before_areas.as_ref().map(|value| value.areas())
            != after_areas.as_ref().map(|value| value.areas());
        DispatchOutcome::Handled(GridUpdate {
            selection_changed: areas_changed
                || before.and_then(|view| view.selection) != view.and_then(|view| view.selection),
            viewport_changed: before.map(|view| view.position) != view.map(|view| view.position),
            view,
            result,
        })
    }

    /// Apply grid input with the shared key bindings.
    pub fn dispatch_default(
        &mut self,
        model: &mut UserModel<'_>,
        identity: ViewIdentity,
        pane: Pane,
        input: GridInput<'_>,
    ) -> DispatchOutcome<Infallible> {
        self.dispatch(model, identity, pane, input, |_| KeyBinding::UseDefault)
    }
}
