//! Prepare worksheet frames and publish them through the backend.

use std::rc::Rc;

use iron_canvas_core::{
    CellCoord, GridThemeKey, OverlayThemeKey, painter::TextMetrics, scene::GridScene,
};
use iron_canvas_ironcalc::{
    CellReadOperation, HeaderLayout, ScrollablePane, SheetId, SheetIndex, WorksheetCompileError,
    WorksheetCompiler, WorksheetContext, WorksheetQueryData, WorksheetViewport,
};
use ironcalc_base::UserModel;

use crate::{FrameChange, OverlayState, RenderBackend};

mod frame;

pub use frame::{
    CommittedFrame, FrameCandidate, RenderError, RenderOutcome, RenderRequest, RevisionToken,
};

/// Inputs that select and draw the grid layer.
#[derive(Clone, PartialEq)]
struct GridKey {
    sheet: SheetIndex,
    sheet_id: SheetId,
    revision: RevisionToken,
    viewport: WorksheetViewport,
    show_headers: bool,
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

/// Owns the current backend and the last successfully committed frame.
pub struct CanvasSession<B> {
    compiler: WorksheetCompiler,
    backend: B,
    committed: Option<CommittedFrame>,
    retained: Option<RetainedGrid>,
    /// Replaced on invalidation so earlier candidates fail the identity check.
    candidate_generation: Rc<()>,
    /// Draw the full grid the next time the local backend stages pixels.
    backend_needs_grid: bool,
    /// Stage pixels on the next render even when the request matches.
    output_invalidated: bool,
    next_sequence: u64,
    show_headers: bool,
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
            candidate_generation: Rc::new(()),
            backend_needs_grid: false,
            output_invalidated: false,
            next_sequence: 1,
            show_headers: true,
            measured_header_width: None,
        }
    }

    /// Return whether the next frame draws row and column headers.
    pub fn show_headers(&self) -> bool {
        self.show_headers
    }

    /// Set whether the next frame draws row and column headers.
    ///
    /// Recalculate the scrollable pane before rendering. Frame queries keep
    /// using the displayed layout until the next successful render.
    pub fn set_show_headers(&mut self, show: bool) {
        if self.show_headers != show {
            self.show_headers = show;
            // An earlier candidate carries the old cell and header positions.
            self.candidate_generation = Rc::new(());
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
        let headers = header_layout(
            self.show_headers,
            self.backend.metrics(),
            &mut self.measured_header_width,
        );
        WorksheetCompiler::scrollable_pane_with_headers(model, sheet, width, height, headers)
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
        request
            .overlays
            .validate_marks(workbook.get_model().workbook.worksheets.len())
            .map_err(|(index, reason)| RenderError::InvalidRangeMark { index, reason })?;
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
            show_headers: self.show_headers,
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
        let overlay_changed = self.output_invalidated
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
            let headers = header_layout(self.show_headers, metrics, &mut measured_header_width);
            let worksheet = self
                .compiler
                .prepare_with_headers(context, request.viewport, metrics, headers)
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
            generation: Rc::clone(&self.candidate_generation),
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
        if !Rc::ptr_eq(&self.candidate_generation, &candidate.generation)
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
        self.output_invalidated = false;
        candidate.outcome
    }

    /// Drop the retained grid layer. The next render prepares the worksheet
    /// again. Use this after a font or display-scale change. The committed
    /// frame and its queries stay available.
    pub fn invalidate_grid(&mut self) {
        self.retained = None;
        self.candidate_generation = Rc::new(());
        // A font or display-scale change can also change text widths.
        self.measured_header_width = None;
    }

    /// Draw the next request again. Keep its prepared grid when it still matches.
    pub fn invalidate_output(&mut self) {
        self.candidate_generation = Rc::new(());
        self.backend_needs_grid = true;
        self.output_invalidated = true;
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

fn header_layout(
    show_headers: bool,
    metrics: &dyn TextMetrics,
    measured_width: &mut Option<i32>,
) -> HeaderLayout {
    if !show_headers {
        return HeaderLayout::Hidden;
    }
    // Reuse the fixed label width until the font or display scale changes.
    if measured_width.is_none() {
        *measured_width = WorksheetCompiler::row_header_width(metrics);
    }
    HeaderLayout::Visible {
        measured_row_width: *measured_width,
    }
}
