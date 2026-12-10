//! Drawing backend abstraction.
//!
//! `Painter` is the surface every renderer paint method calls into. The
//! trait surface lives here; concrete impls live in sibling adapter
//! crates: `CanvasPainter` in `iron-canvas-canvas2d`, and `SvgPainter` /
//! `PdfPainter` in `iron-canvas-export`.
//!
//! `TextMetrics` is a separate supertrait because text measurement is
//! consumed outside the paint loop (e.g. for column-fit calculations)
//! and must stay callable without a paint-time context.

use serde::{Deserialize, Serialize};

use crate::Span;
use crate::geometry::Line;
use crate::geometry::path::{Path, PointF};
use crate::geometry::pixel_rect::PixelRect;

mod text_metrics;

pub use text_metrics::{
    CHAR_WIDTH_FACTOR, DEFAULT_FONT_SIZE_PX, FontMetrics, TextMetrics, approx_text_width,
    parse_font_size_and_family, parse_font_size_px,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    Start,
    Center,
    End,
}

/// Group label for [`Painter::begin_group`].
/// SVG uses the label as a class name. Canvas 2D ignores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GroupClass {
    Grid,
    Overlay,
    Cells,
    FrozenSep,
    Headers,
    Corner,
    SelectionFill,
    SelectionStroke,
    Autofill,
    Clipboard,
    PointMode,
    FormulaRefs,
    ActiveCellRepaint,
    HeaderHighlights,
    /// Consumer band — every custom decoration shares this bracket.
    Custom,
}

impl GroupClass {
    pub fn as_str(self) -> &'static str {
        match self {
            GroupClass::Grid => "grid",
            GroupClass::Overlay => "overlay",
            GroupClass::Cells => "cells",
            GroupClass::FrozenSep => "frozen-sep",
            GroupClass::Headers => "headers",
            GroupClass::Corner => "corner",
            GroupClass::SelectionFill => "selection-fill",
            GroupClass::SelectionStroke => "selection-stroke",
            GroupClass::Autofill => "autofill",
            GroupClass::Clipboard => "clipboard",
            GroupClass::PointMode => "point-mode",
            GroupClass::FormulaRefs => "formula-refs",
            GroupClass::ActiveCellRepaint => "active-cell-repaint",
            GroupClass::HeaderHighlights => "header-highlights",
            GroupClass::Custom => "custom",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextBaseline {
    Top,
    Middle,
    Bottom,
    Alphabetic,
}

/// How a stroke ends an open subpath or an independent segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LineCap {
    Butt,
    Round,
    Square,
}

/// How a stroke joins two segments of a subpath.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LineJoin {
    Miter,
    Round,
    Bevel,
}

/// Stroke width for the standard (thin) grid and border lines.
pub const STANDARD_BORDER_WIDTH: i32 = 1;

/// Default miter limit for scene strokes.
pub const DEFAULT_MITER_LIMIT: f64 = 10.0;

/// On/off lengths in CSS pixels for dashed rectangle outlines.
pub const DASHED_RECT_PATTERN: [f64; 2] = [4.0, 3.0];

/// Stroke appearance for [`Painter::stroke_path`].
///
/// `dash` is empty for a solid stroke. A nonempty pattern is in the same units
/// as `width`, and its phase is zero. An odd-length pattern repeats twice to
/// form an even pattern.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokeStyle<'a> {
    pub width: f64,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f64,
    pub dash: &'a [f64],
}

impl StrokeStyle<'_> {
    /// `width` is finite and positive, `miter_limit` is finite and at least 1,
    /// every dash entry is finite and nonnegative, and a nonempty dash pattern
    /// has a finite positive sum (so an all-zero pattern is invalid).
    pub fn is_valid(&self) -> bool {
        self.width.is_finite()
            && self.width > 0.0
            && self.miter_limit.is_finite()
            && self.miter_limit >= 1.0
            && self.dash.iter().all(|d| d.is_finite() && *d >= 0.0)
            && (self.dash.is_empty() || {
                let sum: f64 = self.dash.iter().sum();
                sum.is_finite() && sum > 0.0
            })
    }
}

