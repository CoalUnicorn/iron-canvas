use iron_canvas_core::{CellCoord, scene_geometry::GridRange};
use iron_canvas_navigation::{
    DispatchOutcome, GridCommand, GridError, GridInput, GridUpdate, KeyBinding, KeyInput,
    NavigationController, NavigationModifiers, Pane, RevealOutcome, SelectionReveal, SheetId,
    SingleSelection, ViewIdentity,
};
use ironcalc_base::UserModel;

const PANE: Pane = Pane {
    width: 160,
    height: 100,
    frozen_rows: 0,
    frozen_columns: 0,
};

fn view_identity(model: &UserModel<'_>) -> ViewIdentity {
    let sheet = model.get_selected_sheet();
    let worksheet = model.get_model().workbook.worksheet(sheet).unwrap();
    ViewIdentity {
        workbook_id: 1,
        view_id: 1,
        sheet_id: SheetId::new(worksheet.sheet_id),
    }
}

fn setup() -> (UserModel<'static>, NavigationController, ViewIdentity) {
    let mut model = UserModel::new_empty("dispatch", "en", "UTC", "en").unwrap();
    let identity = view_identity(&model);
    let mut controller = NavigationController::default();
    controller.activate(identity);
    controller.attach(&mut model, identity, PANE, None).unwrap();
    (model, controller, identity)
}

fn key(key: &str) -> GridInput<'_> {
    GridInput::Key(KeyInput {
        key,
        modifiers: NavigationModifiers::default(),
    })
}

fn handled<A>(outcome: DispatchOutcome<A>) -> GridUpdate {
    let DispatchOutcome::Handled(update) = outcome else {
        panic!("expected a grid command result");
    };
    update
}

#[test]
fn host_binding_overrides_a_default_key_with_a_grid_command() {
    let (mut model, mut controller, identity) = setup();
    let target = CellCoord { row: 4, col: 2 };
    let update =
        handled(
            controller.dispatch(&mut model, identity, PANE, key("ArrowDown"), |key| {
                assert_eq!(key.key, "ArrowDown");
                KeyBinding::<()>::Grid(GridCommand::Select {
                    anchor: target,
                    focus: target,
                    reveal: SelectionReveal::PreserveViewport,
                })
            }),
        );
    assert_eq!(update.result, Ok(RevealOutcome::NotRequested));
    assert_eq!(update.view.unwrap().selection.unwrap().active_cell, target);
}

#[test]
fn host_action_returns_without_a_model_change() {
    let (mut model, mut controller, identity) = setup();
    let before = controller.view_state(&model, identity);
    let outcome = controller.dispatch(&mut model, identity, PANE, key("ArrowDown"), |_| {
        KeyBinding::Host("host action")
    });
    assert_eq!(outcome, DispatchOutcome::Host("host action"));
    assert_eq!(controller.view_state(&model, identity), before);
}

#[test]
fn default_keys_move_the_selection_and_unknown_keys_stay_unhandled() {
    let (mut model, mut controller, identity) = setup();
    let update = handled(controller.dispatch_default(&mut model, identity, PANE, key("ArrowDown")));
    assert_eq!(update.result, Ok(RevealOutcome::AlreadyVisible));
    assert!(update.selection_changed);
    assert!(!update.viewport_changed);
    assert_eq!(model.get_selected_cell(), (0, 2, 1));
    assert_eq!(
        controller.dispatch_default(&mut model, identity, PANE, key("F12")),
        DispatchOutcome::Unhandled,
    );
}

#[test]
fn a_bound_key_stays_handled_at_the_movement_limit() {
    let (mut model, mut controller, identity) = setup();
    let update = handled(controller.dispatch_default(&mut model, identity, PANE, key("ArrowUp")));
    assert!(update.result.is_ok());
    assert!(!update.selection_changed);
    assert!(!update.viewport_changed);
}

#[test]
fn wheel_and_escape_leave_the_selection_in_place() {
    let (mut model, mut controller, identity) = setup();
    let update = handled(controller.dispatch_default(
        &mut model,
        identity,
        PANE,
        GridInput::Command(GridCommand::Scroll { dx: 0.0, dy: 210.0 }),
    ));
    assert!(update.viewport_changed);
    assert!(!update.selection_changed);

    let escape = handled(controller.dispatch_default(&mut model, identity, PANE, key("Escape")));
    assert_eq!(escape.view, update.view);
    assert_eq!(escape.result, Ok(RevealOutcome::NotRequested));
    assert!(!escape.viewport_changed);
}

#[test]
fn pointer_selection_does_not_reveal_until_the_command_requests_it() {
    let (mut model, mut controller, identity) = setup();
    let anchor = CellCoord { row: 20, col: 2 };
    let focus = CellCoord { row: 24, col: 2 };
    let select = |reveal| {
        GridInput::Command(GridCommand::Select {
            anchor,
            focus,
            reveal,
        })
    };
    let update = handled(controller.dispatch_default(
        &mut model,
        identity,
        PANE,
        select(SelectionReveal::PreserveViewport),
    ));
    assert!(update.selection_changed);
    assert!(!update.viewport_changed);
    assert_eq!(
        update.view.unwrap().selection,
        Some(SingleSelection {
            active_cell: anchor,
            range: GridRange {
                first: anchor,
                last: focus
            },
        }),
    );

    let update = handled(controller.dispatch_default(
        &mut model,
        identity,
        PANE,
        select(SelectionReveal::RevealFocus),
    ));
    assert_eq!(update.result, Ok(RevealOutcome::Moved));
    assert!(!update.selection_changed);
    assert!(update.viewport_changed);
}

