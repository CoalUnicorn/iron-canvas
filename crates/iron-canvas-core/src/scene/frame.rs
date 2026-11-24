//! Stage and publish resolved frame layers.

use crate::painter::TextMetrics;

use super::GridScene;

/// The two resolved layers of one frame.
///
/// The grid layer holds persistent worksheet content. The overlay layer holds
/// transient interaction paint above it. The overlay layer is empty when the
/// request has no overlay input.
#[derive(Debug, Clone, Copy)]
pub struct FrameScene<'a> {
    pub grid: &'a GridScene,
    pub overlay: &'a GridScene,
}
impl FrameScene<'_> {
    /// One scene with the overlay passes after the grid passes.
    /// The grid clip sets the viewport. Each layer keeps its own clip.
    pub fn combined(&self) -> GridScene {
        self.grid.stack(self.overlay)
    }
}

/// Which layers a staged frame replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameChange {
    /// The grid and overlay layers were both resolved again.
    Full,
    /// Only overlay paint changed. A backend that keeps grid pixels keeps
    /// them and redraws only the overlay layer.
    OverlayOnly,
}

/// A backend stages drawing output without changing visible output.
/// A failed stage or commit preserves the previous frame while the target has pixels.
/// A successful commit publishes the staged output in one operation.
pub trait RenderBackend {
    type StagedFrame;
    type Error;
    fn metrics(&self) -> &dyn TextMetrics;

    /// Return true when the target lost its displayed pixels.
    /// A session then redraws the next request even if the inputs match.
    fn needs_repaint(&self) -> bool {
        false
    }

    /// Draw a complete scene into staged output. Exports use this path.
    fn stage_frame(&mut self, scene: &GridScene) -> Result<Self::StagedFrame, Self::Error>;

    /// Stage one frame as a grid layer plus an overlay layer.
    ///
    /// A backend that keeps the grid pixels of the previous frame draws only
    /// the overlay layer when `change` is [`FrameChange::OverlayOnly`]. The
    /// default draws the combined scene again.
    fn stage_layers(
        &mut self,
        frame: &FrameScene<'_>,
        change: FrameChange,
    ) -> Result<Self::StagedFrame, Self::Error> {
        let _ = change;
        self.stage_frame(&frame.combined())
    }

    fn commit_frame(&mut self, staged: Self::StagedFrame) -> Result<(), Self::Error>;
}
