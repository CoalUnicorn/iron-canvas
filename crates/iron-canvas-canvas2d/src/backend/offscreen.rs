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
    surface: Option<PublishedSurface>,
}

// The host can transfer or draw on its canvas. Keep the committed image private.
struct PublishedSurface {
    image: CanvasImage<OffscreenCanvas>,
    view: OffscreenCanvas,
    context: OffscreenCanvasRenderingContext2d,
    health: ContextHealth,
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

    /// Copy the committed pixels to the host canvas. A bitmap transfer from
    /// this canvas leaves the committed image available for the next call.
    pub fn surface(&self) -> Option<&OffscreenCanvas> {
        let output = self.surface.as_ref()?;
        output.image.check_pixels().ok()?;
        output.health.check_available().ok()?;
        // Reset drawing state because the host owns this view between calls.
        output.view.set_width(output.image.canvas.width());
        if output.view.height() != output.image.canvas.height() {
            output.view.set_height(output.image.canvas.height());
        }
        output
            .context
            .draw_image_with_offscreen_canvas(&output.image.canvas, 0.0, 0.0)
            .ok()?;
        output.health.mark_presented().ok()?;
        Some(&output.view)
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
        let metrics = self.layers.metrics();
        let bitmap = self.layers.commit(staged.0, |image, grid| {
            // Transfer consumes the source. Copy only when the output is the retained grid.
            let image = if image.canvas == grid.canvas {
                let (copy, context) = Self::raster_surface(metrics)?;
                context.draw_image_with_offscreen_canvas(&grid.canvas, 0.0, 0.0)?;
                copy.check_pixels()?;
                copy
            } else {
                image
            };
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

    /// Publish the pixels to an HTML target. Keep the previous grid if the copy fails.
    pub(super) fn present(
        &mut self,
        staged: OffscreenStagedFrame,
        copy: impl FnOnce(&OffscreenCanvas) -> Result<(), JsValue>,
    ) -> Result<(), JsValue> {
        self.layers.commit(staged.0, |image, _| copy(&image.canvas))
    }

    pub(super) fn stage(
        &self,
        frame: &FrameScene<'_>,
        change: FrameChange,
    ) -> Result<OffscreenStagedFrame, JsValue> {
        self.layers
            .stage_layers(frame, change, self)
            .map(OffscreenStagedFrame)
    }

    fn raster_surface(
        metrics: CanvasMetrics,
    ) -> Result<
        (
            CanvasImage<OffscreenCanvas>,
            OffscreenCanvasRenderingContext2d,
        ),
        JsValue,
    > {
        let (width, height) = metrics.backing_size();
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
        let (image, context) = Self::raster_surface(self.layers.metrics())?;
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
        let Some(overlay) = overlay else {
            return Ok(grid.clone());
        };
        let (image, context) = Self::raster_surface(self.layers.metrics())?;
        context.draw_image_with_offscreen_canvas(&grid.canvas, 0.0, 0.0)?;
        context.draw_image_with_offscreen_canvas(&overlay.canvas, 0.0, 0.0)?;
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
        self.surface.as_ref().is_some_and(|output| {
            output.image.check_pixels().is_err() || output.health.check_available().is_err()
        })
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
        self.stage(frame, change)
    }

    fn commit_frame(&mut self, staged: OffscreenStagedFrame) -> Result<(), JsValue> {
        self.surface = Some(self.layers.commit(staged.0, |image, _| {
            let view = OffscreenCanvas::new(0, 0)?;
            let context = view
                .get_context("2d")?
                .ok_or_else(|| JsValue::from_str("Offscreen Canvas 2D is unavailable."))?
                .dyn_into::<OffscreenCanvasRenderingContext2d>()?;
            let health = ContextHealth::new(view.as_ref(), context.as_ref())?;
            Ok(PublishedSurface {
                image,
                view,
                context,
                health,
            })
        })?);
        Ok(())
    }
}
