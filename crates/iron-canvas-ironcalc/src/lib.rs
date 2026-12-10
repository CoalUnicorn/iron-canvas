//! Read-only IronCalc worksheet compiler for resolved core scenes.
//!
//! The compiler reads a borrowed [`UserModel`](ironcalc_base::UserModel) and
//! lowers each cell into generic scene primitives: styles, conditional
//! formatting, borders, text, links, and merges. No legacy model adapter is
//! involved.

pub mod autofit;
pub mod axis_sizes;
pub mod compiler;
mod selection;
mod sheet;

pub use selection::{
    AreaId, SELECTION_LIMIT, SelectionArea, SelectionError, SelectionKind, SelectionMode,
    SelectionOperation, SelectionSnapshot, SelectionTarget, SheetRef,
};
pub use sheet::{SheetId, SheetIndex};

/// Highest valid worksheet row index.
///
/// The pinned engine keeps its dimension limits private. The adapter publishes
/// these limits next to the engine pin.
pub const LAST_ROW: i32 = 1_048_576;

/// Highest valid worksheet column index. See [`LAST_ROW`].
pub const LAST_COLUMN: i32 = 16_384;

pub use axis_sizes::{Axis, AxisRun, AxisSizeError, AxisSizes, SizeRun, WorksheetAxes};

pub use compiler::{
    CellPlacement, CellReadOperation, CfDataBarPaint, CfDecorationPaint, CfIconPaint,
    CfRatingPaint, FrozenAxes, HeaderLayout, MergeRange, PreparedWorksheet, ScrollPosition,
    ScrollablePane, WorksheetCompileError, WorksheetCompiler, WorksheetContext, WorksheetQueryData,
    WorksheetViewport,
};

#[cfg(test)]
mod test;
#[cfg(test)]
mod test_utils;
