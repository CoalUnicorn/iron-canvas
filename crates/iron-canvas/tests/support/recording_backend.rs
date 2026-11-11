//! Record backend input for tests of composed drawing commands.

use iron_canvas_core::{
    painter::TextMetrics,
    scene::{GridScene, RenderBackend},
};

pub struct RecordingBackend<B> {
    inner: B,
    scene: Option<GridScene>,
}

impl<B> RecordingBackend<B> {
    pub fn new(inner: B) -> Self {
        Self { inner, scene: None }
    }
    pub fn inner(&self) -> &B {
        &self.inner
    }
    pub fn scene(&self) -> &GridScene {
        self.scene
            .as_ref()
            .expect("a successful commit records its scene")
    }
}

impl<B: RenderBackend> RenderBackend for RecordingBackend<B> {
    type StagedFrame = (B::StagedFrame, GridScene);
    type Error = B::Error;

    fn metrics(&self) -> &dyn TextMetrics {
        self.inner.metrics()
    }

    fn stage_frame(&mut self, scene: &GridScene) -> Result<Self::StagedFrame, Self::Error> {
        Ok((self.inner.stage_frame(scene)?, scene.clone()))
    }

    fn commit_frame(&mut self, staged: Self::StagedFrame) -> Result<(), Self::Error> {
        self.inner.commit_frame(staged.0)?;
        self.scene = Some(staged.1);
        Ok(())
    }
}
