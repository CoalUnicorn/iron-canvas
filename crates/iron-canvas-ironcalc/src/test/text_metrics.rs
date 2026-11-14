//! The fitted row and the emitted baselines use the same font extents.
use crate::SheetIndex;
use crate::autofit::fit_height;
use crate::test_utils::{
    FONT_METRICS, Metrics, area as area_of, prepare, viewport as aligned_viewport,
};
use iron_canvas_core::{
    CellCoord,
    painter::{TextBaseline, TextMetrics},
    scene::{Primitive, RenderBackend},
};
use ironcalc_base::{UserModel, expressions::types::Area};

fn metrics() -> Metrics {
    Metrics::with_font_metrics(10.0, FONT_METRICS)
}

fn model() -> UserModel<'static> {
    let mut model = UserModel::new_empty("text metrics", "en", "UTC", "en").unwrap();
    model.set_columns_width(0, 1, 1, 58.0).unwrap();
    model.set_rows_height(0, 1, 1, 80.0).unwrap();
    model.set_user_input(0, 1, 1, "abcdefghij").unwrap();
    model
        .update_range_style(&area(), "alignment.wrap_text", "true")
        .unwrap();
    model
}
fn area() -> Area {
    area_of(1, 1, 1, 1)
}

#[test]
fn autofit_and_compiler_share_measured_baselines_for_all_vertical_alignments() {
    let mut model = model();
    assert_eq!(
        fit_height(&model, &metrics(), SheetIndex::new(0), 1, 1, 1).unwrap(),
        Some(47.0)
    );
    // In an 80-pixel cell the 39-pixel text block has 41 pixels of free space.
    for (align, first_baseline) in [("top", 17.0), ("center", 33.5), ("bottom", 50.0)] {
        model
            .update_range_style(&area(), "alignment.vertical", align)
            .unwrap();
        let frame = prepare(&model, aligned_viewport(1, 1, 400, 300), &metrics());
        let top = f64::from(
            frame
                .data
                .cells()
                .find(|cell| cell.coordinate == CellCoord { row: 1, col: 1 })
                .unwrap()
                .bounds
                .top(),
        );
        let lines: Vec<_> = frame
            .scene
            .passes
            .iter()
            .flat_map(|pass| pass.iter())
            .filter_map(|op| match op {
                Primitive::Text {
                    text, y, baseline, ..
                } if text == "abcde" || text == "fghij" => {
                    Some((text.as_ref(), *y - top, *baseline))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            lines,
            [
                ("abcde", first_baseline, TextBaseline::Alphabetic),
                ("fghij", first_baseline + 21.0, TextBaseline::Alphabetic)
            ]
        );
    }
}

fn check_backend(metrics: &dyn TextMetrics) {
    let mut model = model();
    let text = "Ág AV office abcdefghijklmnopqrstuvwxyz";
    model.set_user_input(0, 1, 1, text).unwrap();
    for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
        model
            .update_range_style(&area(), "font.b", &bold.to_string())
            .unwrap();
        model
            .update_range_style(&area(), "font.i", &italic.to_string())
            .unwrap();
        let height = fit_height(&model, metrics, SheetIndex::new(0), 1, 1, 1)
            .unwrap()
            .unwrap();
        model.set_rows_height(0, 1, 1, height.ceil()).unwrap();
        let frame = prepare(&model, aligned_viewport(1, 1, 400, 300), metrics);
        let cell = frame
            .data
            .cells()
            .find(|cell| cell.coordinate == CellCoord { row: 1, col: 1 })
            .unwrap()
            .bounds;
        let mut collected = String::new();
        let mut baselines = Vec::new();
        for op in frame.scene.passes.iter().flat_map(|pass| pass.iter()) {
            if let Primitive::Text {
                text,
                y,
                font_css,
                baseline,
                ..
            } = op
                && *baseline == TextBaseline::Alphabetic
            {
                collected.push_str(text);
                let font = metrics.font_metrics(font_css).unwrap();
                assert!(font.is_valid());
                assert!(*y - font.ascent >= f64::from(cell.top()) + 4.0 - 1e-8);
                assert!(*y + font.descent <= f64::from(cell.bottom()) - 4.0 + 1e-8);
                assert!(metrics.measure_text_width(text, font_css) <= f64::from(cell.width) - 8.0);
                baselines.push(*y);
            }
        }
        assert_eq!(collected, text);
        assert!(baselines.len() > 1);
        assert!(baselines.windows(2).all(|ys| ys[1] > ys[0]));
    }
}

#[test]
fn svg_and_pdf_fitted_rows_contain_their_own_font_boxes() {
    let svg = iron_canvas_export::SvgSceneBackend::new();
    check_backend(svg.metrics());
    let pdf = iron_canvas_export::PdfSceneBackend::new();
    check_backend(pdf.metrics());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn pango_fitted_rows_contain_their_own_font_boxes() {
    let native = iron_canvas_native::NativeSceneBackend::new(1.25).unwrap();
    check_backend(native.metrics());
}

fn check_underline(metrics: &dyn TextMetrics) {
    let mut model = model();
    model.set_user_input(0, 1, 1, "Underline").unwrap();
    model.set_columns_width(0, 1, 1, 300.0).unwrap();
    model.update_range_style(&area(), "font.u", "true").unwrap();
    model
        .update_range_style(&area(), "font.size", "32")
        .unwrap();
    for (bold, italic) in [(false, false), (true, false), (false, true), (true, true)] {
        model
            .update_range_style(&area(), "font.b", &bold.to_string())
            .unwrap();
        model
            .update_range_style(&area(), "font.i", &italic.to_string())
            .unwrap();
        let frame = prepare(&model, aligned_viewport(1, 1, 400, 300), metrics);
        let mut baseline = None;
        let mut underline = None;
        for op in frame.scene.passes.iter().flat_map(|pass| pass.iter()) {
            match op {
                Primitive::Text {
                    text,
                    y,
                    baseline: TextBaseline::Alphabetic,
                    ..
                } if text == "Underline" => baseline = Some(*y),
                Primitive::TextLine { y, .. } => underline = Some(*y),
                _ => {}
            }
        }
        let baseline = baseline.unwrap();
        let underline = underline.unwrap();
        assert!(
            underline > baseline,
            "underline {underline} crosses baseline {baseline}; bold {bold}, italic {italic}"
        );
    }
}

#[test]
fn svg_and_pdf_underlines_stay_below_the_alphabetic_baseline() {
    let svg = iron_canvas_export::SvgSceneBackend::new();
    check_underline(svg.metrics());
    let pdf = iron_canvas_export::PdfSceneBackend::new();
    check_underline(pdf.metrics());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn pango_underlines_stay_below_the_alphabetic_baseline() {
    let native = iron_canvas_native::NativeSceneBackend::new(1.25).unwrap();
    check_underline(native.metrics());
}
