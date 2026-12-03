//! Cairo/Pango rendering of resolved grid scenes. The host owns presentation.
#![cfg(not(target_arch = "wasm32"))]
mod painter;
use cairo::{Context, Format, ImageSurface, Operator};
use iron_canvas_core::{
    painter::TextMetrics,
    scene::{FrameChange, FrameScene, GridScene, RenderBackend, SceneClipError},
};
pub use painter::NativePainter;

pub struct NativeSceneBackend {
    metrics: NativePainter,
    scale: f64,
    committed: Option<NativeStagedFrame>,
}

/// The composite image and the grid surface used to draw it.
pub struct NativeStagedFrame {
    composite: ImageSurface,
    grid: ImageSurface,
}

impl NativeSceneBackend {
    pub fn new(scale: f64) -> Result<Self, cairo::Error> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(cairo::Error::InvalidMatrix);
        }
        Ok(Self {
            metrics: NativePainter::new_scaled(
                &ImageSurface::create(Format::ARgb32, 1, 1)?,
                scale,
            )?,
            scale,
            committed: None,
        })
    }
    /// The surface is read only to consumers by convention. A host can paint
    /// it into its window or encode it with `write_to_png`.
    pub fn surface(&self) -> Option<&ImageSurface> {
        self.committed.as_ref().map(|frame| &frame.composite)
    }

    /// Rasterize one scene into a new surface at the device scale.
    fn rasterize(&self, scene: &GridScene) -> Result<ImageSurface, cairo::Error> {
        if scene.clip.left() != 0
            || scene.clip.top() != 0
            || scene.clip.width < 0
            || scene.clip.height < 0
        {
            return Err(cairo::Error::InvalidSize);
        }
        let dimension = |size: i32| {
            let scaled = (f64::from(size) * self.scale).ceil();
            if scaled > f64::from(i32::MAX) {
                Err(cairo::Error::InvalidSize)
            } else {
                Ok(scaled as i32)
            }
        };
        let surface = ImageSurface::create(
            Format::ARgb32,
            dimension(scene.clip.width)?,
            dimension(scene.clip.height)?,
        )?;
        let painter = NativePainter::new_scaled(&surface, self.scale)?;
        scene.paint(&painter);
        painter.status()?;
        surface.flush();
        surface.status()?;
        Ok(surface)
    }
}

impl RenderBackend for NativeSceneBackend {
    type StagedFrame = NativeStagedFrame;
    type Error = cairo::Error;

    fn metrics(&self) -> &dyn TextMetrics {
        &self.metrics
    }

    /// Treat a complete scene as a new grid layer with no overlay paint.
    fn stage_frame(&mut self, scene: &GridScene) -> Result<NativeStagedFrame, cairo::Error> {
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
    ) -> Result<NativeStagedFrame, cairo::Error> {
        // Viewport clipping can discard an offscreen overlay and its commands.
        frame.overlay.validate_clips().map_err(clip_error)?;
        // Keep a surface reference so a later commit can restore this grid
        // even if another frame becomes visible first.
        let grid = match (change, &self.committed) {
            (FrameChange::OverlayOnly, Some(committed)) => committed.grid.clone(),
            _ => {
                frame.grid.validate_clips().map_err(clip_error)?;
                self.rasterize(frame.grid)?
            }
        };
        let overlay = frame.overlay.with_viewport(frame.grid.clip);
        let overlay = if overlay.passes.is_empty() {
            None
        } else {
            let overlay = self.rasterize(&overlay)?;
            if overlay.width() != grid.width() || overlay.height() != grid.height() {
                return Err(cairo::Error::InvalidSize);
            }
            Some(overlay)
        };
        let composite = composite(&grid, overlay.as_ref())?;
        Ok(NativeStagedFrame { composite, grid })
    }

    fn commit_frame(&mut self, staged: NativeStagedFrame) -> Result<(), cairo::Error> {
        staged.composite.status()?;
        self.committed = Some(staged);
        Ok(())
    }
}

fn clip_error(error: SceneClipError) -> cairo::Error {
    match error {
        SceneClipError::InvalidRectangle => cairo::Error::InvalidSize,
        SceneClipError::UnmatchedEnd | SceneClipError::UnclosedClip => cairo::Error::InvalidRestore,
    }
}

/// Draw the overlay layer over the grid layer into one device-pixel surface.
fn composite(
    grid: &ImageSurface,
    overlay: Option<&ImageSurface>,
) -> Result<ImageSurface, cairo::Error> {
    let surface = ImageSurface::create(Format::ARgb32, grid.width(), grid.height())?;
    let context = Context::new(&surface)?;
    // `Source` replaces every pixel so no stale pixels remain under the frame.
    context.set_operator(Operator::Source);
    context.set_source_surface(grid, 0.0, 0.0)?;
    context.paint()?;
    if let Some(overlay) = overlay {
        context.set_operator(Operator::Over);
        context.set_source_surface(overlay, 0.0, 0.0)?;
        context.paint()?;
    }
    context.status()?;
    surface.flush();
    surface.status()?;
    Ok(surface)
}
