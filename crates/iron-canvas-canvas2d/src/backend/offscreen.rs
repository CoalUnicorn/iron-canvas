use iron_canvas_core::{
    CanvasMetrics,
    painter::TextMetrics,
    scene::{FrameChange, FrameScene, GridScene, RenderBackend},
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{ImageBitmap, OffscreenCanvas, OffscreenCanvasRenderingContext2d};

use crate::CanvasPainter;

use super::{
    context_health::{CanvasImage, ContextHealth},
    layers::{LayerRasterizer, RasterImage, RetainedLayers, StagedLayers},
    raster_context_options,
};

/// Draw frames on an offscreen canvas. Keep grid pixels for overlay updates.
pub struct OffscreenSceneBackend {
    layers: RetainedLayers<CanvasImage<OffscreenCanvas>>,
    metrics_painter: CanvasPainter,
    surface: Option<CanvasImage<OffscreenCanvas>>,
}

/// Staged pixels for one offscreen frame.
pub struct OffscreenStagedFrame(StagedLayers<CanvasImage<OffscreenCanvas>>);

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
        self.surface
            .as_ref()
            .filter(|image| image.check_pixels().is_ok())
            .map(|image| &image.canvas)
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
        let bitmap = self.layers.commit(staged.0, |image| {
            let bitmap = image.canvas.transfer_to_image_bitmap()?;
            if let Err(error) = image.check_pixels() {
                bitmap.close();
                return Err(error);
            }
            Ok(bitmap)
        })?;
        self.surface = None;
        Ok(bitmap)
    }

    fn raster_surface(
        &self,
    ) -> Result<
        (
            CanvasImage<OffscreenCanvas>,
            OffscreenCanvasRenderingContext2d,
        ),
        JsValue,
    > {
        let (width, height) = self.layers.metrics().backing_size();
        let canvas = OffscreenCanvas::new(width, height)?;
        let context = canvas
            .get_context_with_context_options("2d", &raster_context_options()?)?
            .ok_or_else(|| JsValue::from_str("Offscreen Canvas 2D is unavailable."))?
            .dyn_into::<OffscreenCanvasRenderingContext2d>()?;
        context.set_global_composite_operation("source-over")?;
        let health = ContextHealth::new(canvas.as_ref(), context.as_ref())?;
        Ok((CanvasImage::new(canvas, health), context))
    }
}

impl LayerRasterizer for OffscreenSceneBackend {
    type Image = CanvasImage<OffscreenCanvas>;

    fn paint(&self, scene: &GridScene) -> Result<Self::Image, JsValue> {
        let (image, context) = self.raster_surface()?;
        let painter = CanvasPainter::from_offscreen(context);
        painter.prepare_raster(self.layers.metrics().dpr())?;
        scene.paint(&painter);
        image.check_pixels()?;
        Ok(image)
    }

    fn compose(
        &self,
        grid: &Self::Image,
        overlay: Option<&Self::Image>,
    ) -> Result<Self::Image, JsValue> {
        // Bitmap transfer replaces the output pixels. Use a separate surface
        // even when the grid is the only layer.
        let (image, context) = self.raster_surface()?;
        context.draw_image_with_offscreen_canvas(&grid.canvas, 0.0, 0.0)?;
        if let Some(overlay) = overlay {
            context.draw_image_with_offscreen_canvas(&overlay.canvas, 0.0, 0.0)?;
        }
        image.check_pixels()?;
        Ok(image)
    }
}

impl RenderBackend for OffscreenSceneBackend {
    type StagedFrame = OffscreenStagedFrame;
    type Error = JsValue;

    fn metrics(&self) -> &dyn TextMetrics {
        &self.metrics_painter
    }

    fn needs_repaint(&self) -> bool {
        self.surface
            .as_ref()
            .is_some_and(|image| image.check_pixels().is_err())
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
