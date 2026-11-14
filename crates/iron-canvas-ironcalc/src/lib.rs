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

/// Range of a merged-cell record, from its first cell to its last cell.
pub fn merge_range(merge: MergedCell) -> GridRange {
    GridRange {
        first: CellCoord {
            row: merge.row,
            col: merge.column,
        },
        last: CellCoord {
            row: merge.last_row(),
            col: merge.last_column(),
        },
    }
}

pub use axis_sizes::{
    Axis, AxisRun, AxisSizeError, AxisSizes, SizeRun, WorksheetAxes, get_column_sizes,
    get_row_sizes,
};

pub use compiler::{
    CellPlacement, CellReadOperation, CfDataBarPaint, CfDecorationPaint, CfIconPaint,
    CfRatingPaint, FrozenAxes, PreparedWorksheet, ScrollPosition, WorksheetCompileError,
    WorksheetCompiler, WorksheetContext, WorksheetQueryData, WorksheetViewport,
};

#[cfg(test)]
mod test;
#[cfg(test)]
mod test_utils;
