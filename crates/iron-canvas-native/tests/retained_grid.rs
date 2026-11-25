#![cfg(not(target_arch = "wasm32"))]

use iron_canvas_core::{
    PixelRect,
    scene::{FrameChange, FrameScene, GridScene, RenderBackend, SceneBuilder},
};
use iron_canvas_native::NativeSceneBackend;

#[test]
fn pending_overlay_commits_its_original_grid() {
    let viewport = PixelRect {
        width: 2,
        height: 1,
        ..Default::default()
    };
    let layer = |width, color| {
        let mut pass = SceneBuilder::default();
        pass.rect_fill(PixelRect { width, ..viewport }, color);
        GridScene {
            clip: viewport,
            passes: vec![pass.finish()],
        }
    };
    let grid_a = layer(2, "#ff0000");
    let grid_b = layer(2, "#0000ff");
    let overlay = layer(1, "#00ff00");
    let mut backend = NativeSceneBackend::new(1.0).unwrap();
    let check_pixels = |backend: &NativeSceneBackend, left: u32, right: u32| {
        let expected = [left.to_ne_bytes(), right.to_ne_bytes()].concat();
        backend
            .surface()
            .unwrap()
            .with_data(|data| assert_eq!(data, expected))
            .unwrap();
    };

    let a = backend.stage_frame(&grid_a).unwrap();
    backend.commit_frame(a).unwrap();
    let frame = FrameScene {
        grid: &grid_a,
        overlay: &overlay,
    };
    let pending = backend
        .stage_layers(&frame, FrameChange::OverlayOnly)
        .unwrap();
    let b = backend.stage_frame(&grid_b).unwrap();
    backend.commit_frame(b).unwrap();
    check_pixels(&backend, 0xff0000ff, 0xff0000ff);

    backend.commit_frame(pending).unwrap();
    check_pixels(&backend, 0xff00ff00, 0xffff0000);

    // Removing the overlay exposes both pixels of the grid from the pending frame.
    let empty = overlay.empty_like();
    let cleared = backend
        .stage_layers(
            &FrameScene {
                overlay: &empty,
                ..frame
            },
            FrameChange::OverlayOnly,
        )
        .unwrap();
    backend.commit_frame(cleared).unwrap();
    check_pixels(&backend, 0xffff0000, 0xffff0000);
}
