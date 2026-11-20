//! Read and apply single-area selection through IronCalc.

use crate::{
    LAST_COLUMN, LAST_ROW, NavigationController, NavigationError, NavigationResult, RevealTarget,
};
use iron_canvas_core::navigation::{
    Direction, NavigationIntent, PageDirection, TraversalAxis, TraversalDirection,
};
use iron_canvas_core::{CellCoord, scene_geometry::GridRange};
use ironcalc_base::{UserModel, worksheet::NavigationDirection};

/// The active cell and the selected rectangle in the current sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SingleSelection {
    pub active_cell: CellCoord,
    pub range: GridRange,
}

impl SingleSelection {
    pub(crate) fn read(model: &UserModel<'_>) -> Self {
        let view = model.get_selected_view();
        let [first_row, first_column, last_row, last_column] = view.range;
        Self {
            active_cell: CellCoord {
                row: view.row,
                col: view.column,
            },
            range: GridRange {
                first: CellCoord {
                    row: first_row,
                    col: first_column,
                },
                last: CellCoord {
                    row: last_row,
                    col: last_column,
                },
            },
        }
    }

    // IronCalc uses this corner of the requested range for its focus. After
    // merge expansion, the same calculation on the result is an estimate.
    pub(crate) fn opposite_corner(self) -> CellCoord {
        CellCoord {
            row: if self.active_cell.row == self.range.last.row {
                self.range.first.row
            } else {
                self.range.last.row
            },
            col: if self.active_cell.col == self.range.last.col {
                self.range.first.col
            } else {
                self.range.last.col
            },
        }
    }
}

impl NavigationController {
    /// Apply one classified command to the host model.
    ///
    /// The caller validates workbook and sheet identity before this call. An
    /// engine error can follow a partial view change, so the caller reads and
    /// presents the actual view even when this method returns an error.
    pub fn apply(
        &mut self,
        model: &mut UserModel<'_>,
        intent: NavigationIntent,
        pane_height: i32,
    ) -> Result<NavigationResult, NavigationError> {
        let before = SingleSelection::read(model);
        apply_intent(model, intent, pane_height)?;
        Ok(NavigationResult {
            target: navigation_target(before, SingleSelection::read(model)),
        })
    }
}

fn apply_intent(
    model: &mut UserModel<'_>,
    intent: NavigationIntent,
    pane_height: i32,
) -> Result<(), NavigationError> {
    use NavigationIntent as I;
    match intent {
        I::Step(direction) => {
            // Plain movement starts from the selected cell, not the old range.
            let (_, row, col) = model.get_selected_cell();
            model
                .set_selected_cell(row, col)
                .map_err(NavigationError::Engine)?;
            match direction {
                Direction::Up => model.on_arrow_up(),
                Direction::Down => model.on_arrow_down(),
                Direction::Left => model.on_arrow_left(),
                Direction::Right => model.on_arrow_right(),
            }
            .map_err(NavigationError::Engine)
        }
        I::ExtendStep(direction) => model
            .on_expand_selected_range(match direction {
                Direction::Up => "ArrowUp",
                Direction::Down => "ArrowDown",
                Direction::Left => "ArrowLeft",
                Direction::Right => "ArrowRight",
            })
            .map_err(NavigationError::Engine),
        I::DataEdge(direction) => {
            let (_, row, col) = model.get_selected_cell();
            model
                .set_selected_cell(row, col)
                .map_err(NavigationError::Engine)?;
            model
                .on_navigate_to_edge_in_direction(match direction {
                    Direction::Up => NavigationDirection::Up,
                    Direction::Down => NavigationDirection::Down,
                    Direction::Left => NavigationDirection::Left,
                    Direction::Right => NavigationDirection::Right,
                })
                .map_err(NavigationError::Engine)
        }
        I::Traverse { axis, direction } => apply_intent(
            model,
            I::Step(match (axis, direction) {
                (TraversalAxis::Rows, TraversalDirection::Forward) => Direction::Right,
                (TraversalAxis::Rows, TraversalDirection::Backward) => Direction::Left,
                (TraversalAxis::Columns, TraversalDirection::Forward) => Direction::Down,
                (TraversalAxis::Columns, TraversalDirection::Backward) => Direction::Up,
            }),
            pane_height,
        ),
        I::Page(_) if pane_height <= 0 => Ok(()),
        I::Page(direction) => {
            let (_, row, col) = model.get_selected_cell();
            model
                .set_selected_cell(row, col)
                .map_err(NavigationError::Engine)?;
            // Page movement reads the engine window height. Use the current
            // pane for this operation and restore the host's window value.
            let height = model.get_window_height().map_err(NavigationError::Engine)?;
            model.set_window_height(f64::from(pane_height));
            let result = match direction {
                PageDirection::Up => model.on_page_up(),
                PageDirection::Down => model.on_page_down(),
            };
            model.set_window_height(height as f64);
            result.map_err(NavigationError::Engine)
        }
        I::RowStart => {
            let (_, row, _) = model.get_selected_cell();
            model
                .set_selected_cell(row, 1)
                .map_err(NavigationError::Engine)
        }
        I::RowEnd => apply_intent(model, I::DataEdge(Direction::Right), pane_height),
        I::SheetStart => model
            .set_selected_cell(1, 1)
            .map_err(NavigationError::Engine),
        I::UsedEnd | I::SelectUsedRange => {
            let sheet = model.get_selected_sheet();
            let dimension = model
                .get_model()
                .workbook
                .worksheet(sheet)
                .map_err(NavigationError::Engine)?
                .dimension();
            if intent == I::UsedEnd {
                model
                    .set_selected_cell(dimension.max_row, dimension.max_column)
                    .map_err(NavigationError::Engine)
            } else {
                let first = CellCoord {
                    row: dimension.min_row,
                    col: dimension.min_column,
                };
                let last = CellCoord {
                    row: dimension.max_row,
                    col: dimension.max_column,
                };
                select_range(model, first, GridRange { first, last })
            }
        }
        I::Cancel | I::ExtendMode | I::AddMode => Ok(()),
    }
}

