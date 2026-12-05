use iron_canvas_core::{CellCoord, ScrollPosition, scene_geometry::GridRange};
use iron_canvas_navigation::{
    DispatchOutcome, GridCommand, GridError, GridInput, GridUpdate, KeyBinding, KeyInput,
    NavigationController, NavigationError, NavigationModifiers, Pane, RevealOutcome, RevealTarget,
    SelectionMode, SelectionReveal, SheetId, SingleSelection, ViewIdentity,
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
fn extending_full_rows_and_columns_reveals_only_the_moving_axis() {
    use iron_canvas_ironcalc::{LAST_COLUMN, LAST_ROW};

    let cell = |row, col| CellCoord { row, col };
    let cases = [
        (
            GridRange {
                first: cell(5, 1),
                last: cell(5, LAST_COLUMN),
            },
            "ArrowDown",
            [cell(6, LAST_COLUMN), cell(7, LAST_COLUMN)],
            ScrollPosition {
                first_cell: cell(3, 3),
                offset_x: 5,
                offset_y: 0,
            },
        ),
        (
            GridRange {
                first: cell(1, 9),
                last: cell(LAST_ROW, 9),
            },
            "ArrowRight",
            [cell(LAST_ROW, 10), cell(LAST_ROW, 11)],
            ScrollPosition {
                first_cell: cell(2, 4),
                offset_x: 0,
                offset_y: 3,
            },
        ),
    ];
    let initial = ScrollPosition {
        first_cell: cell(2, 3),
        offset_x: 5,
        offset_y: 3,
    };

    for (range, direction, [visible, clipped], revealed) in cases {
        let (mut model, mut controller, identity) = setup();
        model.set_rows_height(0, 1, 32, 20.0).unwrap();
        model.set_columns_width(0, 1, 32, 20.0).unwrap();
        let mut input =
            |input| handled(controller.dispatch_default(&mut model, identity, PANE, input));
        let scroll = input(GridInput::Command(GridCommand::Scroll {
            dx: 45.0,
            dy: 23.0,
        }));
        assert_eq!(scroll.view.unwrap().position, initial);
        input(GridInput::Command(GridCommand::SelectRange {
            active: range.first,
            range,
            reveal: SelectionReveal::PreserveViewport,
        }))
        .result
        .unwrap();

        // The first extension fits in the pane. The second needs to scroll.
        for (last, position, outcome) in [
            (visible, initial, RevealOutcome::AlreadyVisible),
            (clipped, revealed, RevealOutcome::Moved),
        ] {
            let update = input(GridInput::Key(KeyInput {
                key: direction,
                modifiers: NavigationModifiers {
                    shift: true,
                    ..NavigationModifiers::default()
                },
            }));
            assert_eq!(update.result, Ok(outcome), "{direction} to {last:?}");
            assert!(update.selection_changed);
            assert_eq!(update.viewport_changed, position != initial);
            let view = update.view.unwrap();
            assert_eq!(view.position, position);
            assert_eq!(
                view.selection,
                Some(SingleSelection {
                    active_cell: range.first,
                    range: GridRange {
                        first: range.first,
                        last,
                    },
                }),
            );
        }
        let engine = model.get_selected_view();
        assert_eq!(engine.top_row, revealed.first_cell.row);
        assert_eq!(engine.left_column, revealed.first_cell.col);
    }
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
fn reveal_keeps_the_visible_frozen_part_of_a_merge() {
    use ironcalc_base::expressions::types::Area;

    for (anchor, width, height, pane) in [
        (
            CellCoord { row: 2, col: 5 },
            1,
            2,
            Pane {
                frozen_rows: 2,
                ..PANE
            },
        ),
        (
            CellCoord { row: 20, col: 2 },
            2,
            1,
            Pane {
                frozen_columns: 2,
                ..PANE
            },
        ),
    ] {
        let (mut model, mut controller, identity) = setup();
        model
            .merge_cells(&Area {
                sheet: 0,
                row: anchor.row,
                column: anchor.col,
                width,
                height,
            })
            .unwrap();
        let hidden_cell = if pane.frozen_rows != 0 {
            model.set_frozen_rows_count(0, pane.frozen_rows).unwrap();
            model.set_rows_hidden(0, 3, 3, true).unwrap();
            CellCoord { row: 3, col: 6 }
        } else {
            model
                .set_frozen_columns_count(0, pane.frozen_columns)
                .unwrap();
            model.set_columns_hidden(0, 3, 3, true).unwrap();
            CellCoord { row: 21, col: 3 }
        };
        let before = controller
            .attach_primary(&mut model, identity, pane)
            .unwrap()
            .position;
        let reveal = |cell| {
            GridInput::Command(GridCommand::Reveal(RevealTarget {
                first: cell,
                last: cell,
                focus: None,
            }))
        };

        let update =
            handled(controller.dispatch_default(&mut model, identity, pane, reveal(anchor)));
        assert_eq!(update.result, Ok(RevealOutcome::Moved));
        assert!(!update.selection_changed);
        let after = update.view.unwrap().position;
        if pane.frozen_rows != 0 {
            assert_eq!(after.first_cell.row, before.first_cell.row);
            assert_eq!(after.offset_y, before.offset_y);
            assert!(after.first_cell.col > before.first_cell.col);
        } else {
            assert_eq!(after.first_cell.col, before.first_cell.col);
            assert_eq!(after.offset_x, before.offset_x);
            assert!(after.first_cell.row > before.first_cell.row);
        }

        let select = handled(controller.dispatch_default(
            &mut model,
            identity,
            pane,
            GridInput::Command(GridCommand::Select {
                anchor,
                focus: anchor,
                reveal: SelectionReveal::RevealFocus,
            }),
        ));
        assert_eq!(select.result, Ok(RevealOutcome::AlreadyVisible));
        assert_eq!(select.view.unwrap().selection.unwrap().active_cell, anchor);
        assert!(!select.viewport_changed);

        let hidden =
            handled(controller.dispatch_default(&mut model, identity, pane, reveal(hidden_cell)));
        assert_eq!(hidden.result, Err(GridError::NotVisible));
        assert_eq!(hidden.view, select.view);
    }
}

#[test]
fn reveal_normalizes_the_offset_after_a_row_height_change() {
    let (mut model, mut controller, identity) = setup();
    let pane = Pane { width: 220, ..PANE };
    let scroll = handled(controller.dispatch_default(
        &mut model,
        identity,
        pane,
        GridInput::Command(GridCommand::Scroll { dx: 13.0, dy: 20.0 }),
    ));
    assert_eq!(
        scroll.view.unwrap().position,
        ScrollPosition {
            first_cell: CellCoord { row: 1, col: 1 },
            offset_x: 13,
            offset_y: 20,
        }
    );

    model.set_rows_height(0, 1, 1, 5.0).unwrap();
    let target = CellCoord { row: 3, col: 2 };
    let reveal = GridInput::Command(GridCommand::Reveal(RevealTarget {
        first: target,
        last: target,
        focus: None,
    }));
    let update = handled(controller.dispatch_default(&mut model, identity, pane, reveal));

    assert_eq!(update.result, Ok(RevealOutcome::Moved));
    assert!(update.viewport_changed);
    assert!(!update.selection_changed);
    assert_eq!(
        update.view.unwrap().position,
        ScrollPosition {
            first_cell: CellCoord { row: 2, col: 1 },
            offset_x: 13,
            offset_y: 15,
        }
    );
    assert_eq!(model.get_selected_view().top_row, 2);

    let repeated = handled(controller.dispatch_default(&mut model, identity, pane, reveal));
    assert_eq!(repeated.result, Ok(RevealOutcome::AlreadyVisible));
    assert!(!repeated.viewport_changed);
    assert_eq!(repeated.view, update.view);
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
fn dispatch_requires_primary_selection_and_legacy_navigation_allows_a_background_view() {
    use iron_canvas_core::navigation::{Direction, NavigationIntent};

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
    assert!(controller.selection_snapshot(&model, background).is_none());
    assert_eq!(model.get_selected_cell(), (0, 1, 1));
    assert_eq!(model.get_selected_view().top_row, 1);

    let cell = CellCoord { row: 2, col: 1 };
    let selection = GridCommand::Select {
        anchor: cell,
        focus: cell,
        reveal: SelectionReveal::PreserveViewport,
    };
    assert_eq!(
        controller.command(&mut model, background, selection, PANE),
        Err(GridError::ReadOnlyView)
    );

    let navigation = GridCommand::Navigate(NavigationIntent::Step(Direction::Down));
    controller
        .command(&mut model, background, navigation, PANE)
        .unwrap();
    assert_eq!(model.get_selected_cell(), (0, 2, 1));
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

#[test]
fn add_and_extend_keep_earlier_areas_across_scroll_and_sheet_switch() {
    let (mut model, mut controller, identity) = setup();
    let cell = |row, col| CellCoord { row, col };
    let command = |controller: &mut NavigationController, model: &mut UserModel<'_>, command| {
        handled(controller.dispatch_default(model, identity, PANE, GridInput::Command(command)))
    };

    command(
        &mut controller,
        &mut model,
        GridCommand::Select {
            anchor: cell(2, 2),
            focus: cell(4, 3),
            reveal: SelectionReveal::PreserveViewport,
        },
    )
    .result
    .unwrap();
    let first = controller
        .selection_snapshot(&model, identity)
        .unwrap()
        .areas()[0];

    let wheel = command(
        &mut controller,
        &mut model,
        GridCommand::Scroll {
            dx: 0.0,
            dy: 2_003.0,
        },
    );
    assert!(wheel.viewport_changed);
    assert!(!wheel.selection_changed);
    let position = wheel.view.unwrap().position;

    let add = command(
        &mut controller,
        &mut model,
        GridCommand::AddArea {
            anchor: cell(100, 6),
            focus: cell(103, 7),
        },
    );
    assert_eq!(add.result, Ok(RevealOutcome::NotRequested));
    assert!(!add.viewport_changed);
    assert!(add.selection_changed);
    let extend = command(
        &mut controller,
        &mut model,
        GridCommand::ExtendArea {
            focus: cell(104, 8),
        },
    );
    assert!(extend.selection_changed);
    assert!(!extend.viewport_changed);
    let saved = controller.selection_snapshot(&model, identity).unwrap();
    assert_eq!(saved.areas().len(), 2);
    assert_eq!(saved.areas()[0], first);
    assert_eq!(saved.active_cell(), cell(100, 6));
    assert_eq!(saved.active_target().focus(), cell(104, 8));
    assert_eq!(
        extend.view.unwrap().selection.unwrap().range,
        saved.active_target().range()
    );

    model.new_sheet().unwrap();
    let other = view_identity(&model);
    assert!(controller.view_state(&model, other).is_none());
    let before_attach = controller.selection_snapshot(&model, other).unwrap();
    assert_eq!(before_attach.areas().len(), 1);
    controller.attach_primary(&mut model, other, PANE).unwrap();
    assert_eq!(
        controller.selection_snapshot(&model, other),
        Some(before_attach)
    );
    model.set_selected_sheet(0).unwrap();
    controller
        .attach_primary(&mut model, identity, PANE)
        .unwrap();
    assert_eq!(controller.selection_snapshot(&model, identity), Some(saved));
    assert_eq!(controller.view_position(identity), Some(position));
}

#[test]
fn external_selection_write_clears_saved_areas_for_the_affected_sheet() {
    let (mut model, mut controller, first) = setup();
    let second = ViewIdentity {
        view_id: 2,
        ..first
    };
    model.new_sheet().unwrap();
    let other_sheet = view_identity(&model);
    let active = CellCoord { row: 2, col: 2 };
    let views = [(0, first), (0, second), (1, other_sheet)];
    let positions = views.map(|(sheet, identity)| {
        model.set_selected_sheet(sheet).unwrap();
        controller
            .attach_primary(&mut model, identity, PANE)
            .unwrap();
        let start = CellCoord { row: 1, col: 1 };
        for command in [
            GridCommand::Select {
                anchor: start,
                focus: start,
                reveal: SelectionReveal::PreserveViewport,
            },
            GridCommand::AddArea {
                anchor: active,
                focus: active,
            },
            GridCommand::ToggleSelectionMode(SelectionMode::Add),
            GridCommand::Scroll {
                dx: 17.0,
                dy: 121.0,
            },
        ] {
            let update = handled(controller.dispatch_default(
                &mut model,
                identity,
                PANE,
                GridInput::Command(command),
            ));
            assert!(update.result.is_ok(), "{command:?}");
        }
        let saved = controller.selection_snapshot(&model, identity).unwrap();
        assert_eq!(saved.areas().len(), 2);
        assert_eq!(saved.mode(), SelectionMode::Add);
        controller.view_position(identity).unwrap()
    });
    let saved_other = controller.selection_snapshot(&model, other_sheet).unwrap();

    model.set_selected_sheet(0).unwrap();
    controller.attach_primary(&mut model, first, PANE).unwrap();
    let saved = controller.selection_snapshot(&model, first).unwrap();
    assert_eq!(saved.areas().len(), 2);
    let projection = controller.view_state(&model, first).unwrap().selection;

    // The second write restores the visible projection, so an equality check
    // cannot tell that the host replaced the selection.
    model.set_selected_cell(3, 3).unwrap();
    model.set_selected_cell(active.row, active.col).unwrap();
    assert_eq!(
        controller.view_state(&model, first).unwrap().selection,
        projection
    );
    controller.discard_sheet_selections(first.workbook_id, first.sheet_id);

    for ((sheet, identity), position) in views.into_iter().zip(positions) {
        model.set_selected_sheet(sheet).unwrap();
        controller
            .attach_primary(&mut model, identity, PANE)
            .unwrap();
        assert_eq!(controller.view_position(identity), Some(position));
        let selection = controller.selection_snapshot(&model, identity).unwrap();
        if identity == other_sheet {
            assert_eq!(selection, saved_other);
        } else {
            assert_eq!(selection.areas().len(), 1);
            assert_eq!(selection.active_cell(), active);
            assert_eq!(selection.mode(), SelectionMode::Normal);
        }
    }
}

#[test]
fn keyboard_modes_move_the_active_area_and_escape_keeps_the_view() {
    let (mut model, mut controller, identity) = setup();
    let input = |controller: &mut NavigationController, model: &mut UserModel<'_>, input| {
        let update = handled(controller.dispatch_default(model, identity, PANE, input));
        assert!(update.result.is_ok(), "{:?}", update.result);
        update
    };
    let shifted = |key| {
        GridInput::Key(KeyInput {
            key,
            modifiers: NavigationModifiers {
                shift: true,
                ..NavigationModifiers::default()
            },
        })
    };

    let mode = input(&mut controller, &mut model, shifted("F8"));
    assert!(!mode.selection_changed);
    for key_name in ["ArrowDown", "ArrowRight"] {
        assert!(input(&mut controller, &mut model, key(key_name)).selection_changed);
    }
    let add = controller.selection_snapshot(&model, identity).unwrap();
    assert_eq!(add.mode(), SelectionMode::Add);
    assert_eq!(add.areas().len(), 2);
    assert_eq!(add.active_cell(), CellCoord { row: 2, col: 2 });

    input(&mut controller, &mut model, shifted("ArrowRight"));
    input(&mut controller, &mut model, key("F8"));
    input(&mut controller, &mut model, key("ArrowDown"));
    let extend = controller.selection_snapshot(&model, identity).unwrap();
    assert_eq!(extend.mode(), SelectionMode::Extend);
    assert_eq!(extend.areas()[0], add.areas()[0]);
    assert_eq!(extend.active_area(), add.active_area());
    assert_eq!(extend.active_cell(), add.active_cell());
    assert_eq!(extend.active_target().focus(), CellCoord { row: 3, col: 3 });

    input(
        &mut controller,
        &mut model,
        GridInput::Command(GridCommand::Scroll { dx: 4.0, dy: 319.0 }),
    );
    let escaped = input(&mut controller, &mut model, key("Escape"));
    assert!(!escaped.viewport_changed);
    assert!(!escaped.selection_changed);
    let normal = controller.selection_snapshot(&model, identity).unwrap();
    assert_eq!(normal.mode(), SelectionMode::Normal);
    assert_eq!(normal.areas(), extend.areas());
    input(&mut controller, &mut model, key("ArrowRight"));
    assert_eq!(
        controller
            .selection_snapshot(&model, identity)
            .unwrap()
            .areas()
            .len(),
        1
    );
}

#[test]
fn mode_commands_leave_the_selection_and_view_in_place_when_axes_fail() {
    let (mut model, mut controller, identity) = setup();
    let input = |controller: &mut NavigationController, model: &mut UserModel<'_>, input| {
        handled(controller.dispatch_default(model, identity, PANE, input))
    };
    let f8 = input(&mut controller, &mut model, key("F8"));
    assert_eq!(f8.result, Ok(RevealOutcome::NotRequested));
    let before = controller.selection_snapshot(&model, identity).unwrap();
    assert_eq!(before.mode(), SelectionMode::Extend);

    model.set_rows_height(0, 1, 1, f64::NAN).unwrap();
    let add = GridInput::Key(KeyInput {
        key: "F8",
        modifiers: NavigationModifiers {
            shift: true,
            ..NavigationModifiers::default()
        },
    });
    for (command, mode) in [
        (key("Escape"), SelectionMode::Normal),
        (key("F8"), SelectionMode::Extend),
        (key("F8"), SelectionMode::Normal),
        (add, SelectionMode::Add),
        (
            GridInput::Command(GridCommand::ToggleSelectionMode(SelectionMode::Normal)),
            SelectionMode::Normal,
        ),
    ] {
        let update = input(&mut controller, &mut model, command);
        assert_eq!(update.result, Ok(RevealOutcome::NotRequested));
        assert!(!update.selection_changed);
        assert!(!update.viewport_changed);
        assert_eq!(update.view, f8.view);
        let selection = controller.selection_snapshot(&model, identity).unwrap();
        assert_eq!(selection.mode(), mode);
        assert_eq!(selection.areas(), before.areas());
        assert_eq!(selection.active_cell(), before.active_cell());
    }

    let scroll = input(
        &mut controller,
        &mut model,
        GridInput::Command(GridCommand::Scroll { dx: 0.0, dy: 20.0 }),
    );
    assert!(matches!(scroll.result, Err(GridError::Engine(_))));
    assert_eq!(scroll.view, f8.view);
}

#[test]
fn selection_commands_can_preserve_the_viewport_when_axes_fail() {
    let (mut model, mut controller, identity) = setup();
    let cell = |row, col| CellCoord { row, col };
    model
        .merge_cells(&ironcalc_base::expressions::types::Area {
            sheet: 0,
            row: 3,
            column: 2,
            height: 1,
            width: 2,
        })
        .unwrap();
    let background = ViewIdentity {
        view_id: 2,
        ..identity
    };
    controller
        .attach(&mut model, background, PANE, None)
        .unwrap();
    let scroll = handled(controller.dispatch_default(
        &mut model,
        identity,
        PANE,
        GridInput::Command(GridCommand::Scroll {
            dx: 17.0,
            dy: 111.0,
        }),
    ));
    assert_eq!(scroll.result, Ok(RevealOutcome::NotRequested));
    assert!(scroll.viewport_changed);
    let position = scroll.view.unwrap().position;
    model.set_rows_height(0, 1, 1, f64::NAN).unwrap();
    model.set_top_left_visible_cell(1, 1).unwrap();

    let select = GridCommand::Select {
        anchor: cell(2, 1),
        focus: cell(2, 1),
        reveal: SelectionReveal::PreserveViewport,
    };
    let rejected = handled(controller.dispatch_default(
        &mut model,
        background,
        PANE,
        GridInput::Command(select),
    ));
    assert_eq!(rejected.result, Err(GridError::ReadOnlyView));
    assert!(!rejected.selection_changed);

    let range = GridRange {
        first: cell(4, 4),
        last: cell(5, 5),
    };
    for (command, active_cell, last, area_count) in [
        (select, cell(2, 1), cell(2, 1), 1),
        (
            GridCommand::SelectRange {
                active: range.first,
                range,
                reveal: SelectionReveal::PreserveViewport,
            },
            range.first,
            range.last,
            1,
        ),
        (
            GridCommand::AddArea {
                anchor: cell(3, 3),
                focus: cell(3, 3),
            },
            cell(3, 2),
            cell(3, 3),
            2,
        ),
        (
            GridCommand::ExtendArea { focus: cell(4, 4) },
            cell(3, 2),
            cell(4, 4),
            2,
        ),
    ] {
        let update = handled(controller.dispatch_default(
            &mut model,
            identity,
            PANE,
            GridInput::Command(command),
        ));
        assert_eq!(
            update.result,
            Ok(RevealOutcome::NotRequested),
            "{command:?}"
        );
        assert!(update.selection_changed);
        assert!(!update.viewport_changed);
        let view = update.view.unwrap();
        assert_eq!(view.position, position);
        assert_eq!(
            view.selection,
            Some(SingleSelection {
                active_cell,
                range: GridRange {
                    first: active_cell,
                    last,
                },
            }),
        );
        let snapshot = controller.selection_snapshot(&model, identity).unwrap();
        assert_eq!(snapshot.areas().len(), area_count);
        assert_eq!(snapshot.active_target().range().last, last);
        let engine = model.get_selected_view();
        assert_eq!(engine.top_row, position.first_cell.row);
        assert_eq!(engine.left_column, position.first_cell.col);
    }

    let before = controller.view_state(&model, identity);
    for command in [
        GridCommand::Scroll { dx: 0.0, dy: 20.0 },
        GridCommand::Select {
            anchor: cell(2, 1),
            focus: cell(2, 1),
            reveal: SelectionReveal::RevealFocus,
        },
    ] {
        let update = handled(controller.dispatch_default(
            &mut model,
            identity,
            PANE,
            GridInput::Command(command),
        ));
        assert!(matches!(update.result, Err(GridError::Engine(_))));
        assert!(!update.selection_changed);
        assert!(!update.viewport_changed);
        assert_eq!(update.view, before);
    }
}

#[test]
fn extending_an_added_area_skips_hidden_cells_and_contracts_over_a_merge() {
    let (mut model, mut controller, identity) = setup();
    model.set_columns_hidden(0, 2, 2, true).unwrap();
    model
        .merge_cells(&ironcalc_base::expressions::types::Area {
            sheet: 0,
            row: 2,
            column: 3,
            height: 1,
            width: 2,
        })
        .unwrap();
    let anchor = CellCoord { row: 2, col: 1 };
    let input = |controller: &mut NavigationController, model: &mut UserModel<'_>, input| {
        let update = handled(controller.dispatch_default(model, identity, PANE, input));
        assert!(update.result.is_ok(), "{:?}", update.result);
    };
    input(
        &mut controller,
        &mut model,
        GridInput::Command(GridCommand::AddArea {
            anchor,
            focus: anchor,
        }),
    );

    for (direction, col, end) in [
        ("ArrowRight", 3, 4),
        ("ArrowRight", 5, 5),
        ("ArrowLeft", 4, 4),
        ("ArrowLeft", 1, 1),
    ] {
        input(
            &mut controller,
            &mut model,
            GridInput::Key(KeyInput {
                key: direction,
                modifiers: NavigationModifiers {
                    shift: true,
                    ..NavigationModifiers::default()
                },
            }),
        );
        let snapshot = controller.selection_snapshot(&model, identity).unwrap();
        assert_eq!(snapshot.areas().len(), 2);
        assert_eq!(snapshot.active_cell(), anchor);
        assert_eq!(snapshot.active_target().focus().col, col);
        assert_eq!(snapshot.active_target().range().last.col, end);
    }
}

