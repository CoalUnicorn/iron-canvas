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

use iron_canvas_core::CanvasTheme;
pub use iron_canvas_core::scene::RenderBackend;
use iron_canvas_core::text_shaper::{TextLayoutCache, TextMetricsKey, TextShaper};
use iron_canvas_ironcalc::{
    PreparedWorksheet, WorksheetAxes, WorksheetAxesInput, WorksheetCompileError, WorksheetCompiler,
    WorksheetContext, WorksheetReuse, WorksheetViewport,
};
use ironcalc_base::UserModel;

/// Host-provided identity and source revision of the published frame.
/// Rendering always reads current worksheet data. The token records the source
/// context for callers; it does not control reuse.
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

/// Fully prepared, owned worksheet content for a single render attempt.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedWorksheetFrame {
    pub sequence: u64,
    pub sheet: u32,
    pub revision: RevisionToken,
    pub worksheet: PreparedWorksheet,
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

/// Query data and input from the last successful publication.
struct Committed {
    frame: PreparedWorksheetFrame,
    request: RenderRequest,
}

/// Owns the current backend and the last successfully committed frame.
pub struct CanvasSession<B> {
    compiler: WorksheetCompiler,
    backend: B,
    committed: Option<Committed>,
    next_sequence: u64,
    axes: Option<std::rc::Rc<WorksheetAxes>>,
}

impl<B: RenderBackend> CanvasSession<B> {
    pub fn new(backend: B) -> Self {
        Self {
            compiler: WorksheetCompiler::new(),
            backend,
            committed: None,
            next_sequence: 1,
            axes: None,
        }
    }

    /// Supply prepared axes for later frame attempts.
    ///
    /// Axes must carry an `AxesScope`. The compiler validates it against each
    /// request's workbook, stable sheet ID, and content revision.
    pub fn set_axes(&mut self, axes: Option<std::rc::Rc<WorksheetAxes>>) {
        self.axes = axes;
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

        // Prepare from the live model for every request. Temporary layout storage
        // has zero capacity so an earlier measurement cannot supply this frame.
        let mut layouts = TextLayoutCache::new(0, 0);
        let mut shaper = TextShaper::new(
            self.backend.metrics(),
            TextMetricsKey::new(0, 0),
            &mut layouts,
        );
        let context = WorksheetContext {
            workbook,
            sheet: request.sheet,
            theme: &request.theme,
        };
        let axes = self.axes.as_deref().map(|axes| WorksheetAxesInput {
            axes,
            workbook_id: request.revision.workbook_id,
            revision: request.revision.revision,
        });
        let mut worksheet = self
            .compiler
            .prepare_with_shaper(
                context,
                request.viewport,
                &mut shaper,
                WorksheetReuse {
                    axes,
                    ..WorksheetReuse::default()
                },
            )
            .map_err(RenderError::Preparation)?;
        overlays::compose(
            &mut worksheet,
            request.sheet,
            &request.overlays,
            &request.theme,
        );

        // Draw separately before publication. Queries continue to describe the
        // displayed frame if either backend operation fails.
        let staged = self
            .backend
            .stage_frame(&worksheet.scene)
            .map_err(RenderError::Backend)?;
        self.backend
            .commit_frame(staged)
            .map_err(RenderError::Backend)?;
        let outcome = RenderOutcome {
            sequence,
            sheet: request.sheet,
            revision: request.revision,
            cell_count: worksheet.cell_count(),
            extended_style_reads: worksheet.extended_style_reads,
        };
        self.committed = Some(Committed {
            frame: PreparedWorksheetFrame {
                sequence,
                sheet: request.sheet,
                revision: request.revision,
                worksheet,
            },
            request: request.clone(),
        });
        self.next_sequence = next_sequence;
        Ok(outcome)
    }

    /// Clear backend measurements after a font change.
    pub fn invalidate(&mut self) {
        self.backend.invalidate_metrics();
    }

    /// Drop caller-supplied axes after a worksheet dimension change.
    pub fn invalidate_content(&mut self) {
        self.axes = None;
    }

    pub fn committed_frame(&self) -> Option<&PreparedWorksheetFrame> {
        self.committed.as_ref().map(|committed| &committed.frame)
    }

    pub(crate) fn committed_request(&self) -> Option<&RenderRequest> {
        self.committed.as_ref().map(|committed| &committed.request)
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        self.invalidate();
        &mut self.backend
    }
}
