//! Browser surfaces that stage and commit rendered frames.

mod context_health;
mod html;
mod layers;
mod offscreen;

use wasm_bindgen::JsValue;
use web_sys::js_sys::{Object, Reflect};

pub use html::Canvas2dSceneBackend;
pub use offscreen::{OffscreenSceneBackend, OffscreenStagedFrame};

fn raster_context_options() -> Result<JsValue, JsValue> {
    // Staging needs transparent pixels and uses the same options for both surfaces.
    let options = Object::new();
    Reflect::set(&options, &"alpha".into(), &true.into())
        .map_err(|_| JsValue::from_str("failed to set canvas context alpha option"))?;
    Reflect::set(&options, &"desynchronized".into(), &true.into())
        .map_err(|_| JsValue::from_str("failed to set canvas context desynchronized option"))?;
    Ok(options.into())
}