#[test]
fn an_invalid_area_keeps_the_selection_and_viewport() {
    let (mut model, mut controller, identity) = setup();
    let before = controller.selection_snapshot(&model, identity);
    let update = handled(controller.dispatch_default(
        &mut model,
        identity,
        PANE,
        GridInput::Command(GridCommand::AddArea {
            anchor: CellCoord { row: 1, col: 1 },
            focus: CellCoord { row: 0, col: 1 },
        }),
    ));
    assert!(update.result.is_err());
    assert!(!update.selection_changed);
    assert!(!update.viewport_changed);
    assert_eq!(controller.selection_snapshot(&model, identity), before);
}

#[test]
fn a_range_that_excludes_the_merge_anchor_keeps_the_previous_selection() {
    let (mut model, mut controller, identity) = setup();
    model
        .merge_cells(&ironcalc_base::expressions::types::Area {
            sheet: 0,
            row: 2,
            column: 2,
            width: 2,
            height: 1,
        })
        .unwrap();
    // The used range starts at the covered corner C2.
    model.set_user_input(0, 2, 4, "1").unwrap();
    model.set_user_input(0, 3, 3, "2").unwrap();
    let other = CellCoord { row: 6, col: 6 };
    let added = handled(controller.dispatch_default(
        &mut model,
        identity,
        PANE,
        GridInput::Command(GridCommand::AddArea {
            anchor: other,
            focus: other,
        }),
    ));
    assert!(added.result.is_ok());
    let before = controller.selection_snapshot(&model, identity).unwrap();
    assert_eq!(before.areas().len(), 2);

    let active = CellCoord { row: 2, col: 3 };
    let select_range = |first, last| GridCommand::SelectRange {
        active,
        range: GridRange { first, last },
        reveal: SelectionReveal::PreserveViewport,
    };
    for command in [
        select_range(active, CellCoord { row: 3, col: 3 }),
        select_range(
            CellCoord { row: 1, col: 3 },
            CellCoord {
                row: iron_canvas_ironcalc::LAST_ROW,
                col: 3,
            },
        ),
        GridCommand::Navigate(iron_canvas_core::navigation::NavigationIntent::SelectUsedRange),
    ] {
        let update = handled(controller.dispatch_default(
            &mut model,
            identity,
            PANE,
            GridInput::Command(command),
        ));
        assert_eq!(
            update.result,
            Err(GridError::Navigation(NavigationError::InvalidTarget))
        );
        assert!(!update.selection_changed);
        assert!(!update.viewport_changed);
        assert_eq!(update.view, added.view);
        assert_eq!(
            controller.selection_snapshot(&model, identity).as_ref(),
            Some(&before)
        );
    }

    // A single-cell target still selects the entire merge.
    let single = handled(controller.dispatch_default(
        &mut model,
        identity,
        PANE,
        GridInput::Command(select_range(active, active)),
    ));
    assert!(single.result.is_ok());
    assert_eq!(model.get_selected_view().range, [2, 2, 2, 3]);
    let selection = controller.selection_snapshot(&model, identity).unwrap();
    assert_eq!(
        selection.active_target().focus(),
        CellCoord { row: 2, col: 2 }
    );
}

