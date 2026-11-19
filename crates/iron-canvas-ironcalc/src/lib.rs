//! Read-only IronCalc worksheet compiler for resolved core scenes.
//!
//! The compiler reads a borrowed [`UserModel`](ironcalc_base::UserModel) and
//! lowers each cell into generic scene primitives: styles, conditional
//! formatting, borders, text, links, and merges. No legacy model adapter is
//! involved.

use iron_canvas_core::scene_geometry::{CellCoord, GridRange};
use ironcalc_base::types::MergedCell;

pub mod autofit;
pub mod axis_sizes;
pub mod compiler;
mod sheet;

pub use sheet::{SheetId, SheetIndex};

/// Highest valid worksheet row index.
///
/// The pinned engine keeps its dimension limits private. The adapter publishes
/// these limits next to the engine pin.
pub const LAST_ROW: i32 = 1_048_576;

/// Highest valid worksheet column index. See [`LAST_ROW`].
pub const LAST_COLUMN: i32 = 16_384;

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

pub use axis_sizes::{Axis, AxisRun, AxisSizeError, AxisSizes, SizeRun, WorksheetAxes};

pub use compiler::{
    CellPlacement, CellReadOperation, CfDataBarPaint, CfDecorationPaint, CfIconPaint,
    CfRatingPaint, FrozenAxes, PreparedWorksheet, ScrollPosition, WorksheetCompileError,
    WorksheetCompiler, WorksheetContext, WorksheetQueryData, WorksheetViewport,
};

#[cfg(test)]
mod test;
#[cfg(test)]
mod test_utils;
