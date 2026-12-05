//! Complete scene drawing and publication to a fixed-size browser canvas.
//!
//! The backend keeps the grid layer of the last committed frame. An overlay-only
//! update redraws the overlay layer and composites it over those retained
//! grid pixels, so grid commands and grid rasterization do not repeat.
use crate::CanvasPainter;
use iron_canvas_core::{
    CanvasMetrics,
    painter::TextMetrics,
    scene::{FrameChange, FrameScene, GridScene, RenderBackend},
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, ImageBitmap};

use super::{
    OffscreenSceneBackend, OffscreenStagedFrame,
    context_health::{CanvasImage, ContextHealth},
    layers::{LayerRasterizer, RasterImage, RetainedLayers, StagedLayers},
    raster_context_options,
};

/// Present frames to a fixed-size HTML canvas.
/// Request a frame on `contextrestored` to repaint an idle target.
pub struct Canvas2dSceneBackend {
    canvas: HtmlCanvasElement,
    context: CanvasRenderingContext2d,
    health: ContextHealth,
    metrics: CanvasMetrics,
    raster: PageRaster,
}

enum PageRaster {
    Offscreen(OffscreenSceneBackend),
    Html {
        metrics_painter: CanvasPainter,
        layers: RetainedLayers<CanvasImage<HtmlCanvasElement>>,
    },
}

/// Staged pixels for one frame.
pub struct Canvas2dStagedFrame(PageFrame);

enum PageFrame {
    Offscreen(OffscreenStagedFrame),
    Html(StagedLayers<CanvasImage<HtmlCanvasElement>>),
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
        let health = ContextHealth::new(canvas.as_ref(), context.as_ref())?;
        // Use the worker's raster surfaces when the page supports it.
        // Keep detached HTML surfaces for browsers without offscreen 2D.
        let raster = match OffscreenSceneBackend::new(metrics) {
            Ok(backend) => PageRaster::Offscreen(backend),
            Err(_) => {
                let metrics_context = detached(&canvas)?
                    .get_context("2d")?
                    .ok_or_else(|| JsValue::from_str("Canvas2D metrics unavailable"))?
                    .dyn_into::<CanvasRenderingContext2d>()?;
                PageRaster::Html {
                    metrics_painter: CanvasPainter::new(metrics_context),
                    layers: RetainedLayers::new(metrics),
                }
            }
        };
        let (width, height) = metrics.backing_size();
        canvas.set_width(width);
        canvas.set_height(height);
        context.set_global_composite_operation("copy")?;
        context.set_image_smoothing_enabled(false);
        context.save();
        Ok(Self {
            canvas,
            context,
            health,
            metrics,
            raster,
        })
    }
    pub fn canvas(&self) -> &HtmlCanvasElement {
        &self.canvas
    }

    /// Present a worker bitmap at the target's backing size.
    /// The caller retains ownership of the bitmap.
    pub fn present_bitmap(&self, bitmap: &ImageBitmap) -> Result<(), JsValue> {
        if (bitmap.width(), bitmap.height()) != self.metrics.backing_size() {
            return Err(JsValue::from_str(
                "Bitmap dimensions differ from the target.",
            ));
        }
        self.prepare_presentation()?;
        self.context
            .draw_image_with_image_bitmap(bitmap, 0.0, 0.0)?;
        self.health.mark_presented()
    }

    fn prepare_presentation(&self) -> Result<(), JsValue> {
        if (self.canvas.width(), self.canvas.height()) != self.metrics.backing_size() {
            return Err(JsValue::from_str("Canvas backing dimensions changed."));
        }
        self.health.check_available()?;
        // Restore the unclipped copy state without clearing the previous image.
        self.context.restore();
        // A write to the canvas dimensions can clear the saved state even
        // when the dimensions stay the same. Set copy again for that case.
        self.context.set_global_composite_operation("copy")?;
        self.context.set_image_smoothing_enabled(false);
        self.context.save();
        Ok(())
    }
}

impl LayerRasterizer for Canvas2dSceneBackend {
    type Image = CanvasImage<HtmlCanvasElement>;

