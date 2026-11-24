//! Shared worksheet rendering session and atomic frame publication boundary.
//!
//! The host owns the workbook. Rendering borrows it only while the compiler
//! prepares an owned candidate frame; backends stage that complete frame
//! before the session publishes it.
//!
//! A frame has two layers. The grid layer holds persistent worksheet content.
//! The overlay layer holds transient selection, clipboard, and formula paint.
//! The session keeps the grid layer until one of its inputs changes, so an
//! overlay-only change prepares and draws no worksheet content.

mod interaction;
pub use iron_canvas_core::navigation::*;
pub use iron_canvas_ironcalc::{
    AreaId, SELECTION_LIMIT, SelectionArea, SelectionError, SelectionKind, SelectionMode,
    SelectionOperation, SelectionSnapshot, SelectionTarget, SheetId, SheetIndex, SheetRef,
};
mod overlays;
pub use interaction::{AUTOFILL_HANDLE_PX, DisplayCell, FormulaRefHit, HostIntent, PointerAction};
pub use iron_canvas_core::scene_geometry::{RefCorner, RefZone};
pub use overlays::{
    FormulaOverlay, FormulaRefColor, FormulaRefColorError, OverlayError, OverlayState,
};

use std::fmt;
use std::rc::Rc;

pub use iron_canvas_core::scene::{FrameChange, FrameScene, RenderBackend};
use iron_canvas_core::{CanvasTheme, CellCoord, GridThemeKey, OverlayThemeKey, scene::GridScene};
use iron_canvas_ironcalc::{
    CellReadOperation, ScrollablePane, WorksheetCompileError, WorksheetCompiler, WorksheetContext,
    WorksheetQueryData, WorksheetViewport,
};
use ironcalc_base::UserModel;

/// Host-provided identity and source revision of the published frame.
///
/// The token is part of the grid input key. A change to either field prepares
/// the worksheet again. Keep the token unchanged for a change that affects
/// only overlay paint.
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
    pub sheet: SheetIndex,
    pub revision: RevisionToken,
    pub viewport: WorksheetViewport,
    pub theme: CanvasTheme,
    pub overlays: OverlayState,
}

impl RenderRequest {
    /// Worksheet identity of this request. The source revision stays separate.
    pub const fn sheet_ref(&self) -> SheetRef {
        SheetRef::new(self.revision.workbook_id, self.sheet)
    }
}

/// Query data for the last successfully published frame.
/// Drawing commands end with the render attempt.
#[derive(Debug, Clone, PartialEq)]
pub struct CommittedFrame {
    pub sequence: u64,
    pub sheet: SheetIndex,
    pub revision: RevisionToken,
    pub worksheet: Rc<WorksheetQueryData>,
    pub sheet_id: SheetId,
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
    StaleCandidate,
    CandidateHasNoPixels,
}

impl<E: fmt::Display> fmt::Display for RenderError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Preparation(error) => write!(f, "worksheet preparation failed: {error}"),
            Self::Backend(error) => write!(f, "backend frame failed: {error}"),
            Self::InvalidOverlay(error) => write!(f, "invalid overlay: {error}"),
            Self::SequenceExhausted => f.write_str("render frame sequence exhausted"),
            Self::StaleCandidate => f.write_str("render frame candidate is stale"),
            Self::CandidateHasNoPixels => f.write_str("render frame candidate has no pixel update"),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for RenderError<E> {}

/// Summary of a successful frame commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderOutcome {
    pub sequence: u64,
    pub sheet: SheetIndex,
    pub revision: RevisionToken,
    pub cell_count: usize,
    /// Cells whose style and text were read during this attempt. Zero when the
    /// retained grid layer was reused. A cells block resolves each shared
    /// style once.
    pub extended_style_reads: usize,
    /// True when the attempt published the retained grid layer unchanged.
    pub grid_reused: bool,
}

/// Inputs that select and draw the grid layer.
#[derive(Clone, PartialEq)]
struct GridKey {
    sheet: SheetIndex,
    sheet_id: SheetId,
    revision: RevisionToken,
    viewport: WorksheetViewport,
    theme: GridThemeKey,
}

/// Inputs that draw the overlay layer. Grid geometry comes from the grid key.
#[derive(Clone, PartialEq)]
struct OverlayKey {
    overlays: OverlayState,
    theme: OverlayThemeKey,
}

/// Prepared grid content kept until one of its inputs changes.
struct RetainedGrid {
    key: GridKey,
    overlay_key: OverlayKey,
    scene: GridScene,
    query: Rc<WorksheetQueryData>,
}

