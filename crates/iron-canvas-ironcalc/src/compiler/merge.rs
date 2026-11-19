//! Merge-cell ranges, metadata filtering, geometry, and painting.

use super::borders::paint_border_stroke;
use super::*;
use iron_canvas_core::{
    Axis, Point, Side,
    scene_geometry::{AxisCell, GridPane, GridRange},
};
use ironcalc_base::types::MergedCell;
use std::{collections::HashMap, ops::RangeInclusive};

/// Logical grid range of an engine merged-cell record.
pub trait MergeRange {
    /// Convert the record to a grid range.
    fn range(self) -> GridRange;
}

impl MergeRange for MergedCell {
    fn range(self) -> GridRange {
        GridRange {
            first: CellCoord {
                row: self.row,
                col: self.column,
            },
            last: CellCoord {
                row: self.last_row(),
                col: self.last_column(),
            },
        }
    }
}

impl WorksheetQueryData {
    /// Range of the merged cell that contains `cell`, or the cell itself.
    pub fn logical_range(&self, cell: CellCoord) -> GridRange {
        self.merges
            .iter()
            .find(|merge| merge.contains(cell.row, cell.col))
            .copied()
            .map_or(
                GridRange {
                    first: cell,
                    last: cell,
                },
                |merge| merge.range(),
            )
    }
}

/// Merged column spans on one visible row.
#[derive(Default)]
pub(super) struct MergedColumns {
    spans: Vec<RangeInclusive<i32>>,
}

impl MergedColumns {
    /// Whether `column` lies inside any merge on this row.
    pub(super) fn contains(&self, column: i32) -> bool {
        self.spans.iter().any(|span| span.contains(&column))
    }
}

/// Merge column intervals for each visible row.
///
/// Spill checks run once per cell against this row slice instead of scanning
/// the whole viewport merge list.
#[derive(Default)]
pub(super) struct MergeRows {
    rows: HashMap<i32, MergedColumns>,
    empty: MergedColumns,
}

impl MergeRows {
    pub(super) fn new(merges: &[MergedCell], geometry: &GridGeometry) -> Self {
        let mut rows: HashMap<i32, MergedColumns> = HashMap::new();
        // The spill planner visits sampled rows only. A frozen band can be
        // far from the scrolling band, so skip the row indices between them.
        for merge in merges {
            let range = merge.range();
            for band in &geometry.row_bands {
                let first = band
                    .cells
                    .partition_point(|row| row.index < range.first.row);
                let end = band
                    .cells
                    .partition_point(|row| row.index <= range.last.row);
                for row in &band.cells[first..end] {
                    rows.entry(row.index)
                        .or_default()
                        .spans
                        .push(range.first.col..=range.last.col);
                }
            }
        }
        Self {
            rows,
            empty: MergedColumns::default(),
        }
    }

    pub(super) fn row(&self, row: i32) -> &MergedColumns {
        self.rows.get(&row).unwrap_or(&self.empty)
    }
}

impl Attempt<'_, '_> {
    /// Copy the merges that intersect `bounds`.
    /// Validate each merge before the filter reads its end cells.
    pub(super) fn read_merges(
        &self,
        bounds: Option<GridRange>,
    ) -> Result<Vec<MergedCell>, WorksheetCompileError> {
        let Some(bounds) = bounds else {
            return Ok(Vec::new());
        };
        let first = self.viewport.scroll.first_cell;
        let worksheet = self.worksheet(first)?;
        let mut merges = Vec::new();
        for merge in &worksheet.merged_cells {
            if merge.row < 1
                || merge.column < 1
                || merge.width < 1
                || merge.height < 1
                || merge
                    .row
                    .checked_add(merge.height - 1)
                    .is_none_or(|v| v > LAST_ROW)
                || merge
                    .column
                    .checked_add(merge.width - 1)
                    .is_none_or(|v| v > LAST_COLUMN)
            {
                return Err(self.error(
                    CellCoord {
                        row: merge.row,
                        col: merge.column,
                    },
                    CellReadOperation::Merges,
                    "invalid merge bounds".into(),
                ));
            }
            if bounds.intersects(merge.range()) {
                merges.push(*merge);
            }
        }
        Ok(merges)
    }

    /// Sum rounded extents over `first..end`, with overflow checks.
    fn extent_sum(&mut self, axis: Axis, first: i32, end: i32) -> Result<i32, String> {
        let mut total = 0_i32;
        for i in first..end {
            total = total
                .checked_add(self.rounded_extent(axis, i)?)
                .ok_or("merge extent overflow")?;
        }
        Ok(total)
    }