    fn paint(&self, scene: &GridScene) -> Result<Self::Image, JsValue> {
        // Draw into a separate canvas to preserve the visible frame on failure.
        let metrics = self.metrics;
        HtmlRasterSurface::new(&self.canvas, metrics)?.paint(scene, metrics.dpr())
    }

    fn compose(
        &self,
        grid: &Self::Image,
        overlay: Option<&Self::Image>,
    ) -> Result<Self::Image, JsValue> {
        match overlay {
            Some(overlay) => {
                HtmlRasterSurface::new(&grid.canvas, self.metrics)?.composite(grid, overlay)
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
        match &self.raster {
            PageRaster::Offscreen(backend) => backend.metrics(),
            PageRaster::Html {
                metrics_painter, ..
            } => metrics_painter,
        }
    }

    fn needs_repaint(&self) -> bool {
        self.health.check_pixels().is_err()
    }

    /// Treat a complete scene as a new grid layer with no overlay paint.
    fn stage_frame(&mut self, scene: &GridScene) -> Result<Canvas2dStagedFrame, JsValue> {
        self.stage_layers(
            &FrameScene {
                grid: scene,
                overlay: &scene.empty_like(),
            },
            FrameChange::Full,
        )
    }

    fn stage_layers(
        &mut self,
        frame: &FrameScene<'_>,
        change: FrameChange,
    ) -> Result<Canvas2dStagedFrame, JsValue> {
        self.health.check_available()?;
        let staged = match &self.raster {
            PageRaster::Offscreen(backend) => PageFrame::Offscreen(backend.stage(frame, change)?),
            PageRaster::Html { layers, .. } => {
                PageFrame::Html(layers.stage_layers(frame, change, self)?)
            }
        };
        Ok(Canvas2dStagedFrame(staged))
    }

    fn commit_frame(&mut self, staged: Canvas2dStagedFrame) -> Result<(), JsValue> {
        self.prepare_presentation()?;
        match (&mut self.raster, staged.0) {
            (PageRaster::Offscreen(backend), PageFrame::Offscreen(frame)) => {
                backend.present(frame, |canvas| {
                    self.context
                        .draw_image_with_offscreen_canvas(canvas, 0.0, 0.0)?;
                    self.health.mark_presented()
                })
            }
            (PageRaster::Html { layers, .. }, PageFrame::Html(frame)) => {
                layers.commit(frame, |image, _| {
                    self.context
                        .draw_image_with_html_canvas_element(&image.canvas, 0.0, 0.0)?;
                    self.health.mark_presented()
                })
            }
            _ => Err(JsValue::from_str(
                "Staged frame uses a different canvas type.",
            )),
        }
    }
}

struct HtmlRasterSurface {
    image: CanvasImage<HtmlCanvasElement>,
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
        let health = ContextHealth::new(canvas.as_ref(), context.as_ref())?;
        Ok(Self {
            image: CanvasImage::new(canvas, health),
            context,
        })
    }

    fn paint(self, scene: &GridScene, dpr: f64) -> Result<CanvasImage<HtmlCanvasElement>, JsValue> {
        self.context.set_transform(1.0, 0.0, 0.0, 1.0, 0.0, 0.0)?;
        self.context.clear_rect(
            0.0,
            0.0,
            f64::from(self.image.canvas.width()),
            f64::from(self.image.canvas.height()),
        );
        let painter = CanvasPainter::new(self.context);
        painter.prepare_raster(dpr)?;
        scene.paint(&painter);
        self.image.check_pixels()?;
        Ok(self.image)
    }

    /// Draw the grid first, then blend the overlay image over it.
    fn composite(
        self,
        grid: &CanvasImage<HtmlCanvasElement>,
        overlay: &CanvasImage<HtmlCanvasElement>,
    ) -> Result<CanvasImage<HtmlCanvasElement>, JsValue> {
        self.context
            .draw_image_with_html_canvas_element(&grid.canvas, 0.0, 0.0)?;
        self.context
            .draw_image_with_html_canvas_element(&overlay.canvas, 0.0, 0.0)?;
        self.image.check_pixels()?;
        Ok(self.image)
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
