//! Requests, candidates, and results for worksheet frames.

use std::{fmt, rc::Rc};

use iron_canvas_core::{CanvasTheme, scene::GridScene};
use iron_canvas_ironcalc::{
    SheetId, SheetIndex, SheetRef, WorksheetCompileError, WorksheetQueryData, WorksheetViewport,
};

use crate::{FormulaOverlay, FrameChange, FrameScene, OverlayError, OverlayState, RangeMarkError};

use super::RetainedGrid;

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
/// The session controls whether the frame shows headers. Empty overlays give
/// a frame without selection or other interaction marks.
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
    InvalidRangeMark {
        index: usize,
        reason: RangeMarkError,
    },
    StaleCandidate,
    CandidateHasNoPixels,
}

impl<E: fmt::Display> fmt::Display for RenderError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Preparation(error) => write!(f, "worksheet preparation failed: {error}"),
            Self::Backend(error) => write!(f, "backend frame failed: {error}"),
            Self::InvalidOverlay(error) => write!(f, "invalid overlay: {error}"),
            Self::InvalidRangeMark { index, reason } => {
                write!(f, "invalid range mark {index}: {reason:?}")
            }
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
    /// True when the attempt reused prepared grid commands and query data.
    /// The backend can still redraw all grid pixels.
    pub grid_reused: bool,
}

/// Prepared drawing commands and query data for one attempt.
///
/// Keep this on the host while another renderer draws its layers. Dropping a
/// candidate leaves the last committed frame available for queries.
pub struct FrameCandidate {
    pub(super) generation: Rc<()>,
    pub(super) frame: CommittedFrame,
    pub(super) retained: RetainedGrid,
    pub(super) overlay: Option<GridScene>,
    pub(super) outcome: RenderOutcome,
    pub(super) next_sequence: u64,
    pub(super) measured_header_width: Option<i32>,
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