#[test]
fn extend_mode_keeps_the_engine_focus_of_an_imported_selection() {
    let (mut model, mut controller, identity) = setup();
    let pane = Pane {
        width: 400,
        height: 40,
        ..PANE
    };
    model.set_rows_height(0, 1, 5, 20.0).unwrap();
    model.set_columns_width(0, 1, 5, 20.0).unwrap();
    model
        .merge_cells(&ironcalc_base::expressions::types::Area {
            sheet: 0,
            row: 2,
            column: 2,
            width: 2,
            height: 2,
        })
        .unwrap();
    model.set_selected_cell(2, 1).unwrap();
    model.on_area_selecting(2, 2).unwrap();
    assert_eq!(model.get_selected_view().range, [2, 1, 3, 3]);
    let scroll = handled(controller.dispatch_default(
        &mut model,
        identity,
        pane,
        GridInput::Command(GridCommand::Scroll { dx: 0.0, dy: 4.0 }),
    ));
    assert!(scroll.result.is_ok());
    let before = scroll.view.unwrap().position;
    assert_eq!(before.first_cell.row, 1);
    assert_eq!(before.offset_y, 4);

    for (key_name, expected) in [
        ("F8", [2, 1, 3, 3]),
        ("ArrowRight", [2, 1, 3, 4]),
        ("ArrowDown", [2, 1, 3, 4]),
        ("ArrowDown", [2, 1, 4, 4]),
    ] {
        let update =
            handled(controller.dispatch_default(&mut model, identity, pane, key(key_name)));
        assert!(update.result.is_ok(), "{:?}", update.result);
        assert_eq!(model.get_selected_view().range, expected);
        // Right moves the focus to D2. Only the merge puts row 3 in the range.
        if key_name == "ArrowRight" {
            assert!(!update.viewport_changed);
            assert_eq!(update.view.unwrap().position, before);
            assert_eq!(model.get_selected_view().top_row, 1);
        }
        let selection = controller.selection_snapshot(&model, identity).unwrap();
        assert_eq!(selection.mode(), SelectionMode::Extend);
        assert_eq!(selection.active_cell(), CellCoord { row: 2, col: 1 });
    }
}