#[diagnostic::on_unimplemented(
    note = "implement the full `Painter` drawing surface (rect/circle/path fills and strokes, clears, borders, text). Reference impls: `CanvasPainter` (iron-canvas-canvas2d), `SvgPainter` and `PdfPainter` (iron-canvas-export)"
)]
pub trait Painter: TextMetrics {
    fn rect_fill(&self, rect: PixelRect, color: &str);
    /// Fill `rect` with a horizontal linear gradient: `from` at the rect's
    /// left edge, `to` at its right edge. A zero-width or zero-height rect is
    /// a no-op. The renderer uses this for gradient data bars; every backend
    /// implements it with its native gradient (Canvas2D
    /// `createLinearGradient`, SVG `linearGradient`, PDF axial shading),
    /// never a browser-only shortcut or a banded approximation.
    fn rect_fill_hgradient(&self, rect: PixelRect, from: &str, to: &str);
    /// Fill the float path with `color`, in logical pixel space.
    ///
    /// Uses the nonzero winding rule; fill implicitly closes each open
    /// subpath. An empty path, a subpath with only a `Move`, and an invalid
    /// path (non-finite coordinate, segment without a current subpath, or a
    /// bad arc) are no-ops. The path can carry lines, quadratic and cubic
    /// curves, and circular arcs, so a shape reaches every backend as a
    /// curve. The existing [`Self::fill_circle`] primitive stays available.
    fn fill_path(&self, path: &Path<'_>, color: &str);
    /// Stroke the float path with `color` and `style`.
    ///
    /// A path invalid under [`Path::validate`] or a style invalid under
    /// [`StrokeStyle::is_valid`] paints nothing. Stroke closes only subpaths
    /// that carry a `Close`; an open subpath stays open.
    ///
    /// The call must not change how any later painter operation draws. The
    /// implementation sets color, width, cap, join, miter limit, and dash for
    /// this call only; a solid path installs an empty dash pattern explicitly.
    /// Every call starts a fresh path.
    fn stroke_path(&self, path: &Path<'_>, color: &str, style: &StrokeStyle<'_>);
    /// Fill the circle centred at `(cx, cy)` with the given `radius`, both in
    /// logical pixels. A non-positive radius is a no-op. Every backend draws
    /// it with its own curve primitive (Canvas2D `arc`, SVG `<circle>`, PDF
    /// four cubic Béziers). The edge stays smooth when the scale changes.
    /// [`Self::fill_path`] also accepts curves in floating-point coordinates.
    fn fill_circle(&self, cx: f64, cy: f64, radius: f64, color: &str);
    /// Clear the pixels under `rect` to fully transparent. Canvas-2D maps
    /// to `ctx.clearRect`; backends that don't compose alpha (such as SVG)
    /// may no-op.
    fn clear_rect(&self, rect: PixelRect);
    fn rect_stroke(&self, rect: PixelRect, color: &str, width: f64);
    fn rect_dashed(&self, rect: PixelRect, color: &str, width: f64);
    fn stroke_line(&self, line: Line, color: &str, width: f64);
    fn stroke_hline(&self, span: Span, y: f64, color: &str, width: f64);
    fn stroke_vline(&self, x: f64, span: Span, color: &str, width: f64);
    fn stroke_text_hline(&self, x1: f64, x2: f64, y: f64, color: &str, width: f64);
    fn push_clip(&self, rect: PixelRect);
    fn pop_clip(&self);
    fn fill_text(
        &self,
        text: &str,
        position: PointF,
        font_css: &str,
        color: &str,
        align: TextAlign,
        baseline: TextBaseline,
    );

    /// Sync the backend's coordinate system to the device pixel ratio.
    /// Called after a backing-store resize. Canvas-2D resets the transform
    /// and applies a DPR scale; SVG/PDF backends can no-op or stash the
    /// value internally.
    fn apply_dpr_transform(&self, dpr: f64);

    /// Restore sticky text-alignment defaults. Canvas-2D resets these on
    /// `set_width/set_height`. Other backends can no-op.
    fn reset_text_defaults(&self);

    /// Open a named group for subsequent draws.
    /// SVG emits a group element. Canvas 2D ignores the group.
    fn begin_group(&self, class: GroupClass);
    fn end_group(&self);
}

#[cfg(test)]
mod stroke_style_tests {
    use super::*;

    fn style(width: f64, miter_limit: f64, dash: &[f64]) -> StrokeStyle<'_> {
        StrokeStyle {
            width,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit,
            dash,
        }
    }

    #[test]
    fn solid_default_is_valid() {
        assert!(style(2.0, 10.0, &[]).is_valid());
    }

    #[test]
    fn nonpositive_or_nonfinite_width_is_invalid() {
        assert!(!style(0.0, 10.0, &[]).is_valid());
        assert!(!style(-1.0, 10.0, &[]).is_valid());
        assert!(!style(f64::NAN, 10.0, &[]).is_valid());
    }

    #[test]
    fn miter_limit_below_one_is_invalid() {
        assert!(!style(1.0, 0.9, &[]).is_valid());
        assert!(!style(1.0, f64::NAN, &[]).is_valid());
    }

    #[test]
    fn dash_entries_must_be_finite_nonnegative() {
        assert!(!style(1.0, 10.0, &[2.0, -1.0]).is_valid());
        assert!(!style(1.0, 10.0, &[2.0, f64::INFINITY]).is_valid());
    }

    #[test]
    fn all_zero_dash_is_invalid_but_positive_and_odd_patterns_are_valid() {
        assert!(!style(1.0, 10.0, &[0.0, 0.0]).is_valid());
        assert!(style(1.0, 10.0, &[3.0, 1.0]).is_valid());
        // An odd-length pattern is valid; it repeats twice when rendered.
        assert!(style(1.0, 10.0, &[4.0, 2.0, 1.0]).is_valid());
    }
}
