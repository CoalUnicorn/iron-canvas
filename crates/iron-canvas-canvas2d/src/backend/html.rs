//! Complete scene drawing and publication to a fixed-size browser canvas.
//!
//! The backend keeps the grid layer of the last committed frame. An overlay-only
//! update redraws the overlay layer and composites it over those retained
//! grid pixels, so grid commands and grid rasterization do not repeat.
use crate::CanvasPainter;
use iron_canvas_core::{
    CanvasMetrics,
    painter::{Painter, TextMetrics},
    scene::{FrameChange, FrameScene, GridScene, RenderBackend},
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, ImageBitmap};

use super::{
    layers::{LayerRasterizer, RetainedLayers, StagedLayers},
    raster_context_options,
};

pub struct Canvas2dSceneBackend {
    canvas: HtmlCanvasElement,
    context: CanvasRenderingContext2d,
    metrics_painter: CanvasPainter,
    layers: RetainedLayers<HtmlCanvasElement>,
}

/// Staged pixels for one frame.
pub struct Canvas2dStagedFrame(StagedLayers<HtmlCanvasElement>);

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
            layers: RetainedLayers::new(metrics),
        })
    }
    pub fn canvas(&self) -> &HtmlCanvasElement {
        &self.canvas
    }

    /// Present a worker bitmap at the target's backing size.
    /// The caller retains ownership of the bitmap.
    pub fn present_bitmap(&self, bitmap: &ImageBitmap) -> Result<(), JsValue> {
        if (bitmap.width(), bitmap.height()) != self.layers.metrics().backing_size() {
            return Err(JsValue::from_str(
                "Bitmap dimensions differ from the target.",
            ));
        }
        self.prepare_presentation()?;
        self.context.draw_image_with_image_bitmap(bitmap, 0.0, 0.0)
    }

    fn prepare_presentation(&self) -> Result<(), JsValue> {
        if (self.canvas.width(), self.canvas.height()) != self.layers.metrics().backing_size() {
            return Err(JsValue::from_str("Canvas backing dimensions changed."));
        }
        // Restore the unclipped copy state without clearing the previous image.
        self.context.restore();
        // A write to the canvas dimensions can clear the saved state even
        // when the dimensions stay the same. Set copy again for that case.
        self.context.set_global_composite_operation("copy")?;
        self.context.save();
        Ok(())
    }
}

impl LayerRasterizer for Canvas2dSceneBackend {
    type Image = HtmlCanvasElement;

    fn paint(&self, scene: &GridScene) -> Result<HtmlCanvasElement, JsValue> {
        // Draw into a separate canvas to preserve the visible frame on failure.
        let metrics = self.layers.metrics();
        HtmlRasterSurface::new(&self.canvas, metrics)?.paint(scene, metrics.dpr())
    }

    fn compose(
        &self,
        grid: &HtmlCanvasElement,
        overlay: Option<&HtmlCanvasElement>,
    ) -> Result<HtmlCanvasElement, JsValue> {
        match overlay {
            Some(overlay) => {
                HtmlRasterSurface::new(grid, self.layers.metrics())?.composite(grid, overlay)
            }
            // The page copies the output without consuming the source pixels.
            None => Ok(grid.clone()),
        }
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
        self.layers
            .stage_frame(scene, self)
            .map(Canvas2dStagedFrame)
    }

    fn stage_layers(
        &mut self,
        frame: &FrameScene<'_>,
        change: FrameChange,
    ) -> Result<Canvas2dStagedFrame, JsValue> {
        self.layers
            .stage_layers(frame, change, self)
            .map(Canvas2dStagedFrame)
    }

    fn commit_frame(&mut self, staged: Canvas2dStagedFrame) -> Result<(), JsValue> {
        self.prepare_presentation()?;
        self.layers.commit(staged.0, |image| {
            self.context
                .draw_image_with_html_canvas_element(&image, 0.0, 0.0)
        })
    }
}

struct HtmlRasterSurface {
    canvas: HtmlCanvasElement,
    context: CanvasRenderingContext2d,
}

impl HtmlRasterSurface {
    fn new(reference: &HtmlCanvasElement, metrics: CanvasMetrics) -> Result<Self, JsValue> {
        let canvas = detached(reference)?;
        let (width, height) = metrics.backing_size();
        canvas.set_width(width);
        canvas.set_height(height);

        let context = canvas
            .get_context_with_context_options("2d", &raster_context_options()?)?
            .ok_or_else(|| JsValue::from_str("Canvas2D unavailable"))?
            .unchecked_into::<CanvasRenderingContext2d>();
        context.set_global_composite_operation("source-over")?;
        Ok(Self { canvas, context })
    }

    fn paint(self, scene: &GridScene, dpr: f64) -> Result<HtmlCanvasElement, JsValue> {
        self.context.set_transform(1.0, 0.0, 0.0, 1.0, 0.0, 0.0)?;
        self.context.clear_rect(
            0.0,
            0.0,
            f64::from(self.canvas.width()),
            f64::from(self.canvas.height()),
        );
        let painter = CanvasPainter::new(self.context);
        painter.apply_dpr_transform(dpr);
        painter.reset_text_defaults();
        scene.paint(&painter);
        Ok(self.canvas)
    }

    /// Draw the grid first, then blend the overlay image over it.
    fn composite(
        self,
        grid: &HtmlCanvasElement,
        overlay: &HtmlCanvasElement,
    ) -> Result<HtmlCanvasElement, JsValue> {
        self.context
            .draw_image_with_html_canvas_element(grid, 0.0, 0.0)?;
        self.context
            .draw_image_with_html_canvas_element(overlay, 0.0, 0.0)?;
        Ok(self.canvas)
    }
}

fn detached(canvas: &HtmlCanvasElement) -> Result<HtmlCanvasElement, JsValue> {
    canvas
        .owner_document()
        .ok_or_else(|| JsValue::from_str("canvas has no document"))?
        .create_element("canvas")?
        .dyn_into()
        .map_err(Into::into)
}
