//! Shared constants for existing geometry imports.

pub use crate::painter::{DASHED_RECT_PATTERN, DEFAULT_MITER_LIMIT, STANDARD_BORDER_WIDTH};

/// Original pointer tolerance for a formula reference edge or corner.
/// The canvas session sets its own tolerance.
pub const REF_HANDLE_HIT_PAD_PX: i32 = 8;
