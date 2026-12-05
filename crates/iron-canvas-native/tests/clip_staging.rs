#![cfg(not(target_arch = "wasm32"))]

use iron_canvas_core::{
    PixelRect, Point,
    scene::{FrameChange, FrameScene, GridScene, RenderBackend, SceneBuilder},
};
use iron_canvas_native::NativeSceneBackend;

#[test]
fn staging_rejects_unclosed_clips_and_preserves_the_committed_grid() {
    let viewport = PixelRect {
        width: 1,
        height: 1,
        ..Default::default()
    };
    let mut fill = SceneBuilder::default();
    fill.rect_fill(viewport, "#ff0000");
    let grid = GridScene {
        clip: viewport,
        passes: vec![fill.finish()],
    };
    let mut backend = NativeSceneBackend::new(1.0).unwrap();
    let initial = backend.stage_frame(&grid).unwrap();
    backend.commit_frame(initial).unwrap();

    let mut pass = SceneBuilder::default();
    pass.push_clip(viewport);
    let mut unclosed = GridScene {
        clip: viewport,
        passes: vec![pass.finish()],
    };
    assert!(backend.stage_frame(&unclosed).is_err());
    for change in [FrameChange::Full, FrameChange::OverlayOnly] {
        assert!(
            backend
                .stage_layers(
                    &FrameScene {
                        grid: &grid,
                        overlay: &unclosed
                    },
                    change
                )
                .is_err()
        );
    }

    // A clip outside the viewport still needs a matching end command.
    unclosed.clip.top_left = Point { x: 2, y: 0 };
    assert!(
        backend
            .stage_layers(
                &FrameScene {
                    grid: &grid,
                    overlay: &unclosed
                },
                FrameChange::OverlayOnly
            )
            .is_err()
    );

    let check_red = |backend: &NativeSceneBackend| {
        backend
            .surface()
            .unwrap()
            .with_data(|data| assert_eq!(data, 0xffff0000_u32.to_ne_bytes()))
            .unwrap();
    };
    check_red(&backend);
    let empty = grid.empty_like();
    let next = backend
        .stage_layers(
            &FrameScene {
                grid: &grid,
                overlay: &empty,
            },
            FrameChange::OverlayOnly,
        )
        .unwrap();
    backend.commit_frame(next).unwrap();
    check_red(&backend);
}