/// Prepared drawing commands and query data for one attempt.
///
/// Keep this on the host while another renderer draws its layers. Dropping a
/// candidate leaves the last committed frame available for queries.
pub struct FrameCandidate {
    session: Rc<()>,
    frame: CommittedFrame,
    retained: RetainedGrid,
    overlay: Option<GridScene>,
    outcome: RenderOutcome,
    next_sequence: u64,
    measured_header_width: Option<i32>,
}

impl FrameCandidate {
    /// Identity and query data that belong to this candidate.
    pub fn frame(&self) -> &CommittedFrame {
        &self.frame
    }

    /// Drawing layers when this candidate changes the displayed pixels.
    pub fn layers(&self) -> Option<(FrameScene<'_>, FrameChange)> {
        let overlay = self.overlay.as_ref()?;
        let change = if self.outcome.grid_reused {
            FrameChange::OverlayOnly
        } else {
            FrameChange::Full
        };
        Some((
            FrameScene {
                grid: &self.retained.scene,
                overlay,
            },
            change,
        ))
    }
}

/// Owns the current backend and the last successfully committed frame.
pub struct CanvasSession<B> {
    compiler: WorksheetCompiler,
    backend: B,
    committed: Option<CommittedFrame>,
    retained: Option<RetainedGrid>,
    candidate_session: Rc<()>,
    backend_needs_grid: bool,
    repaint: bool,
    next_sequence: u64,
    /// Row-header width for this backend. `None` until one measure succeeds.
    measured_header_width: Option<i32>,
}

impl<B: RenderBackend> CanvasSession<B> {
    pub fn new(backend: B) -> Self {
        Self {
            compiler: WorksheetCompiler::new(),
            backend,
            committed: None,
            retained: None,
            candidate_session: Rc::new(()),
            backend_needs_grid: false,
            repaint: false,
            next_sequence: 1,
            measured_header_width: None,
        }
    }

    /// Calculate the pane for input before the first frame or after a resize.
    pub fn scrollable_pane(
        &mut self,
        model: &UserModel<'_>,
        sheet: SheetIndex,
        width: i32,
        height: i32,
    ) -> Result<ScrollablePane, String> {
        if self.measured_header_width.is_none() {
            self.measured_header_width =
                WorksheetCompiler::row_header_width(self.backend.metrics());
        }
        WorksheetCompiler::scrollable_pane(model, sheet, width, height, self.measured_header_width)
    }

    /// Prepare and stage a full candidate before publishing either backend
    /// output or queryable frame data.
    ///
    /// A matching grid key reuses the retained grid layer. Only overlay paint
    /// is staged then, and the backend keeps its grid pixels. An identical
    /// request stages nothing. Any preparation or staging error leaves the
    /// committed frame unchanged and does not call the backend's commit
    /// operation. A failed backend commit also preserves the previous frame
    /// under the backend contract.
    pub fn render(
        &mut self,
        workbook: &UserModel<'_>,
        request: &RenderRequest,
    ) -> Result<RenderOutcome, RenderError<B::Error>> {
        let candidate = self.prepare_frame(workbook, request)?;
        self.render_prepared(candidate)
    }

