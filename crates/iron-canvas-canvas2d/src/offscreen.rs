use iron_canvas_core::{
    CanvasMetrics, PixelRect, Point,
    painter::{Painter, TextMetrics},
    scene::{FrameChange, FrameScene, GridScene, RenderBackend},
};
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{OffscreenCanvas, OffscreenCanvasRenderingContext2d};

use crate::CanvasPainter;

/// Draw complete frames in a worker. The host presents the committed surface.
pub struct OffscreenSceneBackend {
    metrics: CanvasMetrics,
    metrics_painter: CanvasPainter,
    surface: Option<OffscreenCanvas>,
}

impl OffscreenSceneBackend {
    pub fn new(metrics: CanvasMetrics) -> Result<Self, JsValue> {
        Ok(Self {
            metrics,
            metrics_painter: painter(&OffscreenCanvas::new(1, 1)?)?,
            surface: None,
        })
    }

    pub fn surface(&self) -> Option<&OffscreenCanvas> {
        self.surface.as_ref()
    }
}

impl RenderBackend for OffscreenSceneBackend {
    type StagedFrame = OffscreenCanvas;
    type Error = JsValue;

    fn metrics(&self) -> &dyn TextMetrics {
        &self.metrics_painter
    }

    fn stage_frame(&mut self, scene: &GridScene) -> Result<OffscreenCanvas, JsValue> {
        let (width, height) = self.metrics.logical_extent();
        if scene.clip
            != (PixelRect {
                top_left: Point { x: 0, y: 0 },
                width,
                height,
            })
        {
            return Err(JsValue::from_str(
                "Scene dimensions differ from the target.",
            ));
        }
        let (width, height) = self.metrics.backing_size();
        if width == 0 || height == 0 {
            return Err(JsValue::from_str("A canvas backing dimension is zero."));
        }
        let canvas = OffscreenCanvas::new(width, height)?;
        let painter = painter(&canvas)?;
        painter.apply_dpr_transform(self.metrics.dpr());
        painter.reset_text_defaults();
        scene.paint(&painter);
        Ok(canvas)
    }

    fn stage_layers(
        &mut self,
        frame: &FrameScene<'_>,
        _change: FrameChange,
    ) -> Result<OffscreenCanvas, JsValue> {
        if frame.overlay.passes.is_empty() {
            self.stage_frame(frame.grid)
        } else {
            self.stage_frame(&frame.combined())
        }
    }

    fn commit_frame(&mut self, staged: OffscreenCanvas) -> Result<(), JsValue> {
        self.surface = Some(staged);
        Ok(())
    }
}

fn painter(canvas: &OffscreenCanvas) -> Result<CanvasPainter, JsValue> {
    let context = canvas
        .get_context("2d")?
        .ok_or_else(|| JsValue::from_str("Offscreen Canvas 2D is unavailable."))?
        .dyn_into::<OffscreenCanvasRenderingContext2d>()?;
    Ok(CanvasPainter::from_offscreen(context))
}