    /// Full logical rectangle of a merge, relative to its anchor sample.
    fn logical_rect(
        &mut self,
        merge: MergedCell,
        row: &AxisCell,
        col: &AxisCell,
    ) -> Result<PixelRect, String> {
        let x = col
            .start
            .checked_sub(self.extent_sum(Axis::Column, merge.column, col.index)?)
            .ok_or("merge position overflow")?;
        let y = row
            .start
            .checked_sub(self.extent_sum(Axis::Row, merge.row, row.index)?)
            .ok_or("merge position overflow")?;
        let rect = PixelRect {
            top_left: Point { x, y },
            width: self.extent_sum(Axis::Column, merge.column, merge.column + merge.width)?,
            height: self.extent_sum(Axis::Row, merge.row, merge.row + merge.height)?,
        };
        if !rect.is_valid() {
            return Err("merge rectangle overflow".into());
        }
        Ok(rect)
    }

    pub(super) fn paint_merges(
        &mut self,
        geometry: &GridGeometry,
        merges: &[MergedCell],
        scene: &mut GridScene,
    ) -> Result<(), WorksheetCompileError> {
        // Merges cover the completed ordinary-cell passes. Each pane uses the
        // same logical merge rectangle, translated by that pane's axis samples.
        for merge in merges.iter() {
            let range = merge.range();
            for fragment in geometry.fragments(range) {
                let pane = &geometry.panes[fragment.pane];
                let row = pane
                    .rows
                    .iter()
                    .find(|r| r.index == fragment.range.first.row)
                    .expect("fragment row belongs to pane");
                let col = pane
                    .columns
                    .iter()
                    .find(|c| c.index == fragment.range.first.col)
                    .expect("fragment column belongs to pane");
                let logical = self
                    .logical_rect(*merge, row, col)
                    .map_err(|e| self.error(range.first, CellReadOperation::Merges, e))?;
                let mut merged_passes = ScenePasses::default();
                merged_passes.push_clip(pane.clip);
                self.paint(
                    CellPlacement {
                        coordinate: range.first,
                        bounds: logical,
                    },
                    &mut merged_passes,
                    true,
                    None,
                    false,
                    None,
                )?;
                let show_merge_grid = self.show_grid && {
                    let view = self
                        .sources
                        .view(range.first)
                        .expect("merge anchor is read");
                    self.colors
                        .resolve(self.context.workbook, &view.extended.style.fill.color)
                        .is_empty()
                };
                self.paint_merge_borders(pane, range, show_merge_grid, &mut merged_passes);
                merged_passes.pop_clip();
                scene.passes.extend(merged_passes.finish());
            }
        }
        Ok(())
    }

    fn paint_merge_borders(
        &mut self,
        pane: &GridPane,
        range: GridRange,
        show_merge_grid: bool,
        passes: &mut ScenePasses,
    ) {
        let first_row = pane.rows.partition_point(|row| row.index < range.first.row);
        let end_row = pane.rows.partition_point(|row| row.index <= range.last.row);
        let first_col = pane
            .columns
            .partition_point(|col| col.index < range.first.col);
        let end_col = pane
            .columns
            .partition_point(|col| col.index <= range.last.col);
        let columns = &pane.columns[first_col..end_col];

        // An interior row can supply only its left and right perimeter cells.
        // A single-column merge supplies one cell with both edges.
        let left = columns
            .first()
            .filter(|col| col.index == range.first.col)
            .map_or(&[][..], std::slice::from_ref);
        let right = columns
            .last()
            .filter(|col| col.index == range.last.col && col.index != range.first.col)
            .map_or(&[][..], std::slice::from_ref);

        for row in &pane.rows[first_row..end_row] {
            let top = row.index == range.first.row;
            let bottom = row.index == range.last.row;
            let perimeter_columns = if top || bottom {
                [columns, &[]]
            } else {
                [left, right]
            };
            for col in perimeter_columns.into_iter().flatten() {
                let coord = CellCoord {
                    row: row.index,
                    col: col.index,
                };
                let view = self.sources.view(coord).expect("merge perimeter is read");
                let border = &view.extended.style.border;
                let rect = PixelRect::from_axis(row, col);
                let on_left = col.index == range.first.col;
                let on_right = col.index == range.last.col;
                let edges = [
                    (Side::Left, on_left, border.left.as_ref()),
                    (Side::Top, top, border.top.as_ref()),
                    (Side::Right, on_right, border.right.as_ref()),
                    (Side::Bottom, bottom, border.bottom.as_ref()),
                ];
                for (side, on_perimeter, item) in edges {
                    if let (true, Some(item)) = (on_perimeter, item) {
                        paint_border_stroke(
                            &mut passes.border,
                            self.context,
                            &mut self.colors,
                            side.line(rect),
                            item,
                        );
                    }
                }
                if show_merge_grid {
                    // Keep the grid pass in its existing left, right, top, bottom order.
                    let [left, top, right, bottom] = edges;
                    for (side, on_perimeter, item) in [left, right, top, bottom] {
                        if on_perimeter && item.is_none() {
                            passes.grid.stroke_line(
                                side.line(rect),
                                &self.context.theme.grid_color,
                                1.0,
                            );
                        }
                    }
                }
            }
        }
    }
}
