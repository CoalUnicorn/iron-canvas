//! WebAssembly binding that renders an IronCalc workbook to an HTML canvas.
//!
//! The binding packs the IronCalc engine and the Iron Canvas renderer into one
//! module. JavaScript callers edit a [`Model`] and pass it to
//! [`WorksheetRenderer::render`] or [`WorksheetRenderer::render_view`].
//! Each draw reads the supplied workbook.

mod model;
mod renderer;

pub use model::Model;
pub use renderer::WorksheetRenderer;

use wasm_bindgen::JsValue;

fn js_error(error: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&error.to_string())
}
