//! Fixtures shared by the tests of this crate.
//!
//! The helpers keep one deterministic text metric, one viewport constructor,
//! and one compiler entry point. Tests supply only the workbook and the
//! viewport values that matter for their case.

use crate::{
    PreparedWorksheet, SheetIndex, WorksheetCompileError, WorksheetCompiler, WorksheetContext,
    WorksheetViewport,
};
use iron_canvas_core::{
    CanvasTheme, CellCoord,
    painter::{FontMetrics, TextMetrics},
};
use ironcalc_base::{UserModel, expressions::types::Area, types as ic};

/// Ascending, descending, and line-gap extents used by the font tests.
pub const FONT_METRICS: FontMetrics = FontMetrics {
    ascent: 13.0,
    descent: 5.0,
    line_gap: 3.0,
};

/// Deterministic text metrics: one fixed advance per character.
#[derive(Debug, Clone, Copy)]
pub struct Metrics {
    char_width: f64,
    font_metrics: Option<FontMetrics>,
}

impl Metrics {
    /// Width-only metrics. The layout uses its size fallback for font extents.
    pub const fn new(char_width: f64) -> Self {
        Self {
            char_width,
            font_metrics: None,
        }
    }

    /// Metrics with explicit font extents.
    pub const fn with_font_metrics(char_width: f64, font_metrics: FontMetrics) -> Self {
        Self {
            char_width,
            font_metrics: Some(font_metrics),
        }
    }
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new(10.0)
    }
}

impl TextMetrics for Metrics {
    fn measure_text_width(&self, text: &str, _: &str) -> f64 {
        text.chars().count() as f64 * self.char_width
    }

    fn font_metrics(&self, _: &str) -> Option<FontMetrics> {
        self.font_metrics
    }
}

/// One-cell or multi-cell range on sheet 0.
pub fn area(row: i32, column: i32, width: i32, height: i32) -> Area {
    Area {
        sheet: 0,
        row,
        column,
        width,
        height,
    }
}

/// External link with no tooltip.
pub fn external_link(target: &str) -> ic::Link {
    ic::Link::External {
        target: target.to_string(),
        tooltip: None,
    }
}

/// Aligned viewport at zero pixel offset.
pub fn viewport(row: i32, col: i32, width: i32, height: i32) -> WorksheetViewport {
    WorksheetViewport::aligned(CellCoord { row, col }, width, height)
}

/// Compile sheet 0 with the light theme.
pub fn prepare(
    workbook: &UserModel<'_>,
    viewport: WorksheetViewport,
    metrics: &dyn TextMetrics,
) -> PreparedWorksheet {
    try_prepare(workbook, viewport, metrics).expect("worksheet preparation")
}

/// Compile one sheet with an explicit theme.
pub fn prepare_with(
    workbook: &UserModel<'_>,
    sheet: SheetIndex,
    theme: &CanvasTheme,
    viewport: WorksheetViewport,
    metrics: &dyn TextMetrics,
) -> PreparedWorksheet {
    try_prepare_with(workbook, sheet, theme, viewport, metrics).expect("worksheet preparation")
}

/// Compile sheet 0 with the light theme and return a preparation error.
pub fn try_prepare(
    workbook: &UserModel<'_>,
    viewport: WorksheetViewport,
    metrics: &dyn TextMetrics,
) -> Result<PreparedWorksheet, WorksheetCompileError> {
    try_prepare_with(
        workbook,
        SheetIndex::new(0),
        &CanvasTheme::light(),
        viewport,
        metrics,
    )
}

/// Compile one sheet with an explicit theme and return a preparation error.
pub fn try_prepare_with(
    workbook: &UserModel<'_>,
    sheet: SheetIndex,
    theme: &CanvasTheme,
    viewport: WorksheetViewport,
    metrics: &dyn TextMetrics,
) -> Result<PreparedWorksheet, WorksheetCompileError> {
    WorksheetCompiler::new().prepare(
        WorksheetContext {
            workbook,
            sheet,
            theme,
        },
        viewport,
        metrics,
    )
}