#[test]
fn header_selection_keeps_the_active_cell_inside_the_full_range() {
    let (mut model, mut controller, identity) = setup();
    let active = CellCoord { row: 6, col: 3 };
    let range = GridRange {
        first: CellCoord { row: 1, col: 2 },
        last: CellCoord {
            row: iron_canvas_ironcalc::LAST_ROW,
            col: 3,
        },
    };
    let update = handled(controller.dispatch_default(
        &mut model,
        identity,
        PANE,
        GridInput::Command(GridCommand::SelectRange {
            active,
            range,
            reveal: SelectionReveal::PreserveViewport,
        }),
    ));
    assert_eq!(update.result, Ok(RevealOutcome::NotRequested));
    assert_eq!(
        update.view.unwrap().selection,
        Some(SingleSelection {
            active_cell: active,
            range
        })
    );
    assert!(!update.viewport_changed);
}

#[test]
fn reveal_restores_the_engine_origin_when_the_pixels_stay_in_place() {
    let (mut model, mut controller, identity) = setup();
    model.set_top_left_visible_cell(4, 2).unwrap();
    let input = GridInput::Command(GridCommand::Navigate(
        iron_canvas_core::navigation::NavigationIntent::SheetStart,
    ));
    let update = handled(controller.dispatch_default(&mut model, identity, PANE, input));
    assert!(update.result.is_ok());
    assert!(!update.viewport_changed);
    let view = model.get_selected_view();
    assert_eq!((view.top_row, view.left_column), (1, 1));
}

#[test]
fn shift_can_contract_a_pointer_selection_across_a_merge() {
    let (mut model, mut controller, identity) = setup();
    model
        .merge_cells(&ironcalc_base::expressions::types::Area {
            sheet: 0,
            row: 1,
            column: 2,
            width: 2,
            height: 1,
        })
        .unwrap();
    let anchor = CellCoord { row: 1, col: 1 };
    let focus = CellCoord { row: 1, col: 3 };
    let select = handled(controller.dispatch_default(
        &mut model,
        identity,
        PANE,
        GridInput::Command(GridCommand::Select {
            anchor,
            focus,
            reveal: SelectionReveal::PreserveViewport,
        }),
    ));
    assert!(select.result.is_ok());

    let extend = GridInput::Key(KeyInput {
        key: "ArrowLeft",
        modifiers: NavigationModifiers {
            shift: true,
            ..NavigationModifiers::default()
        },
    });
    let update = handled(controller.dispatch_default(&mut model, identity, PANE, extend));
    assert!(update.result.is_ok());
    assert_eq!(
        update.view.unwrap().selection,
        Some(SingleSelection {
            active_cell: anchor,
            range: GridRange {
                first: anchor,
                last: anchor
            },
        }),
    );
}

#[test]
fn page_movement_uses_the_current_pane_and_restores_the_host_height() {
    let (mut small_model, mut small, identity) = setup();
    let (mut large_model, mut large, _) = setup();
    small_model.set_window_height(35.0);
    large_model.set_window_height(35.0);
    let small_update =
        handled(small.dispatch_default(&mut small_model, identity, PANE, key("PageDown")));
    let large_update = handled(large.dispatch_default(
        &mut large_model,
        identity,
        Pane {
            height: 300,
            ..PANE
        },
        key("PageDown"),
    ));
    assert!(small_update.result.is_ok() && large_update.result.is_ok());
    assert!(small_model.get_selected_cell().1 < large_model.get_selected_cell().1);
    assert_eq!(small_model.get_window_height().unwrap(), 35);
    assert_eq!(large_model.get_window_height().unwrap(), 35);
}

#[test]
fn background_view_on_the_same_sheet_can_scroll_but_cannot_edit_selection() {
    let (mut model, mut controller, primary) = setup();
    let background = ViewIdentity {
        view_id: 2,
        ..primary
    };
    controller
        .attach(&mut model, background, PANE, None)
        .unwrap();

    let update =
        handled(controller.dispatch_default(&mut model, background, PANE, key("ArrowDown")));
    assert_eq!(update.result, Err(GridError::ReadOnlyView));
    assert!(!update.selection_changed);
    let scroll = handled(controller.dispatch_default(
        &mut model,
        background,
        PANE,
        GridInput::Command(GridCommand::Scroll { dx: 0.0, dy: 40.0 }),
    ));
    assert!(scroll.viewport_changed);
    assert!(scroll.view.unwrap().selection.is_none());
    assert_eq!(model.get_selected_cell(), (0, 1, 1));
    assert_eq!(model.get_selected_view().top_row, 1);
}

#[test]
fn removed_sheet_requires_activation_after_its_id_is_reused() {
    let (mut model, mut controller, _) = setup();
    model.new_sheet().unwrap();
    let identity = view_identity(&model);
    controller.activate(identity);
    controller.attach(&mut model, identity, PANE, None).unwrap();
    model.delete_sheet(model.get_selected_sheet()).unwrap();
    controller.remove_sheet(identity.workbook_id, identity.sheet_id);
    assert!(controller.view_state(&model, identity).is_none());

    model.new_sheet().unwrap();
    assert_eq!(view_identity(&model), identity);
    controller.attach(&mut model, identity, PANE, None).unwrap();
    let update = handled(controller.dispatch_default(&mut model, identity, PANE, key("ArrowDown")));
    assert_eq!(update.result, Err(GridError::ReadOnlyView));
    assert!(update.view.unwrap().selection.is_none());
}
