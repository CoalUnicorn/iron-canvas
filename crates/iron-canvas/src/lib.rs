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
mod selection;
pub use iron_canvas_core::navigation::*;
pub use iron_canvas_ironcalc::{SheetId, SheetIndex};
pub use selection::*;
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

/// One worksheet in one workbook, named by position.
///
/// Selection input and overlay validation share this pair. The source revision
/// stays in [`RevisionToken`]: a selection change must not force a grid
/// preparation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SheetRef {
    workbook_id: u64,
    sheet: SheetIndex,
}

impl SheetRef {
    pub const fn new(workbook_id: u64, sheet: SheetIndex) -> Self {
        Self { workbook_id, sheet }
    }

    pub const fn workbook_id(self) -> u64 {
        self.workbook_id
    }

    pub const fn sheet(self) -> SheetIndex {
        self.sheet
    }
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

/// Owns the current backend and the last successfully committed frame.
pub struct CanvasSession<B> {
    compiler: WorksheetCompiler,
    backend: B,
    committed: Option<CommittedFrame>,
    retained: Option<RetainedGrid>,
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
        request
            .overlays
            .validate(request)
            .map_err(RenderError::InvalidOverlay)?;
        let sequence = self.next_sequence;
        let next_sequence = sequence
            .checked_add(1)
            .ok_or(RenderError::SequenceExhausted)?;

        let key = GridKey {
            sheet: request.sheet,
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
        let overlay_changed = !grid_reused
            || self
                .retained
                .as_ref()
                .is_none_or(|retained| retained.overlay_key != overlay_key);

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

        // Capture the stable identity before staging. A later sheet reorder
        // cannot make queries for this image identify another worksheet.
        let sheet_id = workbook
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
            .sheet_id;

        let outcome = RenderOutcome {
            sequence,
            sheet: request.sheet,
            revision: request.revision,
            cell_count: query.cell_count(),
            extended_style_reads,
            grid_reused,
        };
        let candidate = CommittedFrame {
            sequence,
            sheet: request.sheet,
            sheet_id: SheetId::new(sheet_id),
            revision: request.revision,
            worksheet: Rc::clone(&query),
            viewport: request.viewport,
            formula_references: request.overlays.formula_references.clone(),
        };

        // Stage changed layers and release commands before publication. A
        // failure leaves the displayed frame and its query data together.
        if overlay_changed {
            let overlay = request
                .overlays
                .compose(&query, request.sheet, &request.theme);
            let staged = self
                .backend
                .stage_layers(
                    &FrameScene {
                        grid: &grid,
                        overlay: &overlay,
                    },
                    if grid_reused {
                        FrameChange::OverlayOnly
                    } else {
                        FrameChange::Full
                    },
                )
                .map_err(RenderError::Backend)?;
            self.backend
                .commit_frame(staged)
                .map_err(RenderError::Backend)?;
        }
        self.committed = Some(candidate);
        self.retained = Some(RetainedGrid {
            key,
            overlay_key,
            scene: grid,
            query,
        });
        // A failed stage or commit must not publish a width measured from
        // metrics that the host already changed.
        self.measured_header_width = measured_header_width;
        self.next_sequence = next_sequence;
        Ok(outcome)
    }

    /// Drop the retained grid layer. The next render prepares the worksheet
    /// again. Use this after a font or display-scale change. The committed
    /// frame and its queries stay available.
    pub fn invalidate_grid(&mut self) {
        self.retained = None;
        // A font or display-scale change can also change text widths.
        self.measured_header_width = None;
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
