//! Check complete output for the former block-read fixture cases.
//! compiler.rs registers this test module.
use super::*;
use iron_canvas_core::painter::TextMetrics;
#[cfg(not(target_arch = "wasm32"))]
use iron_canvas_core::scene::RenderBackend;

fn fixture(case: &str) -> (UserModel<'static>, WorksheetViewport) {
    let mut model = if case == "cf" {
        UserModel::from_model(
            ironcalc::import::load_from_xlsx(
                concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/cf_tests.xlsx"),
                "en",
                "UTC",
                "en",
            )
            .unwrap(),
        )
    } else {
        UserModel::new_empty("measurement", "en", "UTC", "en").unwrap()
    };
    if case == "dense" || case == "borders" || case == "all_cf" {
        for row in 1..=60 {
            for col in 1..=24 {
                model
                    .set_user_input(
                        0,
                        row,
                        col,
                        &if case == "all_cf" {
                            (row * col).to_string()
                        } else {
                            format!("{row}:{col}")
                        },
                    )
                    .unwrap();
            }
        }
    }
    if case == "all_cf" {
        use ironcalc_base::{
            cf_types::{CfRuleInput, Cfvo},
            types::Color,
        };
        model
            .add_conditional_formatting(
                0,
                "A1:X60",
                CfRuleInput::DataBar {
                    min: Some(Cfvo::Number(0.0)),
                    max: Some(Cfvo::Number(1440.0)),
                    positive_color: Color::Rgb("#00aaff".into()),
                    negative_color: Color::Rgb("#ff0000".into()),
                    is_gradient: true,
                    show_value: true,
                },
            )
            .unwrap();
        model.evaluate();
    }
    if case == "fills" {
        model
            .update_range_style(
                &ironcalc_base::expressions::types::Area {
                    sheet: 0,
                    row: 1,
                    column: 1,
                    width: 24,
                    height: 60,
                },
                "fill.color",
                "#00bfff",
            )
            .unwrap();
    }
    if case == "borders" {
        use ironcalc_base::types::{BorderItem, BorderStyle, Color};
        let mut style = model.get_cell_style(0, 1, 1).unwrap();
        let edge = Some(BorderItem {
            style: BorderStyle::Thin,
            color: Color::Rgb("#123456".into()),
        });
        style.border.top = edge.clone();
        style.border.bottom = edge.clone();
        style.border.left = edge.clone();
        style.border.right = edge;
        model.on_paste_styles(&vec![vec![style; 24]; 60]).unwrap();
    }
    if case == "hidden" {
        model.set_rows_hidden(0, 3, 1002, true).unwrap();
        model.set_columns_hidden(0, 3, 1002, true).unwrap();
    }
    let mut viewport = WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 1280, 800);
    if case == "frozen" {
        model.set_frozen_rows_count(0, 2).unwrap();
        model.set_frozen_columns_count(0, 2).unwrap();
        viewport.scroll.first_cell = CellCoord {
            row: 10_000,
            col: 1000,
        };
    }
    (model, viewport)
}

#[cfg(not(target_arch = "wasm32"))]
fn prepare(
    model: &UserModel<'_>,
    viewport: WorksheetViewport,
    metrics: &dyn TextMetrics,
) -> PreparedWorksheet {
    WorksheetCompiler::new()
        .prepare(
            WorksheetContext {
                workbook: model,
                sheet: 0,
                theme: &CanvasTheme::light(),
            },
            viewport,
            metrics,
        )
        .unwrap()
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn complete_scenes_reach_native_svg_and_pdf_output() {
    use iron_canvas_export::{PdfSceneBackend, SvgSceneBackend};
    use iron_canvas_native::NativeSceneBackend;
    for case in [
        "plain", "dense", "cf", "all_cf", "borders", "hidden", "frozen", "fills",
    ] {
        let (model, viewport) = fixture(case);
        for scale in [1.0, 1.25, 2.0] {
            let mut backend = NativeSceneBackend::new(scale).unwrap();
            let frame = prepare(&model, viewport, backend.metrics());
            assert!(frame.data.cell_count() > 0, "{case}");
            let staged = backend.stage_frame(&frame.scene).unwrap();
            assert_eq!(
                staged.width(),
                (f64::from(viewport.width) * scale).ceil() as i32
            );
            assert_eq!(
                staged.height(),
                (f64::from(viewport.height) * scale).ceil() as i32
            );
            staged
                .with_data(|bytes| assert!(bytes.iter().any(|byte| *byte != 0), "{case}, {scale}"))
                .unwrap();
        }
        let mut svg = SvgSceneBackend::new();
        let frame = prepare(&model, viewport, svg.metrics());
        let document = svg.stage_frame(&frame.scene).unwrap();
        assert!(document.contains("<svg"), "{case}");
        assert!(document.contains("</svg>"), "{case}");
        let mut pdf = PdfSceneBackend::new();
        let frame = prepare(&model, viewport, pdf.metrics());
        let document = pdf.stage_frame(&frame.scene).unwrap();
        assert!(document.starts_with(b"%PDF-"), "{case}");
        assert!(document.ends_with(b"%%EOF"), "{case}");
    }
}
