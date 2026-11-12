//! Shared worksheet rendering session and atomic frame publication boundary.
//!
//! The host owns the workbook. Rendering borrows it only while the compiler
//! prepares an owned candidate frame; backends stage that complete frame
//! before the session publishes it.

mod interaction;
mod selection;
pub use iron_canvas_core::navigation::*;
pub use selection::*;
mod overlays;
pub use interaction::{
    AUTOFILL_HANDLE_PX, DisplayCell, FormulaRefHit, HostIntent, PointerAction, RefCorner, RefZone,
};
pub use overlays::{FormulaOverlay, OverlayError, OverlayState};

use std::fmt;

pub use iron_canvas_core::scene::RenderBackend;
use iron_canvas_core::{CanvasTheme, CellCoord};
use iron_canvas_ironcalc::{
    CellReadOperation, WorksheetCompileError, WorksheetCompiler, WorksheetContext,
    WorksheetQueryData, WorksheetViewport,
};
use ironcalc_base::UserModel;

/// Host-provided identity and source revision of the published frame.
/// Rendering always reads current worksheet data. The token records the source
/// context for callers; it does not control preparation or drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RevisionToken {
    pub workbook_id: u64,
    pub revision: u64,
}

/// The worksheet content requested for one complete frame.
///
/// Headers are always visible. Empty overlays give a content-only export.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderRequest {
    pub sheet: u32,
    pub revision: RevisionToken,
    pub viewport: WorksheetViewport,
    pub theme: CanvasTheme,
    pub overlays: OverlayState,
}

/// Query data for the last successfully published frame.
/// Drawing commands end with the render attempt.
#[derive(Debug, Clone, PartialEq)]
pub struct CommittedFrame {
    pub sequence: u64,
    pub sheet: u32,
    pub revision: RevisionToken,
    pub worksheet: WorksheetQueryData,
    pub sheet_id: u32,
    pub viewport: WorksheetViewport,
    pub formula_references: Vec<FormulaOverlay>,
}

/// An error that prevented the candidate frame from being committed.
#[non_exhaustive]
#[derive(Debug)]
pub enum RenderError<E> {
    Preparation(WorksheetCompileError),
    Backend(E),
    SequenceExhausted,
    InvalidOverlay(OverlayError),
}

impl<E: fmt::Display> fmt::Display for RenderError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Preparation(error) => write!(f, "worksheet preparation failed: {error}"),
            Self::Backend(error) => write!(f, "backend frame failed: {error}"),
            Self::InvalidOverlay(error) => write!(f, "invalid overlay: {error}"),
            Self::SequenceExhausted => f.write_str("render frame sequence exhausted"),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for RenderError<E> {}

/// Summary of a successful frame commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderOutcome {
    pub sequence: u64,
    pub sheet: u32,
    pub revision: RevisionToken,
    pub cell_count: usize,
    pub extended_style_reads: usize,
}

/// Owns the current backend and the last successfully committed frame.
pub struct CanvasSession<B> {
    compiler: WorksheetCompiler,
    backend: B,
    committed: Option<CommittedFrame>,
    next_sequence: u64,
}

impl<B: RenderBackend> CanvasSession<B> {
    pub fn new(backend: B) -> Self {
        Self {
            compiler: WorksheetCompiler::new(),
            backend,
            committed: None,
            next_sequence: 1,
        }
    }

    /// Prepare and stage a full candidate before publishing either backend
    /// output or queryable frame data.
    ///
    /// Any preparation or staging error leaves the committed frame unchanged
    /// and does not call the backend's commit operation. A failed backend
    /// commit also preserves the previous frame under the backend contract.
    pub fn render(
        &mut self,
        workbook: &UserModel<'_>,
        request: &RenderRequest,
    ) -> Result<RenderOutcome, RenderError<B::Error>> {
        request
            .overlays
            .validate(request)
            .map_err(RenderError::InvalidOverlay)?;
        let sequence = self.next_sequence;
        let next_sequence = sequence
            .checked_add(1)
            .ok_or(RenderError::SequenceExhausted)?;

        // Prepare from the live model for every request.
        let context = WorksheetContext {
            workbook,
            sheet: request.sheet,
            theme: &request.theme,
        };
        let mut worksheet = self
            .compiler
            .prepare(context, request.viewport, self.backend.metrics())
            .map_err(RenderError::Preparation)?;
        overlays::compose(
            &mut worksheet,
            request.sheet,
            &request.overlays,
            &request.theme,
        );

        // Capture the stable identity before staging. A later sheet reorder
        // cannot make queries for this image identify another worksheet.
        let sheet_id = workbook
            .get_model()
            .workbook
            .worksheet(request.sheet)
            .map_err(|message| {
                RenderError::Preparation(WorksheetCompileError {
                    sheet: request.sheet,
                    cell: CellCoord { row: 1, col: 1 },
                    operation: CellReadOperation::Sheet,
                    message,
                })
            })?
            .sheet_id;

        let outcome = RenderOutcome {
            sequence,
            sheet: request.sheet,
            revision: request.revision,
            cell_count: worksheet.data.cell_count(),
            extended_style_reads: worksheet.extended_style_reads,
        };
        let candidate = CommittedFrame {
            sequence,
            sheet: request.sheet,
            sheet_id,
            revision: request.revision,
            worksheet: worksheet.data,
            viewport: request.viewport,
            formula_references: request.overlays.formula_references.clone(),
        };

        // Stage complete output and release commands before publication.
        // A failure leaves the displayed frame and its query data together.
        let staged = self
            .backend
            .stage_frame(&worksheet.scene)
            .map_err(RenderError::Backend)?;
        drop(worksheet.scene);
        self.backend
            .commit_frame(staged)
            .map_err(RenderError::Backend)?;
        self.committed = Some(candidate);
        self.next_sequence = next_sequence;
        Ok(outcome)
    }

    pub fn committed_frame(&self) -> Option<&CommittedFrame> {
        self.committed.as_ref()
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }
}
