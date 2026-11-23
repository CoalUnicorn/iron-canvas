//! Forward drawing operations to either browser context type.

use wasm_bindgen::JsValue;
use web_sys::{CanvasGradient, CanvasRenderingContext2d, OffscreenCanvasRenderingContext2d};

pub(super) enum Context2d {
    Html(CanvasRenderingContext2d),
    Offscreen(OffscreenCanvasRenderingContext2d),
}

// The browser gives these contexts distinct types with the same drawing
// methods. Keep the paths, text, and pixel rules in one painter.
macro_rules! canvas_methods {
    ($(fn $method:ident($($arg:ident: $ty:ty),* $(,)?) $(-> $out:ty)?;)*) => {
        impl Context2d {
            $(
                pub(super) fn $method(&self, $($arg: $ty),*) $(-> $out)? {
                    match self {
                        Self::Html(context) => context.$method($($arg),*),
                        Self::Offscreen(context) => context.$method($($arg),*),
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