/// Compute one reveal target from the selection before and after the command.
///
/// A moved active cell wins. An extension targets the corner opposite the old
/// active cell. A full row or full column keeps the range so the reveal can
/// skip it.
fn navigation_target(before: SingleSelection, after: SingleSelection) -> RevealTarget {
    let GridRange { first, last } = after.range;
    let full_row = first.col == 1 && last.col == LAST_COLUMN;
    let full_column = first.row == 1 && last.row == LAST_ROW;
    if full_row || full_column {
        return RevealTarget {
            first,
            last,
            focus: None,
        };
    }
    let active = after.active_cell;
    if active != before.active_cell {
        return RevealTarget {
            first: active,
            last: active,
            focus: None,
        };
    }
    if before.range != after.range {
        let anchor = before.active_cell;
        let corners = [
            first,
            CellCoord {
                row: first.row,
                col: last.col,
            },
            CellCoord {
                row: last.row,
                col: first.col,
            },
            last,
        ];
        let opposite = corners
            .into_iter()
            .max_by_key(|cell| (cell.row - anchor.row).abs() + (cell.col - anchor.col).abs())
            .unwrap_or(active);
        return RevealTarget {
            first,
            last,
            focus: Some(opposite),
        };
    }
    RevealTarget {
        first: active,
        last: active,
        focus: None,
    }
}

pub(crate) fn select_area(
    model: &mut UserModel<'_>,
    anchor: CellCoord,
    focus: CellCoord,
) -> Result<(), NavigationError> {
    select_anchor(model, anchor, focus)?;
    if anchor != focus {
        // The engine can move the anchor to the first cell of a merge. Start
        // there so the new range contains the active cell. The range setter
        // sets focus and closes merges without scrolling the viewport.
        let (_, row, col) = model.get_selected_cell();
        model
            .set_selected_range(row, col, focus.row, focus.col)
            .map_err(NavigationError::Engine)?;
    }
    Ok(())
}

pub(crate) fn select_range(
    model: &mut UserModel<'_>,
    active: CellCoord,
    range: GridRange,
) -> Result<(), NavigationError> {
    let range = range.normalized();
    let GridRange { first, last } = range;
    if !in_bounds(first) || !in_bounds(last) || !range.contains(active) {
        return Err(NavigationError::InvalidTarget);
    }
    if first == last {
        // A single-cell request selects the whole merge at that cell.
        return select_anchor(model, active, active);
    }

    // The range setter checks the resolved active cell before merge
    // expansion. Check that cell now so a rejected range leaves the view intact.
    let worksheet = model
        .get_model()
        .workbook
        .worksheet(model.get_selected_sheet())
        .map_err(NavigationError::Engine)?;
    let (row, col) = worksheet.merge_anchor(active.row, active.col);
    if !range.contains(CellCoord { row, col }) {
        return Err(NavigationError::InvalidTarget);
    }
    model
        .set_selected_cell(active.row, active.col)
        .map_err(NavigationError::Engine)?;
    model
        .set_selected_range(first.row, first.col, last.row, last.col)
        .map_err(NavigationError::Engine)
}

