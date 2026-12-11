//! Multi-format export backend for `iron-canvas`.
//!
//! Each format lives behind its own feature flag and contributes a
//! `Painter + TextMetrics` adapter plus a scene backend that
//! stages a resolved `GridScene` into a document. The workbook export helpers
//! compose the existing IronCalc compiler with those backends.

pub mod common;
pub mod workbook;

pub use iron_canvas_ironcalc::SheetIndex;
pub use workbook::{CellRange, WorkbookExportError, export_xlsx};

#[cfg(feature = "svg")]
pub use workbook::render_worksheet_svg;

#[cfg(feature = "svg")]
pub mod svg;

#[cfg(feature = "svg")]
pub use svg::{SvgPainter, SvgSceneBackend};

#[cfg(feature = "pdf")]
pub mod pdf;

#[cfg(feature = "pdf")]
pub use pdf::{PdfDocument, PdfPainter, PdfSceneBackend};

#[cfg(any(feature = "svg", feature = "pdf"))]
use iron_canvas_core::scene::{FrameScene, GridScene, SceneClipError};

#[cfg(any(feature = "svg", feature = "pdf"))]
fn checked_combined_scene(frame: &FrameScene<'_>) -> Result<GridScene, SceneClipError> {
    // Combining can discard an off-page overlay or let a clip span the two layers.
    // Check each original layer while its command boundaries are still available.
    frame.grid.validate_clips()?;
    frame.overlay.validate_clips()?;
    Ok(frame.combined())
}
