//! Engine-independent scroll position arithmetic.
//!
//! A scroll position names the first visible cell and the pixel distance
//! removed from the start of that cell. The geometry stays outside this
//! module. Callers supply rounded extents through [`AxisExtents`].

use std::ops::Range;

use crate::scene_geometry::CellCoord;

mod run_axis;

pub use run_axis::{AxisRun, ExtentRun, RunAxis, RunAxisError};

/// A cell origin plus the visible offset inside that cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollPosition {
    pub first_cell: CellCoord,
    /// Pixels removed from the start of the first visible column.
    pub offset_x: i32,
    /// Pixels removed from the start of the first visible row.
    pub offset_y: i32,
}

impl ScrollPosition {
    /// Align the first cell with the pane corner.
    pub const fn aligned(first_cell: CellCoord) -> Self {
        Self {
            first_cell,
            offset_x: 0,
            offset_y: 0,
        }
    }

    /// Clamp both axes to a legal cell and offset.
    pub fn normalized<R: AxisExtents, C: AxisExtents>(
        self,
        extents: ScrollExtents<'_, R, C>,
    ) -> Self {
        let row = extents
            .row_window
            .normalize(self.first_cell.row, self.offset_y, extents.rows);
        let column =
            extents
                .column_window
                .normalize(self.first_cell.col, self.offset_x, extents.columns);
        Self {
            first_cell: CellCoord {
                row: row.first,
                col: column.first,
            },
            offset_x: column.offset,
            offset_y: row.offset,
        }
    }

    /// Move both axes. Positive deltas move content left and up.
    pub fn moved<R: AxisExtents, C: AxisExtents>(
        self,
        delta_x: i32,
        delta_y: i32,
        extents: ScrollExtents<'_, R, C>,
        pane_width: i32,
        pane_height: i32,
    ) -> Self {
        let row = extents.row_window.moved(
            self.first_cell.row,
            self.offset_y,
            delta_y,
            extents.rows,
            pane_height,
        );
        let column = extents.column_window.moved(
            self.first_cell.col,
            self.offset_x,
            delta_x,
            extents.columns,
            pane_width,
        );
        Self {
            first_cell: CellCoord {
                row: row.first,
                col: column.first,
            },
            offset_x: column.offset,
            offset_y: row.offset,
        }
    }
}

/// Legal scrolling indices on one axis. `first` follows the frozen band.
/// The window is empty when `first > last`. A first index of zero also
/// represents an empty window when all `i32::MAX` indices are frozen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollAxisWindow {
    pub first: i32,
    pub last: i32,
}

impl ScrollAxisWindow {
    pub const fn new(first: i32, last: i32) -> Self {
        Self { first, last }
    }

    /// Build the window after `frozen` frozen indices.
    pub const fn after_frozen(frozen: i32, last: i32) -> Self {
        if frozen == i32::MAX && last == i32::MAX {
            // There is no index after the last cell. Keep the last index
            // for normalization and use zero to mark the empty window.
            return Self::new(0, last);
        }
        Self {
            first: frozen.saturating_add(1),
            last,
        }
    }

    pub const fn is_empty(self) -> bool {
        self.first > self.last || (self.first == 0 && self.last == i32::MAX)
    }

    /// Pixels of scrolling content inside this window.
    pub fn scrolling_extent(self, extents: &impl AxisExtents) -> i64 {
        let bounds = self.pixel_bounds(extents);
        (bounds.end - bounds.start).max(0)
    }

    fn pixel_bounds(self, extents: &impl AxisExtents) -> Range<i64> {
        if self.is_empty() {
            return 0..0;
        }
        let start = extents.extent_before(self.first);
        // Use the full extent when there is no index after the last cell.
        let end = match self.last.checked_add(1) {
            Some(next) => extents.extent_before(next),
            None => extents.total_extent(),
        };
        start..end
    }