#[test]
fn shift_extension_uses_the_engine_origin_for_the_current_pane() {
    let (mut model, mut controller, identity) = setup();
    let pane = Pane { width: 60, ..PANE };
    model.set_columns_width(0, 1, 5, 20.0).unwrap();
    model.set_window_width(400.0);
    model.set_window_height(300.0);
    model.set_selected_cell(2, 1).unwrap();
    model.set_selected_range(2, 1, 2, 3).unwrap();

    let update = handled(controller.dispatch_default(
        &mut model,
        identity,
        pane,
        GridInput::Key(KeyInput {
            key: "ArrowRight",
            modifiers: NavigationModifiers {
                shift: true,
                ..NavigationModifiers::default()
            },
        }),
    ));
    assert_eq!(update.result, Ok(RevealOutcome::Moved));
    assert!(update.selection_changed);
    assert!(update.viewport_changed);
    assert_eq!(
        update.view.unwrap().position,
        ScrollPosition::aligned(CellCoord { row: 1, col: 2 })
    );
    let engine = model.get_selected_view();
    assert_eq!(engine.range, [2, 1, 2, 4]);
    assert_eq!(engine.left_column, 2);
    assert_eq!(model.get_window_width(), Ok(400));
    assert_eq!(model.get_window_height(), Ok(300));
}
