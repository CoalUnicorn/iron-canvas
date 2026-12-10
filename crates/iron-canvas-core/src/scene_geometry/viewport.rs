//! Grid panes and queries in canvas pixels.

use std::rc::Rc;

use crate::{PixelRect, Point, Side};

use super::{AxisBand, AxisCell, CellCoord, GridRange, RangeFragment};

/// One crossing of a row band and a column band. The cell slices are shared
/// with the bands, so a pane costs no copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridPane {
    pub range: GridRange,
    pub clip: PixelRect,
    pub rows: Rc<[AxisCell]>,
    pub columns: Rc<[AxisCell]>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridGeometry {
    pub bounds: PixelRect,
    pub origin: Point,
    pub row_bands: Vec<AxisBand>,
    pub column_bands: Vec<AxisBand>,
    pub panes: Vec<GridPane>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridHit {
    Cell(CellCoord),
    RowHeader(i32),
    ColumnHeader(i32),
    Corner,
}
/// A header edge within the resize hot zone, named by the slot it trails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridResize {
    Row(i32),
    Column(i32),
}
impl GridGeometry {
    pub fn new(
        bounds: PixelRect,
        origin: Point,
        rows: Vec<AxisBand>,
        columns: Vec<AxisBand>,
    ) -> Self {
        let panes = rows
            .iter()
            .flat_map(|r| {
                columns.iter().map(move |c| GridPane {
                    range: GridRange {
                        first: CellCoord {
                            row: r.first_index,
                            col: c.first_index,
                        },
                        last: CellCoord {
                            row: r.last_index,
                            col: c.last_index,
                        },
                    },
                    clip: PixelRect {
                        top_left: Point {
                            x: c.start,
                            y: r.start,
                        },
                        width: c.extent,
                        height: r.extent,
                    },
                    rows: Rc::clone(&r.cells),
                    columns: Rc::clone(&c.cells),
                })
            })
            .filter(|p| p.clip.width > 0 && p.clip.height > 0)
            .collect();
        Self {
            bounds,
            origin,
            row_bands: rows,
            column_bands: columns,
            panes,
        }
    }

    /// Cell-index bounding box of the visible panes.
    ///
    /// Return `None` when no pane shows a cell. The box can include hidden
    /// cells at a band edge and the index gap between a frozen band and the
    /// scrolling band. Empty bands do not hide a later band.
    pub fn cell_bounds(&self) -> Option<GridRange> {
        let first_row = self.row_bands.iter().find_map(|band| band.cells.first())?;
        let last_row = self
            .row_bands
            .iter()
            .rev()
            .find_map(|band| band.cells.last())?;
        let first_column = self
            .column_bands
            .iter()
            .find_map(|band| band.cells.first())?;
        let last_column = self
            .column_bands
            .iter()
            .rev()
            .find_map(|band| band.cells.last())?;
        Some(GridRange {
            first: CellCoord {
                row: first_row.index,
                col: first_column.index,
            },
            last: CellCoord {
                row: last_row.index,
                col: last_column.index,
            },
        })
    }

    pub fn hit_test(&self, point: Point) -> Option<GridHit> {
        if !self.bounds.contains(point) {
            return None;
        }
        let row = slot_at(&self.row_bands, point.y);
        let col = slot_at(&self.column_bands, point.x);
        match (point.x < self.origin.x, point.y < self.origin.y) {
            (true, true) => Some(GridHit::Corner),
            (true, false) => row.map(GridHit::RowHeader),
            (false, true) => col.map(GridHit::ColumnHeader),
            (false, false) => Some(GridHit::Cell(CellCoord {
                row: row?,
                col: col?,
            })),
        }
    }
    pub fn fragments(&self, range: GridRange) -> Vec<RangeFragment> {
        let range = range.normalized();
        self.panes
            .iter()
            .enumerate()
            .filter_map(|(index, pane)| pane.fragment(index, range))
            .collect()
    }

    /// Slot rectangle for one cell in canvas pixels, before pane or viewport
    /// clipping. `None` when the cell is outside every sampled pane — the
    /// address gap between a frozen band and the scrolled-to band, or beyond
    /// the walked extent. A frozen row and a scrolling column resolve through
    /// the pane that owns both.
    pub fn cell_rect(&self, row: i32, col: i32) -> Option<PixelRect> {
        self.cell_rect_and_pane(row, col).map(|(rect, _)| rect)
    }

