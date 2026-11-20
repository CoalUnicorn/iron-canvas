//! Resolve a selection before projecting its active area into IronCalc.

use std::collections::HashMap;

use iron_canvas_core::{
    AxisExtents, CellCoord, RunAxis, ScrollAxisWindow,
    navigation::{Direction, NavigationIntent},
    scene_geometry::GridRange,
};
use iron_canvas_ironcalc::{
    AreaId, SelectionArea, SelectionKind, SelectionOperation, SelectionTarget, SheetRef,
    WorksheetAxes,
};
use ironcalc_base::{UserModel, types::Worksheet};

use crate::{
    GridCommand, GridError, LAST_COLUMN, LAST_ROW, NavigationController, NavigationError,
    SelectionMode, SelectionSnapshot, SingleSelection, ViewIdentity, scroll::RevealRequest,
    selection::in_bounds, view_model::ViewModelExt,
};

#[derive(Clone)]
pub(crate) struct Areas {
    pub(crate) snapshot: SelectionSnapshot,
    // An imported range can have an estimated focus. IronCalc keeps the exact cell.
    has_exact_focus: bool,
    // The first arrow adds an area. Later arrows move that area in place.
    keyboard_area: Option<AreaId>,
}

pub(crate) type Selections = HashMap<ViewIdentity, Areas>;

