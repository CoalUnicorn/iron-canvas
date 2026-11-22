//! Canvas 2D backend for `Painter`.
//!
//! Set drawing properties directly on the browser context.
//! Measure text from the current browser font state.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use wasm_bindgen::prelude::*;
use web_sys::{
    CanvasGradient, CanvasRenderingContext2d, OffscreenCanvasRenderingContext2d, js_sys,
};

use iron_canvas_core::geometry::{
    constants::DASHED_RECT_PATTERN,
    path::{Path, PathCmd, PointF},
    pixel_rect::PixelRect,
    prim::{Line, Span},
};
use iron_canvas_core::painter::{
    FontMetrics, GroupClass, LineCap, LineJoin, Painter, StrokeStyle, TextAlign, TextBaseline,
    TextMetrics, approx_text_width, parse_font_size_px,
};

// Private `console.warn` binding — zero IronCalc, kept local so this crate
// does not depend on the crate-private `wasm` diagnostics of the former web
// facade.
#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console, js_name = warn)]
    fn console_warn(s: &str);
}

/// One-shot guard for the `measure_text` fallback warning. Process-wide
/// (not per-painter) so grid + overlay layers share a single signal —
/// the failure mode is a ctx-level capability, not a layer-local one.
static MEASURE_WARN_EMITTED: AtomicBool = AtomicBool::new(false);

/// One-shot guard for the `apply_dpr_transform` rejection warning. Separate
/// from `MEASURE_WARN_EMITTED`: a lost ctx can surface through either call
/// site first, and one warning must not silence the other.
static DPR_WARN_EMITTED: AtomicBool = AtomicBool::new(false);

/// Print `message` through the private `console.warn` binding at most once
/// per process for `flag`. Every one-shot canvas-capability warning routes
/// through here so the compare-exchange idiom lives in one place.
fn warn_once(flag: &AtomicBool, message: &str) {
    if flag
        .compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
    {
        console_warn(message);
    }
}

/// Snap an axis-aligned stroke's cross-axis coordinate onto the pixel grid.
///
/// Canvas centers a stroke on its path, so a width-1 line at integer `coord`
/// covers `coord-0.5 .. coord+0.5` and antialiases into two half-opacity
/// columns — fuzzy borders whose corners read as a faint/missing pixel where
/// two perpendicular edges meet. Odd-width strokes are crisp when centered on
/// a half-pixel; even-width strokes when centered on the integer. Mirrors the
/// `+ 0.5` trick `draw_corner_box` already uses for frozen separators.
fn snap_stroke_cross(coord: f64, width: f64) -> f64 {
    if (width.round() as i32) % 2 == 0 {
        coord.round()
    } else {
        coord.floor() + 0.5
    }
}

/// Canvas `lineCap` value for a [`LineCap`].
fn cap_str(cap: LineCap) -> &'static str {
    match cap {
        LineCap::Butt => "butt",
        LineCap::Round => "round",
        LineCap::Square => "square",
    }
}

/// Canvas `lineJoin` value for a [`LineJoin`].
fn join_str(join: LineJoin) -> &'static str {
    match join {
        LineJoin::Miter => "miter",
        LineJoin::Round => "round",
        LineJoin::Bevel => "bevel",
    }
}

enum Context2d {
    Window(CanvasRenderingContext2d),
    Worker(OffscreenCanvasRenderingContext2d),
}

// The browser gives these contexts distinct types with the same drawing
// methods. Keep the paths, text, and pixel rules in one painter.
macro_rules! canvas_methods {
    ($(fn $method:ident($($arg:ident: $ty:ty),* $(,)?) $(-> $out:ty)?;)*) => {
        impl Context2d {
            $(
                fn $method(&self, $($arg: $ty),*) $(-> $out)? {
                    match self {
                        Self::Window(context) => context.$method($($arg),*),
                        Self::Worker(context) => context.$method($($arg),*),
                    }
                }
            )*
        }
    };
}