    /// Clamp a requested axis position to a legal cell and offset.
    ///
    /// A negative offset moves backward across cell boundaries. An offset at
    /// or past the end clamps to the last visible cell. Zero-sized cells are
    /// skipped.
    pub fn normalize(self, first: i32, offset: i32, extents: &impl AxisExtents) -> AxisScroll {
        if self.is_empty() {
            return AxisScroll {
                first: self.last,
                offset: 0,
            };
        }
        let total = self.scrolling_extent(extents);
        if total <= 0 {
            return AxisScroll {
                first: self.first,
                offset: 0,
            };
        }
        let first = first.clamp(self.first, self.last);
        let distance =
            extents.extent_before(first) - extents.extent_before(self.first) + i64::from(offset);
        self.position_at_distance(distance.clamp(0, total - 1), extents)
    }

    /// Move an axis position by a signed pixel delta.
    ///
    /// The escape distance is limited to `[0, max(0, E - P)]`, where `E` is
    /// the scrolling extent and `P` is the pane extent. A zero pane keeps the
    /// position unchanged because a frozen band covers the axis.
    pub fn moved(
        self,
        first: i32,
        offset: i32,
        delta: i32,
        extents: &impl AxisExtents,
        pane: i32,
    ) -> AxisScroll {
        let current = self.normalize(first, offset, extents);
        if self.is_empty() || pane <= 0 {
            return current;
        }
        let total = self.scrolling_extent(extents);
        if total <= 0 {
            return current;
        }
        let max_distance = (total - i64::from(pane)).max(0);
        let distance = (extents.extent_before(current.first) - extents.extent_before(self.first)
            + i64::from(current.offset))
        .saturating_add(i64::from(delta))
        .clamp(0, max_distance);
        self.position_at_distance(distance, extents)
    }

    /// Find the cell and offset at a pixel distance from the start of the window.
    ///
    /// If the lookup has no cell, return the first window index at offset zero.
    /// When all `i32::MAX` indices are frozen, return the last index.
    pub fn position_at_distance(self, distance: i64, extents: &impl AxisExtents) -> AxisScroll {
        match extents.locate(distance, self) {
            Some((first, offset)) => AxisScroll { first, offset },
            None => AxisScroll {
                first: if self.first == 0 && self.is_empty() {
                    self.last
                } else {
                    self.first
                },
                offset: 0,
            },
        }
    }

    /// Apply the pane end limit without new input.
    pub fn clamp_end(
        self,
        first: i32,
        offset: i32,
        extents: &impl AxisExtents,
        pane: i32,
    ) -> AxisScroll {
        self.moved(first, offset, 0, extents, pane)
    }
}

/// A normalized position on one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxisScroll {
    pub first: i32,
    pub offset: i32,
}

/// Rounded extents and prefix sums for every index of one axis.
///
/// Indices are one-based and inclusive. `extent` returns zero for a hidden
/// index. `extent_before` returns the sum before `index`, so it can span many
/// cells without a per-index loop. Past the last index, this sum is the total
/// extent. `locate` returns the cell that contains a distance inside `window`.
/// The distance is relative to `window.first`.
pub trait AxisExtents {
    fn default_extent(&self) -> i32;
    fn extent(&self, index: i32) -> i32;
    fn extent_before(&self, index: i32) -> i64;
    fn total_extent(&self) -> i64;
    fn locate(&self, distance: i64, window: ScrollAxisWindow) -> Option<(i32, i32)>;
}

/// Borrowed extents and legal windows for both scroll axes.
///
/// The four inputs always travel together. This value prevents a row extent
/// from reaching a column call and keeps two-axis calls short.
pub struct ScrollExtents<'a, R: AxisExtents, C: AxisExtents> {
    pub rows: &'a R,
    pub row_window: ScrollAxisWindow,
    pub columns: &'a C,
    pub column_window: ScrollAxisWindow,
}

impl<'a, R: AxisExtents, C: AxisExtents> ScrollExtents<'a, R, C> {
    pub fn new(
        rows: &'a R,
        row_window: ScrollAxisWindow,
        columns: &'a C,
        column_window: ScrollAxisWindow,
    ) -> Self {
        Self {
            rows,
            row_window,
            columns,
            column_window,
        }
    }
}

impl<'a, R: AxisExtents, C: AxisExtents> Clone for ScrollExtents<'a, R, C> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<R: AxisExtents, C: AxisExtents> Copy for ScrollExtents<'_, R, C> {}

#[cfg(test)]
mod tests;
