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

fn filled_scene_at(x: i32, y: i32) -> GridScene {
    let clip = PixelRect {
        top_left: Point { x, y },
        width: 20,
        height: 12,
    };
    GridScene {
        clip,
        passes: vec![Rc::from([Primitive::RectFill {
            rect: clip,
            color: "#ff0000".into(),
        }])],
    }
}

#[cfg(feature = "svg")]
#[test]
fn svg_view_box_covers_the_scene_clip() {
    let mut backend = iron_canvas_export::SvgSceneBackend::new();
    for (x, y) in [(100, 80), (-30, -40)] {
        let svg = backend.stage_frame(&filled_scene_at(x, y)).unwrap();
        let doc = roxmltree::Document::parse(&svg).unwrap();
        let page = doc.root_element();
        assert_eq!(page.attribute("width"), Some("20"));
        assert_eq!(page.attribute("height"), Some("12"));
        assert_eq!(page.attribute("viewBox").unwrap(), format!("{x} {y} 20 12"));
    }
}

#[cfg(feature = "pdf")]
#[test]
fn pdf_page_transform_places_the_scene_clip_on_the_page() {
    let mut backend = iron_canvas_export::PdfSceneBackend::new();
    for (x, y, page_transform) in [
        (100, 80, "1 0 0 -1 -100 92 cm"),
        (-30, -40, "1 0 0 -1 30 -28 cm"),
        (i32::MIN, 0, "1 0 0 -1 2147483648 12 cm"),
    ] {
        let pdf = backend.stage_frame(&filled_scene_at(x, y)).unwrap();
        let doc = String::from_utf8_lossy(&pdf);
        assert!(doc.contains("/MediaBox [0 0 20 12]"));
        assert!(
            doc.contains(&format!("stream\n{page_transform}\n")),
            "{page_transform}"
        );
    }
}
