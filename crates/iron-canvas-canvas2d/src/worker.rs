//! Rasterize worker messages without access to the page or workbook.

use iron_canvas_core::{
    CanvasMetrics, CanvasSize,
    scene::{
        FrameChange, FrameScene, RenderBackend,
        worker::{WorkerFrame, WorkerLayers},
    },
};
use wasm_bindgen::JsValue;
use web_sys::ImageBitmap;

use crate::OffscreenSceneBackend;

/// Render worker frames and track the grid confirmed by the last bitmap.
pub struct WorkerRasterizer {
    metrics: CanvasMetrics,
    backend: OffscreenSceneBackend,
    grid_id: Option<u32>,
}

impl WorkerRasterizer {
    /// Check that the worker can create an offscreen 2D context.
    pub fn new() -> Result<Self, JsValue> {
        let metrics = CanvasMetrics::new(CanvasSize { w: 1.0, h: 1.0 }, 1.0)
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        Self::with_metrics(metrics)
    }

    fn with_metrics(metrics: CanvasMetrics) -> Result<Self, JsValue> {
        Ok(Self {
            metrics,
            backend: OffscreenSceneBackend::new(metrics)?,
            grid_id: None,
        })
    }

    /// Draw a validated frame. Return its attempt ID and transferable bitmap.
    pub fn render(&mut self, bytes: &[u8]) -> Result<(u32, ImageBitmap), JsValue> {
        let frame =
            WorkerFrame::decode(bytes).map_err(|error| JsValue::from_str(&error.to_string()))?;
        let metrics = frame
            .metrics()
            .map_err(|error| JsValue::from_str(&error.to_string()))?;
        if metrics == self.metrics {
            return self.render_frame(frame);
        }
        if matches!(frame.layers, WorkerLayers::Overlay { .. }) {
            return Err(JsValue::from_str(
                "Overlay frame uses different canvas metrics.",
            ));
        }
        let mut replacement = Self::with_metrics(metrics)?;
        let output = replacement.render_frame(frame)?;
        *self = replacement;
        Ok(output)
    }

    fn render_frame(&mut self, frame: WorkerFrame) -> Result<(u32, ImageBitmap), JsValue> {
        let staged = match &frame.layers {
            WorkerLayers::Full { grid, overlay } => self
                .backend
                .stage_layers(&FrameScene { grid, overlay }, FrameChange::Full)?,
            WorkerLayers::Overlay { overlay } => {
                if self.grid_id != Some(frame.grid_id) {
                    return Err(JsValue::from_str(
                        "Worker does not have the requested grid.",
                    ));
                }
                self.backend.stage_overlay(overlay)?
            }
        };
        let bitmap = self.backend.commit_bitmap(staged)?;
        self.grid_id = Some(frame.grid_id);
        Ok((frame.attempt, bitmap))
    }
}