    fn cell_rect_and_pane(&self, row: i32, col: i32) -> Option<(PixelRect, &GridPane)> {
        self.panes.iter().find_map(|pane| {
            let r = pane.rows.iter().find(|r| r.index == row)?;
            let c = pane.columns.iter().find(|c| c.index == col)?;
            Some((PixelRect::from_axis(r, c), pane))
        })
    }

    /// Canvas-space rect of the scrollable pane: everything past the frozen
    /// bands, running to [`bounds`](Self::bounds). An axis whose frozen band
    /// consumes the whole drawable extent collapses to zero rather than
    /// going negative.
    pub fn scroll_pane_rect(&self) -> PixelRect {
        let x = scroll_start(&self.column_bands, self.origin.x);
        let y = scroll_start(&self.row_bands, self.origin.y);
        PixelRect {
            top_left: Point { x, y },
            width: (self.bounds.right() - x).max(0),
            height: (self.bounds.bottom() - y).max(0),
        }
    }

    /// Bottom-right corner of the range's lower-right slot, not clipped to
    /// the viewport. The host must suppress the handle at the model's last
    /// row/column; core does not know engine bounds.
    pub fn autofill_handle(&self, range: GridRange) -> Option<Point> {
        self.autofill_anchor(range).map(|(corner, _)| corner)
    }

    fn autofill_anchor(&self, range: GridRange) -> Option<(Point, PixelRect)> {
        let range = range.normalized();
        let (rect, pane) = match self.cell_rect_and_pane(range.last.row, range.last.col) {
            Some(cell) => cell,
            None => {
                // A visible corner represents hidden end cells only when
                // both edges reach the end of the range.
                let fragment = self.fragments(range).into_iter().find(|fragment| {
                    fragment.edges[Side::Right.index()] && fragment.edges[Side::Bottom.index()]
                })?;
                (fragment.rect, &self.panes[fragment.pane])
            }
        };
        Some((
            Point {
                x: rect.right(),
                y: rect.bottom(),
            },
            pane.clip,
        ))
    }

    /// Visible part of the handle square that ends at the autofill anchor.
    /// Clip the square to the pane that owns the anchor.
    pub fn autofill_handle_rect(&self, range: GridRange, handle_px: i32) -> Option<PixelRect> {
        if handle_px <= 0 {
            return None;
        }
        let (corner, clip) = self.autofill_anchor(range)?;
        PixelRect {
            top_left: Point {
                x: corner.x.checked_sub(handle_px)?,
                y: corner.y.checked_sub(handle_px)?,
            },
            width: handle_px,
            height: handle_px,
        }
        .intersection(clip)
    }

    /// Header edge within `tolerance` of `point`, named by the slot it trails.
    /// Only the column header strip (`point.y < origin.y`) and row header strip
    /// (`point.x < origin.x`) are considered, mirroring hit-test priority.
    pub fn resize_target(&self, point: Point, tolerance: i32) -> Option<GridResize> {
        if tolerance < 0 || !self.bounds.contains(point) {
            return None;
        }
        if point.y < self.origin.y && point.x >= self.origin.x {
            return boundary(&self.column_bands, point.x, tolerance).map(GridResize::Column);
        }
        if point.x < self.origin.x && point.y >= self.origin.y {
            return boundary(&self.row_bands, point.y, tolerance).map(GridResize::Row);
        }
        None
    }
}
/// Check the frozen band first so its trailing edge has priority at the split.
fn boundary(bands: &[AxisBand], pixel: i32, tolerance: i32) -> Option<i32> {
    for band in bands {
        if let Some(index) = band.trailing_edge_near(pixel, tolerance).ok()? {
            return Some(index);
        }
    }
    None
}
/// Start of the scrolling band, or the end of a fused frozen band.
fn scroll_start(bands: &[AxisBand], origin: i32) -> i32 {
    match bands.iter().find(|b| !b.frozen) {
        Some(band) => band.start,
        None => bands.last().map_or(origin, |band| band.start + band.extent),
    }
}
fn slot_at(bands: &[AxisBand], pixel: i32) -> Option<i32> {
    let band = bands.iter().find(|band| band.contains_pixel(pixel))?;
    band.cell_index_at(pixel)
}

#[cfg(test)]
mod tests;
