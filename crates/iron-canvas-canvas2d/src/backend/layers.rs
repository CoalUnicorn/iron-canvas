//! Stage grid and overlay pixels before publication.

use iron_canvas_core::{
    CanvasMetrics, PixelRect, Point,
    scene::{FrameChange, FrameScene, GridScene},
};
use wasm_bindgen::JsValue;

pub(super) trait LayerRasterizer {
    type Image;

    fn paint(&self, scene: &GridScene) -> Result<Self::Image, JsValue>;
    fn compose(
        &self,
        grid: &Self::Image,
        overlay: Option<&Self::Image>,
    ) -> Result<Self::Image, JsValue>;
}

pub(super) trait RasterImage: Clone {
    fn check_pixels(&self) -> Result<(), JsValue>;
}

pub(super) struct StagedLayers<I> {
    image: I,
    grid: I,
    metrics: CanvasMetrics,
}

pub(super) struct RetainedLayers<I> {
    metrics: CanvasMetrics,
    grid: Option<I>,
}

impl<I: RasterImage> RetainedLayers<I> {
    pub(super) fn new(metrics: CanvasMetrics) -> Self {
        Self {
            metrics,
            grid: None,
        }
    }

    pub(super) fn metrics(&self) -> CanvasMetrics {
        self.metrics
    }

    pub(super) fn stage_frame(
        &self,
        scene: &GridScene,
        rasterizer: &impl LayerRasterizer<Image = I>,
    ) -> Result<StagedLayers<I>, JsValue> {
        self.stage(
            Some(scene),
            &scene.empty_like(),
            FrameChange::Full,
            rasterizer,
        )
    }

    pub(super) fn stage(
        &self,
        grid: Option<&GridScene>,
        overlay: &GridScene,
        change: FrameChange,
        rasterizer: &impl LayerRasterizer<Image = I>,
    ) -> Result<StagedLayers<I>, JsValue> {
        let (backing_width, backing_height) = self.metrics.backing_size();
        if backing_width == 0 || backing_height == 0 {
            return Err(JsValue::from_str("A canvas backing dimension is zero."));
        }
        let (width, height) = self.metrics.logical_extent();
        let viewport = PixelRect {
            top_left: Point::default(),
            width,
            height,
        };
        if grid.is_some_and(|grid| grid.clip != viewport) {
            return Err(JsValue::from_str(
                "Scene dimensions differ from the target.",
            ));
        }

        overlay.validate_clips().map_err(clip_error)?;
        let grid = match (&self.grid, change) {
            (Some(retained), FrameChange::OverlayOnly) if retained.check_pixels().is_ok() => {
                retained.clone()
            }
            _ => {
                // A restored context has no old pixels. Rebuild from the full
                // scene when available. An overlay-only message needs a new grid.
                let scene =
                    grid.ok_or_else(|| JsValue::from_str("No retained grid is available."))?;
                scene.validate_clips().map_err(clip_error)?;
                rasterizer.paint(scene)?
            }
        };
        // Paint the overlay into transparent pixels before blending it with
        // the grid. Direct overlay painting can round translucent colors differently.
        let overlay = overlay.with_viewport(viewport);
        let overlay = if overlay.passes.is_empty() {
            None
        } else {
            Some(rasterizer.paint(&overlay)?)
        };
        let image = rasterizer.compose(&grid, overlay.as_ref())?;
        if let Some(overlay) = &overlay {
            overlay.check_pixels()?;
        }
        Ok(StagedLayers {
            image,
            grid,
            metrics: self.metrics,
        })
    }

    pub(super) fn stage_layers(
        &self,
        frame: &FrameScene<'_>,
        change: FrameChange,
        rasterizer: &impl LayerRasterizer<Image = I>,
    ) -> Result<StagedLayers<I>, JsValue> {
        self.stage(Some(frame.grid), frame.overlay, change, rasterizer)
    }

    pub(super) fn commit<T>(
        &mut self,
        staged: StagedLayers<I>,
        publish: impl FnOnce(I, &I) -> Result<T, JsValue>,
    ) -> Result<T, JsValue> {
        if staged.metrics != self.metrics {
            return Err(JsValue::from_str(
                "Staged pixels use different canvas metrics.",
            ));
        }
        staged.grid.check_pixels()?;
        staged.image.check_pixels()?;
        let output = publish(staged.image, &staged.grid)?;
        // Retain the exact grid that produced this output after publication succeeds.
        self.grid = Some(staged.grid);
        Ok(output)
    }
}

fn clip_error(error: iron_canvas_core::scene::SceneClipError) -> JsValue {
    JsValue::from_str(&error.to_string())
}

#[cfg(test)]
mod tests {
    use iron_canvas_core::CanvasSize;

    use super::{CanvasMetrics, JsValue, RasterImage, RetainedLayers, StagedLayers};

    impl RasterImage for u8 {
        fn check_pixels(&self) -> Result<(), JsValue> {
            Ok(())
        }
    }

    #[test]
    fn failed_publication_keeps_the_committed_grid() {
        let metrics = CanvasMetrics::new(CanvasSize { w: 8.0, h: 8.0 }, 1.0).unwrap();
        let mut layers = RetainedLayers::new(metrics);
        layers.grid = Some(1);
        let staged = StagedLayers {
            image: 3,
            grid: 2,
            metrics,
        };

        assert!(
            layers
                .commit::<()>(staged, |_, _| Err(JsValue::NULL))
                .is_err()
        );
        assert_eq!(layers.grid, Some(1));
    }
}
