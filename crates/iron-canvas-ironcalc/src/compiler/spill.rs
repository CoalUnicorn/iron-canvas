//! Bounded worksheet text spill. Geometry and paint remain separate.

use super::*;
use crate::MergeRange;
use iron_canvas_core::{Axis, scene_geometry::AxisCell};
use ironcalc_base::types::{Cell, HorizontalAlignment, Worksheet};
use std::collections::HashMap;

/// Stored-cell facts from an engine worksheet.
pub(super) trait WorksheetCells {
    /// Stored kind of `cell`, or `None` for an empty cell.
    fn occupied_kind(&self, cell: CellCoord) -> Option<CellType>;
}

impl WorksheetCells for Worksheet {
    fn occupied_kind(&self, cell: CellCoord) -> Option<CellType> {
        self.cell(cell.row, cell.col).and_then(|value| {
            if matches!(value.as_ref(), Cell::EmptyCell { .. }) {
                None
            } else {
                Some(value.get_type())
            }
        })
    }
}

/// Maximum logical column distance for a source or a neighbor search.
pub(super) const COLUMN_LIMIT: usize = 64;

pub(super) struct SpillSource {
    pub placement: CellPlacement,
    pub clip: PixelRect,
    ink_left: f64,
    ink_right: f64,
    /// Index of the measured text in [`SpillPlan::texts`].
    text: usize,
}

/// One text layout measured while planning, kept for the paint pass.
pub(super) struct PlannedText {
    coordinate: CellCoord,
    cached: text::CachedTextLayout,
}

#[derive(Default)]
pub(super) struct SpillPlan {
    pub sources: Vec<SpillSource>,
    texts: Vec<PlannedText>,
}

impl SpillPlan {
    /// Measured text for one source.
    pub(super) fn source_text(&self, source: &SpillSource) -> &text::CachedTextLayout {
        &self.texts[source.text].cached
    }

    /// Visit sources and text in the ascending column order of one row.
    pub fn cursor(&self) -> SpillCursor<'_> {
        SpillCursor {
            sources: &self.sources,
            texts: &self.texts,
            source: 0,
            ink: 0,
            text: 0,
        }
    }
}

/// Ordered lookup for one painted row.
///
/// Sources use one source per column and paint visits columns in order.
/// Conflicting spills are removed before paint, so the remaining ink intervals
/// are disjoint and ordered. Both cursors advance and never restart.
pub(super) struct SpillCursor<'a> {
    sources: &'a [SpillSource],
    texts: &'a [PlannedText],
    source: usize,
    ink: usize,
    text: usize,
}

impl<'a> SpillCursor<'a> {
    pub fn clip(&mut self, column: i32) -> Option<PixelRect> {
        while self
            .sources
            .get(self.source)
            .is_some_and(|source| source.placement.coordinate.col < column)
        {
            self.source += 1;
        }
        self.sources
            .get(self.source)
            .filter(|source| source.placement.coordinate.col == column)
            .map(|source| source.clip)
    }

    pub fn hides_grid(&mut self, x: i32) -> bool {
        let x = f64::from(x);
        while self
            .sources
            .get(self.ink)
            .is_some_and(|source| source.ink_right <= x)
        {
            self.ink += 1;
        }
        self.sources
            .get(self.ink)
            .is_some_and(|source| source.ink_left < x && x < source.ink_right)
    }

    pub fn text(&mut self, column: i32) -> Option<&'a text::CachedTextLayout> {
        while self
            .texts
            .get(self.text)
            .is_some_and(|text| text.coordinate.col < column)
        {
            self.text += 1;
        }
        self.texts
            .get(self.text)
            .filter(|text| text.coordinate.col == column)
            .map(|text| &text.cached)
    }
}

/// Column span of one merge on one visible row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ColumnSpan {
    first: i32,
    last: i32,
}

impl ColumnSpan {
    fn contains(self, column: i32) -> bool {
        (self.first..=self.last).contains(&column)
    }
}

/// Merged column spans on one visible row, sorted by first column.
#[derive(Default)]
pub(super) struct MergedColumns {
    spans: Vec<ColumnSpan>,
}

