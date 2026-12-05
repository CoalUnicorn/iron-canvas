//! Shared worksheet rendering session and atomic frame publication boundary.
//!
//! The host owns the workbook. Rendering borrows it only while the compiler
//! prepares an owned candidate frame; backends stage that complete frame
//! before the session publishes it.
//!
//! A frame has two layers. The grid layer holds persistent worksheet content.
//! The overlay layer holds transient selection, clipboard, formula references, and range marks.
//! The session keeps the grid layer until one of its inputs changes, so an
//! overlay-only change prepares and draws no worksheet content.

mod interaction;
mod overlays;
mod session;

pub use interaction::{AUTOFILL_HANDLE_PX, DisplayCell, FormulaRefHit, HostIntent, PointerAction};
pub use iron_canvas_core::{
    navigation::{
        BindingProfile, Direction, NavigationIntent, NavigationKey, NavigationModifiers,
        PageDirection, TraversalAxis, TraversalDirection,
    },
    scene::{FrameChange, FrameScene, RenderBackend},
    scene_geometry::{RefCorner, RefZone},
};
pub use iron_canvas_ironcalc::{
    AreaId, SELECTION_LIMIT, SelectionArea, SelectionError, SelectionKind, SelectionMode,
    SelectionOperation, SelectionSnapshot, SelectionTarget, SheetId, SheetIndex, SheetRef,
};
pub use overlays::{
    FormulaOverlay, FormulaRefColor, FormulaRefColorError, OverlayError, OverlayState, RangeMark,
    RangeMarkError, RangeMarkStyle,
};
pub use session::{
    CanvasSession, CommittedFrame, FrameCandidate, RenderError, RenderOutcome, RenderRequest,
    RevisionToken,
};
