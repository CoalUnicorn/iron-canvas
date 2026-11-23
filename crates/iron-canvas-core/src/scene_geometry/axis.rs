use crate::{PixelRect, Point};

/// The row or column dimension of the grid.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Axis {
    Row,
    Column,
}

/// Position and extent of one sampled row or column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxisCell {
    pub index: i32,
    pub start: i32,
    pub extent: i32,
}

impl PixelRect {
    /// Build a cell rectangle from its row and column slots.
    pub fn from_axis(row: &AxisCell, col: &AxisCell) -> Self {
        Self {
            top_left: Point {
                x: col.start,
                y: row.start,
            },
            width: col.extent,
            height: row.extent,
        }
    }
}