impl MergedColumns {
    /// Whether `column` lies inside any merge on this row.
    fn contains(&self, column: i32) -> bool {
        self.spans.iter().any(|span| span.contains(column))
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
    pub(super) fn new(merges: &[MergedCell], bounds: Option<GridRange>) -> Self {
        let Some(bounds) = bounds else {
            return Self::default();
        };
        let mut rows: HashMap<i32, MergedColumns> = HashMap::new();
        for merge in merges {
            let range = merge.range();
            let first = range.first.row.max(bounds.first.row);
            let last = range.last.row.min(bounds.last.row);
            if first > last {
                continue;
            }
            let span = ColumnSpan {
                first: range.first.col,
                last: range.last.col,
            };
            for row in first..=last {
                rows.entry(row).or_default().spans.push(span);
            }
        }
        for columns in rows.values_mut() {
            columns.spans.sort_unstable_by_key(|span| span.first);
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

impl CellView<'_> {
    /// Whether the view paints a graphic that occupies its bounds.
    fn has_graphics(self) -> bool {
        self.extended.icon.is_some()
            || self.extended.data_bar.is_some()
            || self.extended.rating.is_some()
    }

    /// Whether the view can supply horizontal spill text.
    fn can_spill(self) -> bool {
        matches!(self.kind, CellKind::Text)
            && !self.value.is_empty()
            && !self.has_graphics()
            && self
                .extended
                .style
                .alignment
                .as_ref()
                .is_none_or(|alignment| {
                    !alignment.wrap_text
                        && matches!(
                            alignment.horizontal,
                            HorizontalAlignment::General
                                | HorizontalAlignment::Left
                                | HorizontalAlignment::Right
                                | HorizontalAlignment::Center
                        )
                })
    }
}

impl Attempt<'_, '_> {
    /// Whether a cell blocks horizontal text spill. Fills and borders paint
    /// before text, so they do not occupy an empty cell. A merged cell and a
    /// graphic do block the text.
    fn blocker(&self, cell: CellCoord, merges: &MergedColumns) -> bool {
        let view = self.sources.view(cell).expect("spill cells are read");
        // Fill and border prerequisites are resolved elsewhere. Only the
        // occupancy, merge, and graphic facts can stop text from spilling.
        merges.contains(cell.col) || view.occupied || view.has_graphics()
    }

    /// Find the nearest occupied cell outside one pane edge. Only an eligible
    /// text source can make the intervening styles relevant to this frame.
    fn outside_source(
        &mut self,
        row: &AxisCell,
        edge: &AxisCell,
        direction: i32,
        limits: (i32, i32),
        merges: &MergedColumns,
    ) -> Result<Vec<AxisCell>, WorksheetCompileError> {
        let edge_cell = CellCoord {
            row: row.index,
            col: edge.index,
        };
        // The planner no longer reads the whole row first. Read the edge cell
        // before `blocker` inspects it.
        self.read(edge_cell)?;
        if self.blocker(edge_cell, merges) {
            return Ok(Vec::new());
        }
        let mut cells = Vec::new();
        let mut previous = *edge;
        let sheet = self.worksheet(edge_cell)?;
        for _ in 0..COLUMN_LIMIT {
            let index = previous.index + direction;
            if !(limits.0..=limits.1).contains(&index) {
                break;
            }
            let coordinate = CellCoord {
                row: row.index,
                col: index,
            };
            if merges.contains(coordinate.col) {
                break;
            }
            let width = self
                .extent(Axis::Column, index)
                .map_err(|e| self.error(coordinate, CellReadOperation::ColumnWidth, e))?;
            let width = width as i32;
            if width <= 0 {
                break;
            }
            let start = if direction < 0 {
                previous.start.checked_sub(width)
            } else {
                previous.start.checked_add(previous.extent)
            };
            let Some(start) = start.filter(|start| start.checked_add(width).is_some()) else {
                break;
            };
            let column = AxisCell {
                index,
                start,
                extent: width,
            };
            cells.push(column);
            match sheet.occupied_kind(coordinate) {
                None => previous = column,
                Some(CellType::Text) => {
                    self.read(coordinate)?;
                    if self
                        .sources
                        .view(coordinate)
                        .expect("spill cell is read")
                        .can_spill()
                    {
                        if direction < 0 {
                            cells.reverse();
                        }
                        return Ok(cells);
                    }
                    break;
                }
                Some(_) => break,
            }
        }
        Ok(Vec::new())
    }

    /// Return whether the row can hold a spill source. Blocks answer this
    /// without reading cells. The fallback reads the visible cells once.
    fn row_has_text(
        &mut self,
        row: i32,
        visible: &[AxisCell],
    ) -> Result<bool, WorksheetCompileError> {
        if let Some(has_text) = self.sources.blocks.row_has_text(row) {
            return Ok(has_text);
        }
        let mut has_text = false;
        for column in visible {
            let coordinate = CellCoord {
                row,
                col: column.index,
            };
            self.read(coordinate)?;
            has_text |= !self
                .sources
                .view(coordinate)
                .expect("visible cell is read")
                .value
                .is_empty();
        }
        Ok(has_text)
    }

    /// Expand one overflowing text over its unoccupied neighbors and clip the
    /// result to the pane. Return the clip bounds and the visible ink span.
    fn source_clip(
        &self,
        index: usize,
        (ink_left, ink_right): (f64, f64),
        columns: &[AxisCell],
        row: &AxisCell,
        pane_clip: PixelRect,
        merges: &MergedColumns,
    ) -> Option<(i32, i32, f64, f64)> {
        let mut left = index;
        let mut right = index;
        while left > 0 && index - left < COLUMN_LIMIT && ink_left < f64::from(columns[left].start) {
            let next = &columns[left - 1];
            if next.index + 1 != columns[left].index
                || self.blocker(
                    CellCoord {
                        row: row.index,
                        col: next.index,
                    },
                    merges,
                )
            {
                break;
            }
            left -= 1;
        }
        while right + 1 < columns.len()
            && right - index < COLUMN_LIMIT
            && ink_right > f64::from(columns[right].start + columns[right].extent)
        {
            let next = &columns[right + 1];
            if next.index != columns[right].index + 1
                || self.blocker(
                    CellCoord {
                        row: row.index,
                        col: next.index,
                    },
                    merges,
                )
            {
                break;
            }
            right += 1;
        }
        if left == index && right == index {
            return None;
        }
        let x1 = columns[left].start.max(pane_clip.left());
        let x2 = (columns[right].start + columns[right].extent).min(pane_clip.right());
        if x1 >= x2 || ink_right <= f64::from(x1) || ink_left >= f64::from(x2) {
            return None;
        }
        Some((
            x1,
            x2,
            ink_left.max(f64::from(x1)),
            ink_right.min(f64::from(x2)),
        ))
    }

    /// Resolve each row before paint. Hidden-index gaps are hard boundaries.
    /// The measured text is kept for the paint pass, so one row pays one
    /// layout per eligible cell.
    pub(super) fn plan_spill(
        &mut self,
        row: &AxisCell,
        visible: &[AxisCell],
        pane_clip: PixelRect,
        limits: (i32, i32),
        merges: &MergedColumns,
    ) -> Result<SpillPlan, WorksheetCompileError> {
        let (Some(first), Some(last)) = (visible.first(), visible.last()) else {
            return Ok(SpillPlan::default());
        };
        let left = self.outside_source(row, first, -1, limits, merges)?;
        let right = self.outside_source(row, last, 1, limits, merges)?;
        // Both blocked edges admit no offscreen source. A block row without a
        // text-kind cell cannot supply one either, so skip the row layouts.
        let has_text = if left.is_empty() && right.is_empty() {
            self.row_has_text(row.index, visible)?
        } else {
            true
        };
        if !has_text {
            return Ok(SpillPlan::default());
        }
        let mut columns = left;
        columns.extend_from_slice(visible);
        columns.extend(right);
        // Neighbor blockers read cells before and after the current column,
        // so read the whole span before any layout.
        for column in &columns {
            self.read(CellCoord {
                row: row.index,
                col: column.index,
            })?;
        }

        let mut plan = SpillPlan::default();
        let mut visible_at = 0;
        for (index, column) in columns.iter().enumerate() {
            let coordinate = CellCoord {
                row: row.index,
                col: column.index,
            };
            let view = self.sources.view(coordinate).expect("spill cell is read");
            if !view.can_spill() || merges.contains(coordinate.col) || row.extent < 10 {
                continue;
            }
            while visible
                .get(visible_at)
                .is_some_and(|cell| cell.index < column.index)
            {
                visible_at += 1;
            }
            let is_visible = visible
                .get(visible_at)
                .is_some_and(|cell| cell.index == column.index);
            let rect = PixelRect {
                top_left: iron_canvas_core::Point {
                    x: column.start,
                    y: row.start,
                },
                width: column.extent,
                height: row.extent,
            };
            let layout = self.fonts.layout(
                self.metrics,
                &view.extended.style,
                view.kind,
                view.value,
                rect,
                &mut self.lines,
            );
            let source = if layout.overflows {
                let ink_left = self
                    .lines
                    .iter()
                    .map(|line| line.center_x - line.width / 2.0)
                    .fold(f64::INFINITY, f64::min);
                let ink_right = self
                    .lines
                    .iter()
                    .map(|line| line.center_x + line.width / 2.0)
                    .fold(f64::NEG_INFINITY, f64::max);
                if !ink_left.is_finite() || !ink_right.is_finite() {
                    None
                } else {
                    self.source_clip(
                        index,
                        (ink_left, ink_right),
                        &columns,
                        row,
                        pane_clip,
                        merges,
                    )
                }
            } else {
                None
            };

            // Keep the layout for paint. Offscreen cells that reach the pane
            // are sources; other offscreen cells are never painted.
            let needs_text = is_visible || source.is_some();
            let text_index = plan.texts.len();
            if needs_text {
                plan.texts.push(PlannedText {
                    coordinate,
                    cached: text::CachedTextLayout {
                        layout,
                        lines: std::mem::take(&mut self.lines),
                    },
                });
            }
            if let Some((x1, x2, ink_left, ink_right)) = source {
                plan.sources.push(SpillSource {
                    placement: CellPlacement {
                        coordinate,
                        bounds: rect,
                    },
                    clip: PixelRect {
                        top_left: iron_canvas_core::Point {
                            x: x1,
                            y: rect.top(),
                        },
                        width: x2 - x1,
                        height: rect.height,
                    },
                    ink_left,
                    ink_right,
                    text: text_index,
                });
            }
        }
        // Occupied cells separate sources, so only adjacent spill intervals can
        // meet. Disable both competing spills before emitting any paint.
        let mut conflicts = vec![false; plan.sources.len()];
        for (index, pair) in plan.sources.windows(2).enumerate() {
            if pair[0].ink_right > pair[1].ink_left {
                conflicts[index] = true;
                conflicts[index + 1] = true;
            }
        }
        let mut index = 0;
        plan.sources.retain(|_| {
            let keep = !conflicts[index];
            index += 1;
            keep
        });
        Ok(plan)
    }
}
