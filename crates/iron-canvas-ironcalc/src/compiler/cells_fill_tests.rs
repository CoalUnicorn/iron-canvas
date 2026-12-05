//! Check individual fill boundaries against explicit rectangles.
//! compiler.rs registers this test module for native output checks.
use super::*;
use crate::test_utils::{Metrics, prepare, viewport};
use iron_canvas_core::Point;
use iron_canvas_core::scene::{Primitive, RenderBackend};
use iron_canvas_native::NativeSceneBackend;
use ironcalc_base::expressions::types::Area;

fn scenes() -> (GridScene, GridScene) {
    let mut model = UserModel::new_empty("fills", "en", "UTC", "en").unwrap();
    for (col, width) in [(1, 20.0), (2, 35.0), (3, 12.0)] {
        model.set_columns_width(0, col, col, width).unwrap();
    }
    model.set_rows_height(0, 1, 2, 24.0).unwrap();
    model
        .update_range_style(
            &Area {
                sheet: 0,
                row: 1,
                column: 1,
                width: 3,
                height: 2,
            },
            "fill.color",
            "#00bfff",
        )
        .unwrap();
    let frame = prepare(&model, viewport(1, 1, 139, 72), &Metrics::new(8.0));
    let mut actual = SceneBuilder::default();
    for command in frame.scene.passes[0].iter() {
        if let Primitive::RectFill { rect, color } = command
            && color.as_ref() == "#00bfff"
        {
            actual.rect_fill(*rect, color);
        }
    }
    let mut expected = SceneBuilder::default();
    // Seven header digits measure 56 pixels. Header padding adds 16 pixels.
    // Each cell keeps its own edge at fractional device scales.
    for top in [24, 48] {
        for (left, width) in [(72, 20), (92, 35), (127, 12)] {
            expected.rect_fill(
                PixelRect {
                    top_left: Point { x: left, y: top },
                    width,
                    height: 24,
                },
                "#00bfff",
            );
        }
    }
    (
        GridScene {
            clip: frame.scene.clip,
            passes: vec![actual.finish()],
        },
        GridScene {
            clip: frame.scene.clip,
            passes: vec![expected.finish()],
        },
    )
}

#[test]
fn cell_fills_keep_explicit_boundaries_at_fractional_scales() {
    let (actual, expected) = scenes();
    assert_eq!(actual, expected);
    for scale in [1.0, 1.25, 2.0] {
        let mut backend = NativeSceneBackend::new(scale).unwrap();
        let staged = backend.stage_frame(&expected).unwrap();
        backend.commit_frame(staged).unwrap();
        let mut pixels = Vec::new();
        backend
            .surface()
            .unwrap()
            .with_data(|data| pixels.extend_from_slice(data))
            .unwrap();
        let staged = backend.stage_frame(&actual).unwrap();
        backend.commit_frame(staged).unwrap();
        backend
            .surface()
            .unwrap()
            .with_data(|data| assert_eq!(data, pixels, "scale {scale}"))
            .unwrap();
    }
}

#[test]
fn cell_fills_keep_explicit_boundaries_in_exports() {
    use iron_canvas_export::{PdfSceneBackend, SvgSceneBackend};
    let (actual, expected) = scenes();
    let mut svg = SvgSceneBackend::new();
    assert_eq!(
        svg.stage_frame(&actual).unwrap(),
        svg.stage_frame(&expected).unwrap()
    );
    let mut pdf = PdfSceneBackend::new();
    assert_eq!(
        pdf.stage_frame(&actual).unwrap(),
        pdf.stage_frame(&expected).unwrap()
    );
}