    /// Prepare a candidate without staging pixels or changing committed queries.
    pub fn prepare_frame(
        &self,
        workbook: &UserModel<'_>,
        request: &RenderRequest,
    ) -> Result<FrameCandidate, RenderError<B::Error>> {
        request
            .overlays
            .validate(request)
            .map_err(RenderError::InvalidOverlay)?;
        let sequence = self.next_sequence;
        let next_sequence = sequence
            .checked_add(1)
            .ok_or(RenderError::SequenceExhausted)?;

        // Include the stable identity in the reuse key so a sheet reorder
        // cannot attach old query data to a different worksheet.
        let sheet_id = SheetId::new(
            workbook
                .get_model()
                .workbook
                .worksheet(request.sheet.get())
                .map_err(|message| {
                    RenderError::Preparation(WorksheetCompileError {
                        sheet: request.sheet,
                        cell: CellCoord { row: 1, col: 1 },
                        operation: CellReadOperation::Sheet,
                        message,
                    })
                })?
                .sheet_id,
        );
        let key = GridKey {
            sheet: request.sheet,
            sheet_id,
            revision: request.revision,
            viewport: request.viewport,
            theme: request.theme.grid_key(),
        };
        let overlay_key = OverlayKey {
            overlays: request.overlays.clone(),
            theme: request.theme.overlay_key(),
        };
        let grid_reused = self
            .retained
            .as_ref()
            .is_some_and(|retained| retained.key == key);
        let overlay_changed = self.repaint
            || !grid_reused
            || self
                .retained
                .as_ref()
                .is_none_or(|retained| retained.overlay_key != overlay_key)
            || self.backend.needs_repaint();

        // Preparation is pure and fallible. A failed attempt changes no state.
        let mut measured_header_width = self.measured_header_width;
        let (grid, query, extended_style_reads) = if grid_reused {
            let retained = self.retained.as_ref().expect("checked by `grid_reused`");
            (retained.scene.clone(), Rc::clone(&retained.query), 0)
        } else {
            let context = WorksheetContext {
                workbook,
                sheet: request.sheet,
                theme: &request.theme,
            };
            let metrics = self.backend.metrics();
            // The label and font are fixed. One measurement serves this
            // session until a font or display-scale change invalidates it.
            if measured_header_width.is_none() {
                measured_header_width = WorksheetCompiler::row_header_width(metrics);
            }
            let worksheet = self
                .compiler
                .prepare_with_header_width(
                    context,
                    request.viewport,
                    metrics,
                    measured_header_width,
                )
                .map_err(RenderError::Preparation)?;
            (
                worksheet.scene,
                Rc::new(worksheet.data),
                worksheet.extended_style_reads,
            )
        };

        let outcome = RenderOutcome {
            sequence,
            sheet: request.sheet,
            revision: request.revision,
            cell_count: query.cell_count(),
            extended_style_reads,
            grid_reused,
        };
        let frame = CommittedFrame {
            sequence,
            sheet: request.sheet,
            sheet_id,
            revision: request.revision,
            worksheet: Rc::clone(&query),
            viewport: request.viewport,
            formula_references: request.overlays.formula_references.clone(),
        };

        let overlay = overlay_changed.then(|| {
            request
                .overlays
                .compose(&query, request.sheet, &request.theme)
        });
        Ok(FrameCandidate {
            session: Rc::clone(&self.candidate_session),
            frame,
            retained: RetainedGrid {
                key,
                overlay_key,
                scene: grid,
                query,
            },
            overlay,
            outcome,
            next_sequence,
            measured_header_width,
        })
    }

    /// Draw and publish a prepared candidate with the session backend.
    pub fn render_prepared(
        &mut self,
        candidate: FrameCandidate,
    ) -> Result<RenderOutcome, RenderError<B::Error>> {
        self.check_candidate(&candidate)?;
        let needs_repaint = self.backend.needs_repaint();
        if let Some((frame, change)) = candidate.layers() {
            // An external renderer may have published a different grid.
            // The local backend can reuse prepared commands in this case.
            let change = if self.backend_needs_grid || needs_repaint {
                FrameChange::Full
            } else {
                change
            };
            let staged = self
                .backend
                .stage_layers(&frame, change)
                .map_err(RenderError::Backend)?;
            self.backend
                .commit_frame(staged)
                .map_err(RenderError::Backend)?;
            self.backend_needs_grid = false;
        } else if needs_repaint {
            return Err(RenderError::StaleCandidate);
        }
        Ok(self.publish(candidate))
    }

    /// Present pixels from another renderer, then publish their query data.
    /// Check the source and surface before calling this method. A stale
    /// candidate fails before the presentation function runs.
    pub fn present_external_frame(
        &mut self,
        candidate: FrameCandidate,
        present: impl FnOnce(&mut B) -> Result<(), B::Error>,
    ) -> Result<RenderOutcome, RenderError<B::Error>> {
        self.check_candidate(&candidate)?;
        if candidate.overlay.is_none() {
            return Err(RenderError::CandidateHasNoPixels);
        }
        present(&mut self.backend).map_err(RenderError::Backend)?;
        self.backend_needs_grid = true;
        Ok(self.publish(candidate))
    }

    fn check_candidate(&self, candidate: &FrameCandidate) -> Result<(), RenderError<B::Error>> {
        if !Rc::ptr_eq(&self.candidate_session, &candidate.session)
            || self.next_sequence != candidate.frame.sequence
        {
            return Err(RenderError::StaleCandidate);
        }
        Ok(())
    }

    fn publish(&mut self, candidate: FrameCandidate) -> RenderOutcome {
        self.committed = Some(candidate.frame);
        self.retained = Some(candidate.retained);
        // A failed stage or commit must not publish a width measured from
        // metrics that the host already changed.
        self.measured_header_width = candidate.measured_header_width;
        self.next_sequence = candidate.next_sequence;
        self.repaint = false;
        candidate.outcome
    }

    /// Drop the retained grid layer. The next render prepares the worksheet
    /// again. Use this after a font or display-scale change. The committed
    /// frame and its queries stay available.
    pub fn invalidate_grid(&mut self) {
        self.retained = None;
        self.candidate_session = Rc::new(());
        // A font or display-scale change can also change text widths.
        self.measured_header_width = None;
    }

    /// Draw the next request again. Keep its prepared grid when it still matches.
    pub fn invalidate_output(&mut self) {
        self.candidate_session = Rc::new(());
        self.backend_needs_grid = true;
        self.repaint = true;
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
