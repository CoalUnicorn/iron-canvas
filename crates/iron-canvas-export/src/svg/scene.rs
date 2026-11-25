//! Fresh SVG output from a resolved core scene.
use super::SvgPainter;
use iron_canvas_core::{
    painter::TextMetrics,
    scene::{FrameChange, FrameScene, GridScene, RenderBackend, SceneClipError},
};

pub struct SvgSceneBackend {
    metrics: SvgPainter,
    committed: Option<String>,
}
impl Default for SvgSceneBackend {
    fn default() -> Self {
        Self::new()
    }
}
impl SvgSceneBackend {
    pub fn new() -> Self {
        Self {
            metrics: SvgPainter::new(0, 0),
            committed: None,
        }
    }
    fn render_document(scene: &GridScene) -> String {
        let painter = SvgPainter::new(scene.clip.width as u32, scene.clip.height as u32);
        scene.paint(&painter);
        painter.finish_at(scene.clip.top_left)
    }

    pub fn document(&self) -> Option<&str> {
        self.committed.as_deref()
    }
}
impl RenderBackend for SvgSceneBackend {
    type StagedFrame = String;
    type Error = SceneClipError;
    fn metrics(&self) -> &dyn TextMetrics {
        &self.metrics
    }
    fn stage_frame(&mut self, scene: &GridScene) -> Result<String, Self::Error> {
        scene.validate_clips()?;
        Ok(Self::render_document(scene))
    }
    fn stage_layers(
        &mut self,
        frame: &FrameScene<'_>,
        _: FrameChange,
    ) -> Result<String, Self::Error> {
        let scene = crate::checked_combined_scene(frame)?;
        Ok(Self::render_document(&scene))
    }
    fn commit_frame(&mut self, staged: String) -> Result<(), Self::Error> {
        self.committed = Some(staged);
        Ok(())
    }
}
