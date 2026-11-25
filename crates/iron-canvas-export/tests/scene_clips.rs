#![cfg(any(feature = "svg", feature = "pdf"))]

use iron_canvas_core::{
    PixelRect, Point,
    scene::{FrameChange, FrameScene, GridScene, Primitive, RenderBackend, SceneClipError},
};
use std::rc::Rc;

fn check_clips<B: RenderBackend<Error = SceneClipError>>(
    mut backend: B,
    document: impl Fn(&B) -> Option<&[u8]>,
) {
    let clip = PixelRect {
        width: 20,
        height: 20,
        ..Default::default()
    };
    let open = Rc::from([Primitive::Clip { rect: clip }]);
    let close = Rc::from([Primitive::EndClip]);
    // A clip can span passes within one layer.
    let valid = GridScene {
        clip,
        passes: vec![Rc::clone(&open), Rc::clone(&close)],
    };
    let initial = backend.stage_frame(&valid).unwrap();
    backend.commit_frame(initial).unwrap();
    let saved = document(&backend).unwrap().to_vec();

    let unclosed = GridScene {
        clip,
        passes: vec![open],
    };
    let unmatched = GridScene {
        clip,
        passes: vec![close],
    };
    assert_eq!(
        backend.stage_frame(&unclosed).err(),
        Some(SceneClipError::UnclosedClip)
    );
    assert_eq!(
        backend.stage_frame(&unmatched).err(),
        Some(SceneClipError::UnmatchedEnd)
    );

    // Combining these layers would hide both errors.
    let crossed = FrameScene {
        grid: &unclosed,
        overlay: &unmatched,
    };
    // Cropping this overlay to the grid would discard the unclosed clip.
    let mut outside = unclosed.clone();
    outside.clip.top_left = Point { x: 40, y: 0 };
    let disjoint = FrameScene {
        grid: &valid,
        overlay: &outside,
    };
    for change in [FrameChange::Full, FrameChange::OverlayOnly] {
        assert_eq!(
            backend.stage_layers(&crossed, change).err(),
            Some(SceneClipError::UnclosedClip)
        );
        assert_eq!(
            backend.stage_layers(&disjoint, change).err(),
            Some(SceneClipError::UnclosedClip)
        );
    }
    assert_eq!(document(&backend), Some(saved.as_slice()));
    let empty = valid.empty_like();
    let next = backend
        .stage_layers(
            &FrameScene {
                grid: &empty,
                overlay: &empty,
            },
            FrameChange::Full,
        )
        .unwrap();
    backend.commit_frame(next).unwrap();
    assert_ne!(document(&backend).unwrap(), saved.as_slice());
}

#[cfg(feature = "svg")]
#[test]
fn svg_rejects_invalid_clips_before_publishing() {
    check_clips(iron_canvas_export::SvgSceneBackend::new(), |backend| {
        backend.document().map(str::as_bytes)
    });
}

#[cfg(feature = "pdf")]
#[test]
fn pdf_rejects_invalid_clips_before_publishing() {
    check_clips(iron_canvas_export::PdfSceneBackend::new(), |backend| {
        backend.document()
    });
}
