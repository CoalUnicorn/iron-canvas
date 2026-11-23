use iron_canvas_core::{
    CanvasMetrics,
    painter::{Painter, TextMetrics},
    scene::{FrameChange, FrameScene, GridScene, RenderBackend},
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{ImageBitmap, OffscreenCanvas, OffscreenCanvasRenderingContext2d};

use crate::CanvasPainter;

use super::{
    layers::{LayerRasterizer, RetainedLayers, StagedLayers},
    raster_context_options,
};

/// Draw frames on an offscreen canvas. Keep grid pixels for overlay updates.
pub struct OffscreenSceneBackend {
    layers: RetainedLayers<OffscreenCanvas>,
    metrics_painter: CanvasPainter,
    surface: Option<OffscreenCanvas>,
}

/// Staged pixels for one offscreen frame.
pub struct OffscreenStagedFrame(StagedLayers<OffscreenCanvas>);

impl OffscreenSceneBackend {
    pub fn new(metrics: CanvasMetrics) -> Result<Self, JsValue> {
        let canvas = OffscreenCanvas::new(1, 1)?;
        let context = canvas
            .get_context("2d")?
            .ok_or_else(|| JsValue::from_str("Offscreen Canvas 2D is unavailable."))?
            .dyn_into::<OffscreenCanvasRenderingContext2d>()?;
        Ok(Self {
            layers: RetainedLayers::new(metrics),
            metrics_painter: CanvasPainter::from_offscreen(context),
            surface: None,
        })
    }

    /// Get the output from a surface commit. Bitmap commits clear this output.
    pub fn surface(&self) -> Option<&OffscreenCanvas> {
        self.surface.as_ref()
    }

    /// Stage an overlay over the last committed grid.
    /// Use this method when the overlay matches that grid.
    /// Return an error when no grid is available.
    pub fn stage_overlay(&self, overlay: &GridScene) -> Result<OffscreenStagedFrame, JsValue> {
        self.layers
            .stage(None, overlay, FrameChange::OverlayOnly, self)
            .map(OffscreenStagedFrame)
    }

    /// Take a transferable bitmap from the staged output.
    /// Retain its grid only after the transfer succeeds. The caller owns the bitmap.
    pub fn commit_bitmap(&mut self, staged: OffscreenStagedFrame) -> Result<ImageBitmap, JsValue> {
        let bitmap = self
            .layers
            .commit(staged.0, |image| image.transfer_to_image_bitmap())?;
        self.surface = None;
        Ok(bitmap)
    }

    fn raster_surface(
        &self,
    ) -> Result<(OffscreenCanvas, OffscreenCanvasRenderingContext2d), JsValue> {
        let (width, height) = self.layers.metrics().backing_size();
        let canvas = OffscreenCanvas::new(width, height)?;
        let context = canvas
            .get_context_with_context_options("2d", &raster_context_options()?)?
            .ok_or_else(|| JsValue::from_str("Offscreen Canvas 2D is unavailable."))?
            .dyn_into::<OffscreenCanvasRenderingContext2d>()?;
        context.set_global_composite_operation("source-over")?;
        Ok((canvas, context))
    }
}

impl LayerRasterizer for OffscreenSceneBackend {
    type Image = OffscreenCanvas;

    fn paint(&self, scene: &GridScene) -> Result<OffscreenCanvas, JsValue> {
        let (canvas, context) = self.raster_surface()?;
        let painter = CanvasPainter::from_offscreen(context);
        painter.apply_dpr_transform(self.layers.metrics().dpr());
        painter.reset_text_defaults();
        scene.paint(&painter);
        Ok(canvas)
    }

    fn compose(
        &self,
        grid: &OffscreenCanvas,
        overlay: Option<&OffscreenCanvas>,
    ) -> Result<OffscreenCanvas, JsValue> {
        // Bitmap transfer replaces the output pixels. Use a separate surface
        // even when the grid is the only layer.
        let (image, context) = self.raster_surface()?;
        context.draw_image_with_offscreen_canvas(grid, 0.0, 0.0)?;
        if let Some(overlay) = overlay {
            context.draw_image_with_offscreen_canvas(overlay, 0.0, 0.0)?;
        }
        Ok(image)
    }
}

impl RenderBackend for OffscreenSceneBackend {
    type StagedFrame = OffscreenStagedFrame;
    type Error = JsValue;

    fn metrics(&self) -> &dyn TextMetrics {
        &self.metrics_painter
    }

    fn stage_frame(&mut self, scene: &GridScene) -> Result<OffscreenStagedFrame, JsValue> {
        self.layers
            .stage_frame(scene, self)
            .map(OffscreenStagedFrame)
    }

    fn stage_layers(
        &mut self,
        frame: &FrameScene<'_>,
        change: FrameChange,
    ) -> Result<OffscreenStagedFrame, JsValue> {
        self.layers
            .stage_layers(frame, change, self)
            .map(OffscreenStagedFrame)
    }

    fn commit_frame(&mut self, staged: OffscreenStagedFrame) -> Result<(), JsValue> {
        self.surface = Some(self.layers.commit(staged.0, Ok)?);
        Ok(())
    }
}