canvas_methods! {
    fn begin_path();
    fn move_to(x: f64, y: f64);
    fn line_to(x: f64, y: f64);
    fn quadratic_curve_to(x1: f64, y1: f64, x: f64, y: f64);
    fn bezier_curve_to(x1: f64, y1: f64, x2: f64, y2: f64, x: f64, y: f64);
    fn arc_with_anticlockwise(x: f64, y: f64, radius: f64, start: f64, end: f64, ccw: bool) -> Result<(), JsValue>;
    fn arc(x: f64, y: f64, radius: f64, start: f64, end: f64) -> Result<(), JsValue>;
    fn close_path();
    fn set_font(font: &str);
    fn text_baseline() -> String;
    fn set_text_baseline(baseline: &str);
    fn set_text_align(align: &str);
    fn measure_text(text: &str) -> Result<web_sys::TextMetrics, JsValue>;
    fn fill_text(text: &str, x: f64, y: f64) -> Result<(), JsValue>;
    fn set_fill_style_str(color: &str);
    fn fill_rect(x: f64, y: f64, width: f64, height: f64);
    fn create_linear_gradient(x1: f64, y1: f64, x2: f64, y2: f64) -> CanvasGradient;
    fn set_fill_style_canvas_gradient(gradient: &CanvasGradient);
    fn fill();
    fn save();
    fn set_stroke_style_str(color: &str);
    fn set_line_width(width: f64);
    fn set_line_cap(cap: &str);
    fn set_line_join(join: &str);
    fn set_miter_limit(limit: f64);
    fn set_line_dash(dash: &JsValue) -> Result<(), JsValue>;
    fn stroke();
    fn restore();
    fn clear_rect(x: f64, y: f64, width: f64, height: f64);
    fn stroke_rect(x: f64, y: f64, width: f64, height: f64);
    fn rect(x: f64, y: f64, width: f64, height: f64);
    fn clip();
    fn set_transform(a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) -> Result<(), JsValue>;
    fn scale(x: f64, y: f64) -> Result<(), JsValue>;
    fn set_image_smoothing_enabled(enabled: bool);
}

pub struct CanvasPainter {
    ctx: Context2d,
    clip_depth: Cell<u32>,
}

impl CanvasPainter {
    pub fn new(ctx: CanvasRenderingContext2d) -> Self {
        Self {
            ctx: Context2d::Window(ctx),
            clip_depth: Cell::new(0),
        }
    }

    pub fn from_offscreen(ctx: OffscreenCanvasRenderingContext2d) -> Self {
        Self {
            ctx: Context2d::Worker(ctx),
            clip_depth: Cell::new(0),
        }
    }

    /// Install a fresh ctx path from `path`. The caller must have validated
    /// `path`. Shared by `fill_path` and `stroke_path` so both backends emit
    /// the same command sequence.
    fn build_path(&self, path: &Path<'_>) {
        self.ctx.begin_path();
        for cmd in path.cmds() {
            match cmd {
                PathCmd::Move(p) => self.ctx.move_to(p.x, p.y),
                PathCmd::Line(p) => self.ctx.line_to(p.x, p.y),
                PathCmd::Quad(c, e) => self.ctx.quadratic_curve_to(c.x, c.y, e.x, e.y),
                PathCmd::Cubic(a, b, e) => {
                    self.ctx.bezier_curve_to(a.x, a.y, b.x, b.y, e.x, e.y);
                }
                PathCmd::Arc(spec) => {
                    if spec.sweep_angle == 0.0 {
                        continue;
                    }
                    let _ = self.ctx.arc_with_anticlockwise(
                        spec.center.x,
                        spec.center.y,
                        spec.radius,
                        spec.start_angle,
                        spec.start_angle + spec.sweep_angle,
                        spec.sweep_angle < 0.0,
                    );
                }
                PathCmd::Close => self.ctx.close_path(),
            }
        }
    }
}

impl Drop for CanvasPainter {
    fn drop(&mut self) {
        debug_assert_eq!(
            self.clip_depth.get(),
            0,
            "CanvasPainter dropped with unbalanced push_clip/pop_clip"
        );
    }
}

impl TextMetrics for CanvasPainter {
    fn font_metrics(&self, font_css: &str) -> Option<FontMetrics> {
        self.ctx.set_font(font_css);
        // Canvas reports extents relative to the current baseline. Measure at
        // the alphabetic baseline, then restore the caller's context state.
        let baseline = self.ctx.text_baseline();
        self.ctx.set_text_baseline("alphabetic");
        let metrics = self
            .ctx
            .measure_text("Mg")
            .ok()
            .map(|metrics| FontMetrics {
                ascent: metrics.font_bounding_box_ascent(),
                descent: metrics.font_bounding_box_descent(),
                line_gap: 0.0,
            })
            .filter(|metrics| metrics.is_valid());
        self.ctx.set_text_baseline(&baseline);
        metrics
    }