pub(crate) enum AreaInput<'a> {
    Add { anchor: CellCoord, focus: CellCoord },
    Extend { focus: CellCoord },
    AddStep(Direction, &'a WorksheetAxes),
    ExtendStep(Direction, &'a WorksheetAxes),
}

pub(crate) enum AreaChange {
    StateOnly(Areas),
    Project {
        areas: Areas,
        reveal: Option<RevealRequest>,
    },
}

impl NavigationController {
    /// Read all selected areas and the selection mode for the selected sheet.
    /// Use the primary view's workbook and view IDs and the selected
    /// IronCalc sheet ID. This permits a read of a newly selected sheet
    /// before attachment.
    ///
    /// If the active cell or range differs from the saved area, this
    /// read returns the current engine area. After an external selection write,
    /// use [`Self::discard_sheet_selections`] to discard saved areas even
    /// when the active cell and range are the same.
    pub fn selection_snapshot(
        &self,
        model: &UserModel<'_>,
        identity: ViewIdentity,
    ) -> Option<SelectionSnapshot> {
        if !self.primary.is_some_and(|primary| {
            primary.workbook_id == identity.workbook_id && primary.view_id == identity.view_id
        }) || model.selected_sheet_id().ok()? != identity.sheet_id
        {
            return None;
        }
        let projection = SingleSelection::read(model);
        let sheet = SheetRef::new(
            identity.workbook_id,
            crate::SheetIndex::new(model.get_selected_sheet()),
        );
        if let Some(areas) = self.selections.get(&identity)
            && matches_projection(&areas.snapshot, projection)
        {
            return Some(areas.snapshot.clone().with_sheet_ref(sheet));
        }
        seed(
            sheet,
            projection,
            projection.opposite_corner(),
            0,
            SelectionMode::Normal,
        )
        .ok()
    }

    /// Clear the saved selection and mode for one view.
    /// For a change to a shared worksheet, use [`Self::discard_sheet_selections`].
    pub fn discard_selection(&mut self, identity: ViewIdentity) {
        self.selections.remove(&identity);
    }

    /// Clear the saved selection and mode in every view of this worksheet.
    ///
    /// Call after a host operation that can replace the IronCalc selection.
    /// Call before the next navigation command or selection read, including
    /// after an error that can follow a partial write. IronCalc exposes the
    /// active cell and range, so equal values can still follow a write.
    pub fn discard_sheet_selections(&mut self, workbook_id: u64, sheet_id: crate::SheetId) {
        self.selections.retain(|identity, _| {
            identity.workbook_id != workbook_id || identity.sheet_id != sheet_id
        });
    }

    /// Drop saved selections when a workbook operation can move cell coordinates
    /// on any sheet. Keep the positions so each sheet can restore its scroll.
    pub fn discard_workbook_selections(&mut self, workbook_id: u64) {
        self.selections
            .retain(|identity, _| identity.workbook_id != workbook_id);
    }

    pub(crate) fn forget_stale_selection(&mut self, model: &UserModel<'_>, identity: ViewIdentity) {
        if self
            .selections
            .get(&identity)
            .is_some_and(|areas| !matches_projection(&areas.snapshot, SingleSelection::read(model)))
        {
            self.discard_selection(identity);
        }
    }

    pub(crate) fn resolve_extension_intent(
        &self,
        identity: ViewIdentity,
        intent: NavigationIntent,
    ) -> NavigationIntent {
        if let NavigationIntent::Step(direction) = intent
            && self.selections.get(&identity).is_some_and(|areas| {
                areas.snapshot.mode() == SelectionMode::Extend && !areas.has_exact_focus
            })
        {
            // Use the focus that IronCalc keeps for the imported range.
            return NavigationIntent::ExtendStep(direction);
        }
        intent
    }

    pub(crate) fn remember_single_selection(
        &mut self,
        model: &UserModel<'_>,
        identity: ViewIdentity,
        command: GridCommand,
    ) {
        if self.primary != Some(identity) {
            return;
        }
        let previous = self.selections.remove(&identity);
        let mode = if matches!(
            command,
            GridCommand::Navigate(NavigationIntent::ExtendStep(_))
        ) {
            previous
                .as_ref()
                .map_or(SelectionMode::Normal, |areas| areas.snapshot.mode())
        } else {
            SelectionMode::Normal
        };

        let selection = SingleSelection::read(model);
        let (focus, has_exact_focus) = match command {
            GridCommand::Select { focus, .. } if selection.range.contains(focus) => (focus, true),
            GridCommand::SelectRange { range, .. } => {
                let focus = if range.first == range.last {
                    selection.active_cell
                } else {
                    SingleSelection {
                        active_cell: selection.active_cell,
                        range: range.normalized(),
                    }
                    .opposite_corner()
                };
                (focus, true)
            }
            _ => (
                selection.opposite_corner(),
                selection.range.first == selection.range.last,
            ),
        };
        let sheet = SheetRef::new(
            identity.workbook_id,
            crate::SheetIndex::new(model.get_selected_sheet()),
        );
        let revision = previous
            .as_ref()
            .map_or(0, |areas| areas.snapshot.revision().saturating_add(1));
        if let Ok(snapshot) = seed(sheet, selection, focus, revision, mode) {
            self.selections.insert(
                identity,
                Areas {
                    snapshot,
                    has_exact_focus,
                    keyboard_area: None,
                },
            );
        }
    }

    pub(crate) fn toggle_selection_mode(
        &mut self,
        model: &UserModel<'_>,
        identity: ViewIdentity,
        requested: SelectionMode,
    ) -> Result<(), GridError> {
        self.forget_stale_selection(model, identity);
        let previous = self.selections.get(&identity);
        let current = previous.map_or(SelectionMode::Normal, |areas| areas.snapshot.mode());
        let mode = if requested == current {
            SelectionMode::Normal
        } else {
            requested
        };
        if mode == current {
            return Ok(());
        }
        let has_exact_focus = previous.is_some_and(|areas| areas.has_exact_focus);
        let snapshot = self
            .selection_snapshot(model, identity)
            .ok_or(GridError::ReadOnlyView)?;
        let snapshot = snapshot
            .propose(SelectionOperation::SetMode(mode), snapshot.active_target())
            .map_err(GridError::Selection)?;
        self.selections.insert(
            identity,
            Areas {
                snapshot,
                has_exact_focus,
                keyboard_area: None,
            },
        );
        Ok(())
    }

    pub(crate) fn plan_keyboard_area(
        &self,
        model: &UserModel<'_>,
        identity: ViewIdentity,
        intent: NavigationIntent,
        axes: &WorksheetAxes,
    ) -> Result<Option<AreaChange>, GridError> {
        let Some(previous) = self.selections.get(&identity) else {
            return Ok(None);
        };
        let input = match intent {
            NavigationIntent::Step(direction) => match previous.snapshot.mode() {
                SelectionMode::Normal => return Ok(None),
                SelectionMode::Add => AreaInput::AddStep(direction, axes),
                SelectionMode::Extend => AreaInput::ExtendStep(direction, axes),
            },
            NavigationIntent::ExtendStep(direction) if previous.has_exact_focus => {
                AreaInput::ExtendStep(direction, axes)
            }
            _ => return Ok(None),
        };
        self.plan_area(model, identity, input).map(Some)
    }

    pub(crate) fn plan_area(
        &self,
        model: &UserModel<'_>,
        identity: ViewIdentity,
        input: AreaInput<'_>,
    ) -> Result<AreaChange, GridError> {
        let previous = self.selections.get(&identity);
        let has_exact_focus = previous.is_some_and(|areas| areas.has_exact_focus);
        let snapshot = self
            .selection_snapshot(model, identity)
            .ok_or(GridError::ReadOnlyView)?;
        let mut keyboard_area = previous.and_then(|areas| areas.keyboard_area);
        let current = snapshot.active_target();

        let worksheet = model.selected_worksheet()?;
        let (operation, anchor, focus, reveal) = match input {
            AreaInput::Add { anchor, focus } => {
                keyboard_area = None;
                (SelectionOperation::Add, anchor, focus, false)
            }
            AreaInput::Extend { focus } => (
                SelectionOperation::ExtendActive,
                current.anchor(),
                focus,
                false,
            ),
            AreaInput::AddStep(direction, axes) => {
                let Some(focus) = step(worksheet, axes, snapshot.active_cell(), direction) else {
                    return Ok(unchanged(snapshot, keyboard_area, has_exact_focus));
                };
                let operation = if keyboard_area == Some(snapshot.active_area()) {
                    SelectionOperation::ReplaceActive
                } else {
                    SelectionOperation::Add
                };
                (operation, focus, focus, true)
            }
            AreaInput::ExtendStep(direction, axes) => {
                let range = current.range();
                let full_axis = match direction {
                    Direction::Up | Direction::Down => {
                        range.first.row == 1 && range.last.row == LAST_ROW
                    }
                    Direction::Left | Direction::Right => {
                        range.first.col == 1 && range.last.col == LAST_COLUMN
                    }
                };
                let focus = (!full_axis)
                    .then(|| step(worksheet, axes, current.focus(), direction))
                    .flatten();
                let Some(focus) = focus else {
                    return Ok(unchanged(snapshot, keyboard_area, has_exact_focus));
                };
                (
                    SelectionOperation::ExtendActive,
                    current.anchor(),
                    focus,
                    true,
                )
            }
        };

        let extend = operation == SelectionOperation::ExtendActive;
        let kind = extend.then_some(current.kind());
        let target = target_for(worksheet, anchor, focus, kind)?;
        let active = if extend {
            snapshot.active_cell()
        } else {
            target.anchor()
        };
        let candidate = snapshot
            .propose(operation, target)
            .and_then(|candidate| candidate.with_active_cell(active))
            .map_err(GridError::Selection)?;
        if candidate == snapshot {
            return Ok(unchanged(snapshot, keyboard_area, true));
        }
        let candidate = candidate
            .with_next_revision()
            .map_err(GridError::Selection)?;
        if matches!(input, AreaInput::AddStep(..)) {
            keyboard_area = Some(candidate.active_area());
        }
        Ok(AreaChange::Project {
            areas: Areas {
                snapshot: candidate,
                has_exact_focus: true,
                keyboard_area,
            },
            // The focus of a full row or column can be at the worksheet edge
            // on the other axis. Reveal only the end of the axis that extends.
            reveal: reveal.then(|| match kind {
                Some(SelectionKind::Rows) => RevealRequest::Row(focus.row),
                Some(SelectionKind::Columns) => RevealRequest::Column(focus.col),
                _ => RevealRequest::cell(focus),
            }),
        })
    }
}

fn unchanged(
    snapshot: SelectionSnapshot,
    keyboard_area: Option<AreaId>,
    has_exact_focus: bool,
) -> AreaChange {
    AreaChange::StateOnly(Areas {
        snapshot,
        has_exact_focus,
        keyboard_area,
    })
}

fn matches_projection(snapshot: &SelectionSnapshot, projection: SingleSelection) -> bool {
    snapshot.active_cell() == projection.active_cell
        && snapshot.active_target().range() == projection.range
}

fn seed(
    sheet: SheetRef,
    selection: SingleSelection,
    focus: CellCoord,
    revision: u64,
    mode: SelectionMode,
) -> Result<SelectionSnapshot, iron_canvas_ironcalc::SelectionError> {
    let id = AreaId(1);
    let target = SelectionTarget::new(
        SelectionKind::of_range(selection.range),
        selection.active_cell,
        focus,
        selection.range,
    )?;
    SelectionSnapshot::new(
        sheet,
        revision,
        vec![SelectionArea::new(id, target)],
        id,
        selection.active_cell,
        mode,
    )
}

fn target_for(
    worksheet: &Worksheet,
    anchor: CellCoord,
    focus: CellCoord,
    kind: Option<SelectionKind>,
) -> Result<SelectionTarget, GridError> {
    if !in_bounds(anchor) || !in_bounds(focus) {
        return Err(GridError::Navigation(NavigationError::InvalidTarget));
    }
    let mut range = GridRange {
        first: anchor,
        last: focus,
    }
    .normalized();
    let kind = kind.unwrap_or_else(|| SelectionKind::of_range(range));
    let (row, col) = worksheet.merge_anchor(anchor.row, anchor.col);
    let anchor = CellCoord { row, col };
    range.first.row = range.first.row.min(anchor.row);
    range.first.col = range.first.col.min(anchor.col);
    match kind {
        SelectionKind::Rows => {
            range.first.col = 1;
            range.last.col = LAST_COLUMN;
        }
        SelectionKind::Columns => {
            range.first.row = 1;
            range.last.row = LAST_ROW;
        }
        SelectionKind::Sheet => {
            range = GridRange {
                first: CellCoord { row: 1, col: 1 },
                last: CellCoord {
                    row: LAST_ROW,
                    col: LAST_COLUMN,
                },
            };
        }
        _ => {
            // A merge can extend the rectangle into another merge. Rebuild
            // from the two endpoints so contraction can leave a prior merge.
            loop {
                let before = range;
                for merge in &worksheet.merged_cells {
                    let touched = GridRange {
                        first: CellCoord {
                            row: merge.row,
                            col: merge.column,
                        },
                        last: CellCoord {
                            row: merge.last_row(),
                            col: merge.last_column(),
                        },
                    };
                    if range.intersects(touched) {
                        range.first.row = range.first.row.min(touched.first.row);
                        range.first.col = range.first.col.min(touched.first.col);
                        range.last.row = range.last.row.max(touched.last.row);
                        range.last.col = range.last.col.max(touched.last.col);
                    }
                }
                if range == before {
                    break;
                }
            }
        }
    }
    SelectionTarget::new(SelectionKind::of_range(range), anchor, focus, range)
        .map_err(GridError::Selection)
}

fn step(
    worksheet: &Worksheet,
    axes: &WorksheetAxes,
    mut focus: CellCoord,
    direction: Direction,
) -> Option<CellCoord> {
    let merge = worksheet.merged_cell_containing(focus.row, focus.col);
    match direction {
        Direction::Up => {
            focus.row = next_visible(&axes.rows, merge.map_or(focus.row, |m| m.row), false)?
        }
        Direction::Down => {
            focus.row = next_visible(&axes.rows, merge.map_or(focus.row, |m| m.last_row()), true)?
        }
        Direction::Left => {
            focus.col = next_visible(&axes.cols, merge.map_or(focus.col, |m| m.column), false)?
        }
        Direction::Right => {
            focus.col = next_visible(
                &axes.cols,
                merge.map_or(focus.col, |m| m.last_column()),
                true,
            )?
        }
    }
    Some(focus)
}

fn next_visible(axis: &RunAxis, edge: i32, forward: bool) -> Option<i32> {
    let distance = if forward {
        axis.extent_before(edge + 1)
    } else {
        axis.extent_before(edge) - 1
    };
    if !(0..axis.total_extent()).contains(&distance) {
        return None;
    }
    let window = ScrollAxisWindow::after_frozen(0, axis.last_index());
    axis.locate(distance, window).map(|(index, _)| index)
}
