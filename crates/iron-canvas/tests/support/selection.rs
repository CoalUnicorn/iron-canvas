//! Construct checked selection input for rendering tests.

use iron_canvas::{
    AreaId, SelectionArea, SelectionKind, SelectionMode, SelectionSnapshot, SelectionTarget,
    SheetIndex,
};
use iron_canvas_core::{CellCoord, scene_geometry::GridRange};

pub fn snapshot(
    workbook_id: u64,
    sheet: SheetIndex,
    revision: u64,
    ranges: Vec<GridRange>,
    active: CellCoord,
) -> SelectionSnapshot {
    let areas: Vec<_> = ranges
        .into_iter()
        .enumerate()
        .map(|(index, range)| {
            let bounds = range.normalized();
            let rows = bounds.first.col == 1 && bounds.last.col == 16_384;
            let columns = bounds.first.row == 1 && bounds.last.row == 1_048_576;
            let kind = match (rows, columns) {
                (true, true) => SelectionKind::Sheet,
                (true, false) => SelectionKind::Rows,
                (false, true) => SelectionKind::Columns,
                _ => SelectionKind::Cells,
            };
            SelectionArea::new(
                AreaId(index as u64),
                SelectionTarget::new(kind, range.first, range.last, bounds).unwrap(),
            )
        })
        .collect();
    let active_area = areas
        .iter()
        .rfind(|area| area.range().contains(active))
        .expect("active cell lies in a test area")
        .id();
    SelectionSnapshot::new(
        workbook_id,
        sheet,
        revision,
        areas,
        active_area,
        active,
        SelectionMode::Normal,
    )
    .unwrap()
}