    fn measure_text_width(&self, text: &str, font_css: &str) -> f64 {
        self.ctx.set_font(font_css);
        match self.ctx.measure_text(text) {
            Ok(metrics) => metrics.width(),
            Err(_) => {
                // Report the failure in debug builds. Use the shared width
                // estimate in release builds when the browser cannot measure.
                // The next call measures again so a recovered context works.
                debug_assert!(
                    false,
                    "CanvasPainter::measure_text_width: ctx.measure_text errored; \
                     falling back to approx_text_width for {text:?} font={font_css:?}"
                );
                warn_once(
                    &MEASURE_WARN_EMITTED,
                    "iron-canvas: ctx.measure_text errored; using approx_text_width fallback \
                     (subsequent measure errors silenced)",
                );
                approx_text_width(parse_font_size_px(font_css), text)
            }
        }
    }
}

impl Painter for CanvasPainter {
    fn rect_fill(&self, rect: PixelRect, color: &str) {
        self.ctx.set_fill_style_str(color);
        let (x, y, w, h) = rect.as_f64_tuple();
        self.ctx.fill_rect(x, y, w, h);
    }

    fn rect_fill_hgradient(&self, rect: PixelRect, from: &str, to: &str) {
        let (x, y, w, h) = rect.as_f64_tuple();
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let gradient = self.ctx.create_linear_gradient(x, y, x + w, y);
        // A malformed color is the only failure mode; a lost ctx surfaces on
        // the fill below. Either way the gradient object keeps its last stop.
        let _ = gradient.add_color_stop(0.0, from);
        let _ = gradient.add_color_stop(1.0, to);
        self.ctx.set_fill_style_canvas_gradient(&gradient);
        self.ctx.fill_rect(x, y, w, h);
    }

    fn fill_path(&self, path: &Path<'_>, color: &str) {
        if path.validate().is_err() {
            return; // invalid path paints nothing
        }
        self.ctx.set_fill_style_str(color);
        self.build_path(path);
        self.ctx.fill();
    }

    /// Restore stroke properties after this path so its dash and caps do not
    /// change later grid lines, borders, or text underlines.
    fn stroke_path(&self, path: &Path<'_>, color: &str, style: &StrokeStyle<'_>) {
        if path.validate().is_err() || !style.is_valid() {
            return;
        }
        self.ctx.save();
        self.ctx.set_stroke_style_str(color);
        self.ctx.set_line_width(style.width);
        self.ctx.set_line_cap(cap_str(style.cap));
        self.ctx.set_line_join(join_str(style.join));
        self.ctx.set_miter_limit(style.miter_limit);
        let dash = js_sys::Array::from_iter(style.dash.iter().copied().map(JsValue::from_f64));
        let _ = self.ctx.set_line_dash(&dash);
        self.build_path(path);
        self.ctx.stroke();
        self.ctx.restore();
    }

    fn fill_circle(&self, cx: f64, cy: f64, radius: f64, color: &str) {
        if !radius.is_finite() || radius <= 0.0 {
            return; // non-finite or non-positive radius is a no-op
        }
        self.ctx.set_fill_style_str(color);
        self.ctx.begin_path();
        // A full turn; `fill` closes the subpath, so no `close_path` needed.
        // `arc` rejects only a negative radius, which the guard above rules
        // out.
        let _ = self.ctx.arc(cx, cy, radius, 0.0, std::f64::consts::TAU);
        self.ctx.fill();
    }

    fn clear_rect(&self, rect: PixelRect) {
        let (x, y, w, h) = rect.as_f64_tuple();
        self.ctx.clear_rect(x, y, w, h);
    }

    fn rect_stroke(&self, rect: PixelRect, color: &str, width: f64) {
        self.ctx.set_stroke_style_str(color);
        let (x, y, w, h) = rect.as_f64_tuple();
        self.ctx.set_line_width(width);
        self.ctx.stroke_rect(x, y, w, h);
    }

    fn rect_dashed(&self, rect: PixelRect, color: &str, width: f64) {
        let _ = self.ctx.set_line_dash(&js_sys::Array::of2(
            &DASHED_RECT_PATTERN[0].into(),
            &DASHED_RECT_PATTERN[1].into(),
        ));
        self.rect_stroke(rect, color, width);
        let _ = self.ctx.set_line_dash(&js_sys::Array::new());
    }

