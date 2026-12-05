//! Shared IronCalc navigation for hosts of the read-only canvas session.
//!
//! A host grants a short mutable model borrow for each command. The controller
//! tracks the accepted viewport and selection. The host presents the frame.
//!
//! ## Host input and reads
//!
//! Attach the selected sheet with [`NavigationController::attach_primary`].
//! Send grid input through [`NavigationController::dispatch`]. Use
//! [`NavigationController::dispatch_default`] for the shared key map.
//!
//! Read [`NavigationController::view_state`] for an attached view's accepted
//! viewport and its single-area IronCalc selection, when available. Read
//! [`NavigationController::selection_snapshot`] for all selected areas and
//! the selection mode.
//!
//! ## Compatibility entry points
//!
//! [`NavigationController::command`] accepts a classified command and
//! reports the viewport result. Its legacy keyboard path can write to the
//! selected sheet from an attached background view.
//! [`NavigationController::apply`] and [`select_anchor_and_focus`] write
//! directly to IronCalc and can move the engine origin.
//!
//! After a direct selection write, call
//! [`NavigationController::discard_sheet_selections`] before the next
//! navigation command or selection read. Use [`NavigationController::sync`]
//! to import a change to the engine origin.

mod areas;
mod dispatch;
mod scroll;
mod selection;
mod view_model;

pub use dispatch::{DispatchOutcome, GridInput, GridUpdate, KeyBinding, KeyInput, ViewSnapshot};
use iron_canvas_core::ScrollPosition;
use iron_canvas_core::navigation::NavigationIntent;
pub use iron_canvas_core::navigation::NavigationModifiers;
use iron_canvas_core::{CellCoord, scene_geometry::GridRange};
pub(crate) use iron_canvas_ironcalc::{LAST_COLUMN, LAST_ROW};
pub use iron_canvas_ironcalc::{SelectionMode, SelectionSnapshot, SheetId, SheetIndex};
use scroll::ViewMap;
pub use selection::{SingleSelection, select_anchor_and_focus};

/// Stable identity of one host view. The sheet ID survives sheet reordering.
/// A host view identity separates two windows that show the same sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ViewIdentity {
    pub workbook_id: u64,
    pub view_id: u64,
    pub sheet_id: SheetId,
}

/// Pane and freeze inputs for one call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pane {
    pub width: i32,
    pub height: i32,
    pub frozen_rows: i32,
    pub frozen_columns: i32,
}

impl From<iron_canvas_ironcalc::ScrollablePane> for Pane {
    fn from(pane: iron_canvas_ironcalc::ScrollablePane) -> Self {
        Self {
            width: pane.width,
            height: pane.height,
            frozen_rows: pane.frozen.rows,
            frozen_columns: pane.frozen.cols,
        }
    }
}

/// Bounds of the target. `focus` is the moving end for an extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RevealTarget {
    pub first: CellCoord,
    pub last: CellCoord,
    pub focus: Option<CellCoord>,
}

/// How a selection command affects the viewport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionReveal {
    PreserveViewport,
    RevealFocus,
}

/// One grid input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GridCommand {
    /// Logical pixels. Each axis keeps a signed fractional remainder.
    Scroll { dx: f64, dy: f64 },
    /// One classified key command. Applies the engine and reveals inline.
    Navigate(NavigationIntent),
    /// Replace the area. The anchor stays fixed while the focus can move.
    Select {
        anchor: CellCoord,
        focus: CellCoord,
        reveal: SelectionReveal,
    },
    /// Select a rectangle that can have an active cell inside it. Reveal the
    /// active cell when requested. Use this for headers and resolved ranges.
    /// For a multi-cell range, include the merge anchor of the active cell.
    /// A single-cell range selects the entire merge at that cell.
    SelectRange {
        active: CellCoord,
        range: GridRange,
        reveal: SelectionReveal,
    },
    /// Keep the previous areas and select the new area.
    AddArea { anchor: CellCoord, focus: CellCoord },
    /// Move the focus of the active area and preserve all other areas.
    ExtendArea { focus: CellCoord },
    /// Toggle a selection mode. Use Normal to leave the current mode.
    ToggleSelectionMode(SelectionMode),
    /// Explicit reveal. Used for a pointer jump, a link, or a name box.
    Reveal(RevealTarget),
}

/// Why the viewport did not move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// The selection spans every column.
    FullRow,
    /// The selection spans every row.
    FullColumn,
    /// The pane has no extent on one axis.
    EmptyPane,
}

/// Viewport result of one command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevealOutcome {
    NotRequested,
    Moved,
    AlreadyVisible,
    Skipped(SkipReason),
}

/// One command result. `changed` covers the accepted position only.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Outcome {
    pub position: ScrollPosition,
    pub generation: u64,
    pub mirrored: bool,
    pub changed: bool,
    pub reveal: RevealOutcome,
}

/// Typed result of the engine adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NavigationResult {
    pub target: RevealTarget,
}

/// Typed adapter error. IronCalc returns strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NavigationError {
    /// The target has invalid bounds or the active cell is outside its range.
    InvalidTarget,
    /// The engine rejected a step. The view can be partly changed.
    Engine(String),
}

impl std::fmt::Display for NavigationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidTarget => f.write_str(
                "selection target has invalid bounds or an active cell outside its range",
            ),
            Self::Engine(error) => write!(f, "engine navigation failed: {error}"),
        }
    }
}

impl std::error::Error for NavigationError {}

/// One view-state error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GridError {
    UnknownView(ViewIdentity),
    IdentityMismatch,
    ReadOnlyView,
    GenerationExhausted,
    InvalidDelta,
    /// The target is outside the sheet or has no visible extent.
    NotVisible,
    Navigation(NavigationError),
    Selection(iron_canvas_ironcalc::SelectionError),
    Engine(String),
}

impl std::fmt::Display for GridError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownView(identity) => write!(
                f,
                "view is not attached: workbook {}, view {}, sheet {}",
                identity.workbook_id, identity.view_id, identity.sheet_id
            ),
            Self::IdentityMismatch => f.write_str("view identity does not match the engine sheet"),
            Self::ReadOnlyView => f.write_str("only the primary view can change the selection"),
            Self::GenerationExhausted => f.write_str("view generation is exhausted"),
            Self::InvalidDelta => f.write_str("scroll delta is not finite"),
            Self::NotVisible => {
                f.write_str("reveal target is outside the sheet or has no visible extent")
            }
            Self::Navigation(error) => write!(f, "{error}"),
            Self::Selection(error) => write!(f, "{error}"),
            Self::Engine(error) => write!(f, "engine scroll update failed: {error}"),
        }
    }
}

impl std::error::Error for GridError {}

/// Tracks the accepted scroll position and saved selection for each view.
#[derive(Default)]
pub struct NavigationController {
    views: ViewMap,
    selections: areas::Selections,
    primary: Option<ViewIdentity>,
    #[cfg(test)]
    fail_next_engine_write: bool,
}

impl NavigationController {
    /// Choose the primary view for selection writes and the engine origin.
    /// Use [`Self::attach_primary`] to choose and attach the selected sheet
    /// in one call.
    pub fn activate(&mut self, identity: ViewIdentity) {
        self.primary = Some(identity);
    }
}