/// Set an explicit anchor and focus with the existing engine operation.
///
/// This also lets IronCalc adjust the scroll origin. The two engine calls
/// are not atomic. Use this only after the host validates the target.
pub fn select_anchor_and_focus(
    model: &mut UserModel<'_>,
    anchor: CellCoord,
    focus: CellCoord,
) -> Result<(), NavigationError> {
    select_anchor(model, anchor, focus)?;
    model
        .on_area_selecting(focus.row, focus.col)
        .map_err(NavigationError::Engine)
}

fn select_anchor(
    model: &mut UserModel<'_>,
    anchor: CellCoord,
    focus: CellCoord,
) -> Result<(), NavigationError> {
    if !in_bounds(anchor) || !in_bounds(focus) {
        return Err(NavigationError::InvalidTarget);
    }
    model
        .set_selected_cell(anchor.row, anchor.col)
        .map_err(NavigationError::Engine)
}

pub(crate) fn in_bounds(coord: CellCoord) -> bool {
    (1..=LAST_ROW).contains(&coord.row) && (1..=LAST_COLUMN).contains(&coord.col)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_focus_restores_merge_contraction() {
        use ironcalc_base::expressions::types::Area;

        let mut model = UserModel::new_empty("focus", "en", "UTC", "en").unwrap();
        let mut controller = NavigationController::default();
        model
            .merge_cells(&Area {
                sheet: 0,
                row: 1,
                column: 2,
                width: 2,
                height: 1,
            })
            .unwrap();
        select_anchor_and_focus(
            &mut model,
            CellCoord { row: 1, col: 1 },
            CellCoord { row: 1, col: 4 },
        )
        .unwrap();
        assert_eq!(model.get_selected_view().range, [1, 1, 1, 4]);
        controller
            .apply(
                &mut model,
                NavigationIntent::ExtendStep(Direction::Left),
                200,
            )
            .unwrap();
        assert_eq!(model.get_selected_view().range, [1, 1, 1, 3]);
        controller
            .apply(
                &mut model,
                NavigationIntent::ExtendStep(Direction::Left),
                200,
            )
            .unwrap();
        assert_eq!(model.get_selected_view().range, [1, 1, 1, 1]);
    }

    #[test]
    fn explicit_focus_skips_hidden_rows_on_next_step() {
        let mut model = UserModel::new_empty("focus", "en", "UTC", "en").unwrap();
        let mut controller = NavigationController::default();
        model.set_rows_hidden(0, 2, 2, true).unwrap();
        select_anchor_and_focus(
            &mut model,
            CellCoord { row: 1, col: 1 },
            CellCoord { row: 3, col: 1 },
        )
        .unwrap();
        controller
            .apply(&mut model, NavigationIntent::ExtendStep(Direction::Up), 200)
            .unwrap();
        assert_eq!(model.get_selected_view().range, [1, 1, 1, 1]);
    }

    #[test]
    fn navigation_result_targets_the_active_cell_and_extension_corner() {
        let mut model = UserModel::new_empty("target", "en", "UTC", "en").unwrap();
        let mut controller = NavigationController::default();
        let stepped = controller
            .apply(&mut model, NavigationIntent::Step(Direction::Right), 200)
            .unwrap();
        assert_eq!(
            stepped.target,
            RevealTarget {
                first: CellCoord { row: 1, col: 2 },
                last: CellCoord { row: 1, col: 2 },
                focus: None,
            }
        );
        let extended = controller
            .apply(
                &mut model,
                NavigationIntent::ExtendStep(Direction::Down),
                200,
            )
            .unwrap();
        assert_eq!(extended.target.focus, Some(CellCoord { row: 2, col: 2 }));
    }

    #[test]
    fn invalid_focus_does_not_change_the_model_view() {
        let mut model = UserModel::new_empty("focus", "en", "UTC", "en").unwrap();
        let before = model.get_selected_view();
        assert!(
            select_anchor_and_focus(
                &mut model,
                CellCoord { row: 2, col: 2 },
                CellCoord { row: 0, col: 2 },
            )
            .is_err()
        );
        let after = model.get_selected_view();
        assert_eq!(
            (after.row, after.column, after.range),
            (before.row, before.column, before.range)
        );
    }
}