    /// Stroke an axis-aligned `Line`. Dispatches on the enum variant so the
    /// caller doesn't pick `stroke_hline` vs `stroke_vline` manually.
    fn stroke_line(&self, line: Line, color: &str, width: f64) {
        match line {
            Line::H { span, y } => self.stroke_hline(span, f64::from(y), color, width),
            Line::V { x, span } => self.stroke_vline(f64::from(x), span, color, width),
        }
    }

    fn stroke_hline(&self, span: Span, y: f64, color: &str, width: f64) {
        let y = snap_stroke_cross(y, width);
        self.ctx.set_stroke_style_str(color);
        self.ctx.set_line_width(width);
        self.ctx.begin_path();
        self.ctx.move_to(f64::from(span.from), y);
        self.ctx.line_to(f64::from(span.to), y);
        self.ctx.stroke();
    }

    fn stroke_vline(&self, x: f64, span: Span, color: &str, width: f64) {
        let x = snap_stroke_cross(x, width);
        self.ctx.set_stroke_style_str(color);
        self.ctx.set_line_width(width);
        self.ctx.begin_path();
        self.ctx.move_to(x, f64::from(span.from));
        self.ctx.line_to(x, f64::from(span.to));
        self.ctx.stroke();
    }

    fn stroke_text_hline(&self, x1: f64, x2: f64, y: f64, color: &str, width: f64) {
        self.ctx.set_stroke_style_str(color);
        self.ctx.set_line_width(width);
        self.ctx.begin_path();
        self.ctx.move_to(x1, y);
        self.ctx.line_to(x2, y);
        self.ctx.stroke();
    }

    fn push_clip(&self, rect: PixelRect) {
        let (x, y, w, h) = rect.as_f64_tuple();
        self.ctx.save();
        self.ctx.begin_path();
        self.ctx.rect(x, y, w, h);
        self.ctx.clip();
        self.clip_depth.set(self.clip_depth.get() + 1);
    }

    fn pop_clip(&self) {
        debug_assert!(
            self.clip_depth.get() > 0,
            "pop_clip without matching push_clip"
        );
        self.ctx.restore();
        self.clip_depth.set(self.clip_depth.get() - 1);
    }

    fn fill_text(
        &self,
        text: &str,
        position: PointF,
        font_css: &str,
        color: &str,
        align: TextAlign,
        baseline: TextBaseline,
    ) {
        self.ctx.set_font(font_css);
        self.ctx.set_fill_style_str(color);
        self.ctx.set_text_align(match align {
            TextAlign::Start => "start",
            TextAlign::Center => "center",
            TextAlign::End => "end",
        });
        self.ctx.set_text_baseline(match baseline {
            TextBaseline::Top => "top",
            TextBaseline::Middle => "middle",
            TextBaseline::Bottom => "bottom",
            TextBaseline::Alphabetic => "alphabetic",
        });
        let _ = self.ctx.fill_text(text, position.x, position.y);
    }

    fn apply_dpr_transform(&self, dpr: f64) {
        // Both calls are spec-infallible for finite arguments, and `dpr` is
        // already validated finite and positive by `CanvasMetrics::new`, so
        // an `Err` here means the ctx is gone (lost context) rather than a
        // caller error. Panicking would abort the whole wasm app mid-paint,
        // so keep the frame alive and report the unscaled output once —
        // the same discipline `measure_text_width` applies below.
        let reset = self.ctx.set_transform(1.0, 0.0, 0.0, 1.0, 0.0, 0.0);
        if reset.and_then(|()| self.ctx.scale(dpr, dpr)).is_err() {
            debug_assert!(
                false,
                "CanvasPainter::apply_dpr_transform: ctx rejected the DPR transform"
            );
            warn_once(
                &DPR_WARN_EMITTED,
                "iron-canvas: ctx rejected the DPR transform; the frame paints unscaled \
                 (subsequent rejections silenced)",
            );
        }
        self.ctx.set_image_smoothing_enabled(false);
    }

    fn reset_text_defaults(&self) {
        self.ctx.set_text_align("center");
        self.ctx.set_text_baseline("middle");
    }

    fn begin_group(&self, _class: GroupClass) {}
    fn end_group(&self) {}
}
