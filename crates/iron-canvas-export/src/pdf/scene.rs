//! PDF finalization from the same resolved scene used by interactive backends.
use super::PdfPainter;
use iron_canvas_core::{
    painter::TextMetrics,
    scene::{FrameChange, FrameScene, GridScene, RenderBackend, SceneClipError},
};

pub struct PdfSceneBackend {
    metrics: PdfPainter,
    committed: Option<Vec<u8>>,
}
impl Default for PdfSceneBackend {
    fn default() -> Self {
        Self::new()
    }
}
impl PdfSceneBackend {
    pub fn new() -> Self {
        Self {
            metrics: PdfPainter::new(0, 0),
            committed: None,
        }
    }
    fn render_document(scene: &GridScene) -> Vec<u8> {
        let width = scene.clip.width as u32;
        let height = scene.clip.height as u32;
        let painter = PdfPainter::new(width, height);
        scene.paint(&painter);
        painter.finish_at(scene.clip.top_left)
    }

    pub fn document(&self) -> Option<&[u8]> {
        self.committed.as_deref()
    }
}
impl RenderBackend for PdfSceneBackend {
    type StagedFrame = Vec<u8>;
    type Error = SceneClipError;
    fn metrics(&self) -> &dyn TextMetrics {
        &self.metrics
    }
    fn stage_frame(&mut self, scene: &GridScene) -> Result<Vec<u8>, Self::Error> {
        scene.validate_clips()?;
        Ok(Self::render_document(scene))
    }
    fn stage_layers(
        &mut self,
        frame: &FrameScene<'_>,
        _: FrameChange,
    ) -> Result<Vec<u8>, Self::Error> {
        let scene = crate::checked_combined_scene(frame)?;
        Ok(Self::render_document(&scene))
    }
    fn commit_frame(&mut self, staged: Vec<u8>) -> Result<(), Self::Error> {
        self.committed = Some(staged);
        Ok(())
    }
}
