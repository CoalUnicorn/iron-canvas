//! Complete scene drawing and publication to a fixed-size browser canvas.
use crate::CanvasPainter;
use iron_canvas_core::{
    CanvasMetrics, PixelRect, Point,
    painter::{Painter, TextMetrics},
    scene::{GridScene, RenderBackend},
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, js_sys};

pub struct Canvas2dSceneBackend {
    canvas: HtmlCanvasElement,
    context: CanvasRenderingContext2d,
    metrics_painter: CanvasPainter,
    metrics: CanvasMetrics,
}
impl Canvas2dSceneBackend {
    /// Initialize an empty target. Dimensions stay fixed for this session.
    /// Construct a new backend to change them; construction clears the target.
    pub fn new(canvas: HtmlCanvasElement, metrics: CanvasMetrics) -> Result<Self, JsValue> {
        let context = canvas
            .get_context("2d")?
            .ok_or_else(|| JsValue::from_str("Canvas2D unavailable"))?
            .dyn_into::<CanvasRenderingContext2d>()?;
        let detached = detached(&canvas)?;
        let metrics_context = detached
            .get_context("2d")?
            .ok_or_else(|| JsValue::from_str("Canvas2D metrics unavailable"))?
            .dyn_into::<CanvasRenderingContext2d>()?;
        let (width, height) = metrics.backing_size();
        canvas.set_width(width);
        canvas.set_height(height);
        context.set_global_composite_operation("copy")?;
        context.set_image_smoothing_enabled(false);
        Ok(Self {
            canvas,
            context,
            metrics_painter: CanvasPainter::new(metrics_context),
            metrics,
        })
    }
    pub fn canvas(&self) -> &HtmlCanvasElement {
        &self.canvas
    }
}
impl RenderBackend for Canvas2dSceneBackend {
    type StagedFrame = HtmlCanvasElement;
    type Error = JsValue;
    fn metrics(&self) -> &dyn TextMetrics {
        &self.metrics_painter
    }
    fn stage_frame(&mut self, scene: &GridScene) -> Result<HtmlCanvasElement, JsValue> {
        let (width, height) = self.metrics.size().to_logical_extent();
        if scene.clip
            != (PixelRect {
                top_left: Point { x: 0, y: 0 },
                width,
                height,
            })
        {
            return Err(JsValue::from_str("scene dimensions differ from the target"));
        }
        // Draw into a separate canvas to preserve the visible frame on failure.
        let canvas = detached(&self.canvas)?;
        let (painter, context) = attach_painter(&canvas, self.metrics)?;
        context.set_transform(1.0, 0.0, 0.0, 1.0, 0.0, 0.0)?;
        context.set_global_composite_operation("source-over")?;
        context.clear_rect(
            0.0,
            0.0,
            f64::from(canvas.width()),
            f64::from(canvas.height()),
        );
        painter.invalidate_cache();
        painter.apply_dpr_transform(self.metrics.dpr());
        painter.reset_text_defaults();
        scene.paint(&painter);
        Ok(canvas)
    }
    fn invalidate_metrics(&mut self) {
        self.metrics_painter.clear_measure_cache();
    }
    fn commit_frame(&mut self, staged: HtmlCanvasElement) -> Result<(), JsValue> {
        // No resize occurs here. A failed copy leaves the previous pixels intact.
        self.context.set_global_composite_operation("copy")?;
        self.context
            .draw_image_with_html_canvas_element(&staged, 0.0, 0.0)?;
        Ok(())
    }
}

/// Set the canvas size and create its painter.
fn attach_painter(
    canvas: &HtmlCanvasElement,
    metrics: CanvasMetrics,
) -> Result<(CanvasPainter, CanvasRenderingContext2d), JsValue> {
    let (target_w, target_h) = metrics.backing_size();
    if canvas.width() != target_w || canvas.height() != target_h {
        canvas.set_width(target_w);
        canvas.set_height(target_h);
    }
    let context = drawing_context(canvas)?;
    let painter = CanvasPainter::new(context.clone());
    Ok((painter, context))
}

/// Keep transparent pixels in the staged image.
fn drawing_context(canvas: &HtmlCanvasElement) -> Result<CanvasRenderingContext2d, JsValue> {
    let opts = js_sys::Object::new();
    js_sys::Reflect::set(&opts, &"alpha".into(), &JsValue::from(true))
        .map_err(|_| JsValue::from_str("failed to set canvas context alpha option"))?;
    js_sys::Reflect::set(&opts, &"desynchronized".into(), &JsValue::from(true))
        .map_err(|_| JsValue::from_str("failed to set canvas context desynchronized option"))?;
    canvas
        .get_context_with_context_options("2d", &opts)?
        .ok_or_else(|| JsValue::from_str("Canvas2D unavailable"))
        .map(|c| c.unchecked_into::<CanvasRenderingContext2d>())
}

fn detached(canvas: &HtmlCanvasElement) -> Result<HtmlCanvasElement, JsValue> {
    canvas
        .owner_document()
        .ok_or_else(|| JsValue::from_str("canvas has no document"))?
        .create_element("canvas")?
        .dyn_into()
        .map_err(Into::into)
}
