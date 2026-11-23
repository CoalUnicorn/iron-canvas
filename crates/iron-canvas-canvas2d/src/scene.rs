//! Complete scene drawing and publication to a fixed-size browser canvas.
//!
//! The backend keeps the grid layer of the last committed frame. An overlay-only
//! update redraws the overlay layer and composites it over those retained
//! grid pixels, so grid commands and grid rasterization do not repeat.
use crate::CanvasPainter;
use iron_canvas_core::{
    CanvasMetrics, PixelRect, Point,
    painter::{Painter, TextMetrics},
    scene::{FrameChange, FrameScene, GridScene, RenderBackend},
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, js_sys};

pub struct Canvas2dSceneBackend {
    canvas: HtmlCanvasElement,
    context: CanvasRenderingContext2d,
    metrics_painter: CanvasPainter,
    metrics: CanvasMetrics,
    /// Retained grid layer of the last committed frame.
    grid: Option<HtmlCanvasElement>,
}

/// Staged pixels for one frame. `grid` carries a replacement grid layer.
pub struct Canvas2dStagedFrame {
    composite: HtmlCanvasElement,
    grid: Option<HtmlCanvasElement>,
}

impl Canvas2dSceneBackend {
    /// Initialize an empty target. Dimensions stay fixed for this session.
    /// Construct a new backend to change them; construction clears the target.
    /// The backend owns the target's pixels and drawing-state stack. Use the
    /// canvas handle for DOM access or readback while the backend owns it.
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
        context.save();
        Ok(Self {
            canvas,
            context,
            metrics_painter: CanvasPainter::new(metrics_context),
            metrics,
            grid: None,
        })
    }
    pub fn canvas(&self) -> &HtmlCanvasElement {
        &self.canvas
    }

    /// Draw a complete scene into a detached canvas of the target size.
    fn draw_scene(&self, scene: &GridScene) -> Result<HtmlCanvasElement, JsValue> {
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
        painter.apply_dpr_transform(self.metrics.dpr());
        painter.reset_text_defaults();
        scene.paint(&painter);
        Ok(canvas)
    }
}

impl RenderBackend for Canvas2dSceneBackend {
    type StagedFrame = Canvas2dStagedFrame;
    type Error = JsValue;

    fn metrics(&self) -> &dyn TextMetrics {
        &self.metrics_painter
    }

    /// Treat a complete scene as a new grid layer with no overlay paint.
    fn stage_frame(&mut self, scene: &GridScene) -> Result<Canvas2dStagedFrame, JsValue> {
        let overlay = scene.empty_like();
        self.stage_layers(
            &FrameScene {
                grid: scene,
                overlay: &overlay,
            },
            FrameChange::Full,
        )
    }

    fn stage_layers(
        &mut self,
        frame: &FrameScene<'_>,
        change: FrameChange,
    ) -> Result<Canvas2dStagedFrame, JsValue> {
        let (backing_width, backing_height) = self.metrics.backing_size();
        if backing_width == 0 || backing_height == 0 {
            return Err(JsValue::from_str("A canvas backing dimension is zero."));
        }
        let (width, height) = self.metrics.logical_extent();
        if frame.grid.clip
            != (PixelRect {
                top_left: Point::default(),
                width,
                height,
            })
        {
            return Err(JsValue::from_str(
                "Scene dimensions differ from the target.",
            ));
        }
        // Draw the grid when its inputs changed, or when no grid image is
        // retained yet. Only a retained grid makes an overlay-only update valid.
        let draw_grid = change == FrameChange::Full || self.grid.is_none();
        let staged_grid = if draw_grid {
            Some(self.draw_scene(frame.grid)?)
        } else {
            None
        };
        let grid = staged_grid
            .as_ref()
            .or(self.grid.as_ref())
            .expect("a grid image is staged or retained");
        let overlay = frame.overlay.with_viewport(frame.grid.clip);
        let overlay = if overlay.passes.is_empty() {
            None
        } else {
            Some(self.draw_scene(&overlay)?)
        };
        // A frame without overlay paint needs no copy. Otherwise one composite
        // keeps the single visible publication below.
        let composite = match &overlay {
            Some(overlay) => composite(grid, overlay, self.metrics)?,
            None => grid.clone(),
        };
        Ok(Canvas2dStagedFrame {
            composite,
            grid: staged_grid,
        })
    }

    fn commit_frame(&mut self, staged: Canvas2dStagedFrame) -> Result<(), JsValue> {
        if (self.canvas.width(), self.canvas.height()) != self.metrics.backing_size() {
            return Err(JsValue::from_str("Canvas backing dimensions changed."));
        }
        // Restore the unclipped copy state without clearing the previous image.
        self.context.restore();
        // A write to the canvas dimensions can clear the saved state even
        // when the dimensions stay the same. Set copy again for that case.
        self.context.set_global_composite_operation("copy")?;
        self.context.save();
        self.context
            .draw_image_with_html_canvas_element(&staged.composite, 0.0, 0.0)?;
        if let Some(grid) = staged.grid {
            self.grid = Some(grid);
        }
        Ok(())
    }
}

/// Draw the overlay layer over the retained grid layer into one image.
fn composite(
    grid: &HtmlCanvasElement,
    overlay: &HtmlCanvasElement,
    metrics: CanvasMetrics,
) -> Result<HtmlCanvasElement, JsValue> {
    let canvas = detached(grid)?;
    let (width, height) = metrics.backing_size();
    canvas.set_width(width);
    canvas.set_height(height);
    let context = drawing_context(&canvas)?;
    context.set_global_composite_operation("source-over")?;
    context.draw_image_with_html_canvas_element(grid, 0.0, 0.0)?;
    context.draw_image_with_html_canvas_element(overlay, 0.0, 0.0)?;
    Ok(canvas)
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
