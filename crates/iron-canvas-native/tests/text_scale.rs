#![cfg(not(target_arch = "wasm32"))]

use iron_canvas_core::{
    PixelRect,
    geometry::path::PointF,
    painter::{TextAlign, TextBaseline},
    scene::{GridScene, RenderBackend, SceneBuilder},
};
use iron_canvas_native::NativeSceneBackend;

#[test]
fn measured_width_matches_the_drawn_advance_at_fractional_scale() {
    let mut backend = NativeSceneBackend::new(1.25).unwrap();
    let text = "iiiiiiiiii";
    let font = "14px monospace";
    let width = backend.metrics().measure_text_width(text, font);
    let mut draw = |x, align| {
        let mut pass = SceneBuilder::default();
        pass.fill_text(
            text,
            PointF::new(x, 20.0),
            font,
            "#000",
            align,
            TextBaseline::Alphabetic,
        );
        let scene = GridScene {
            clip: PixelRect {
                width: 160,
                height: 40,
                ..Default::default()
            },
            passes: vec![pass.finish()],
        };
        let staged = backend.stage_frame(&scene).unwrap();
        backend.commit_frame(staged).unwrap();
        let mut pixels = Vec::new();
        backend
            .surface()
            .unwrap()
            .with_data(|data| pixels.extend_from_slice(data))
            .unwrap();
        pixels
    };

    // End alignment subtracts the advance from the drawing context.
    // Both runs start at the same pixel when that advance matches the measured width.
    let start = draw(16.0, TextAlign::Start);
    let end = draw(16.0 + width, TextAlign::End);
    assert!(start.iter().any(|&byte| byte != 0));
    assert!(
        start == end,
        "Measured width differs from the drawn advance"
    );
}
