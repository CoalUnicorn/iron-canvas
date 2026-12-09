use iron_canvas::RevisionToken;
use iron_canvas_core::{CanvasMetrics, CanvasSize, CellCoord};
use js_sys::{Array, Object, Reflect};

use crate::{Model, WorksheetRenderer};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::{JsValue, wasm_bindgen};
use wasm_bindgen_test::*;
use web_sys::HtmlCanvasElement;

wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen(inline_js = "
export function rejectCanvasDraw(canvas) {
    const error = new Error('Test rejected canvas draw.');
    canvas.getContext('2d').drawImage = () => { throw error; };
    return error;
}
export function restoreCanvasDraw(canvas) {
    delete canvas.getContext('2d').drawImage;
}
")]
extern "C" {
    #[wasm_bindgen(js_name = rejectCanvasDraw)]
    fn reject_canvas_draw(canvas: &HtmlCanvasElement) -> JsValue;
    #[wasm_bindgen(js_name = restoreCanvasDraw)]
    fn restore_canvas_draw(canvas: &HtmlCanvasElement);
}

const INITIAL: RevisionToken = RevisionToken {
    workbook_id: 1,
    revision: 0,
};

fn renderer() -> WorksheetRenderer {
    let canvas = web_sys::window()
        .unwrap()
        .document()
        .unwrap()
        .create_element("canvas")
        .unwrap()
        .dyn_into()
        .unwrap();
    let mut renderer = WorksheetRenderer::new(canvas).unwrap();
    renderer.resize(640.0, 400.0, 1.0).unwrap();
    renderer
}

#[wasm_bindgen_test]
fn sheet_properties_keep_workbook_indices_and_visibility() {
    let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
    model.new_sheet().unwrap();
    model.new_sheet().unwrap();
    model.user_model_mut().rename_sheet(1, "Hidden").unwrap();
    model.user_model_mut().rename_sheet(2, "Visible").unwrap();
    model.user_model_mut().hide_sheet(1).unwrap();

    assert_eq!(model.sheet_count(), 3);
    assert_eq!(model.sheet_name(1).unwrap(), "Hidden");
    assert!(!model.sheet_is_visible(1).unwrap());
    assert_eq!(model.sheet_name(2).unwrap(), "Visible");
    assert!(model.sheet_is_visible(2).unwrap());

    let expected = Some("Invalid sheet index: 3".to_owned());
    assert_eq!(model.sheet_name(3).unwrap_err().as_string(), expected);
    assert_eq!(model.sheet_is_visible(3).unwrap_err().as_string(), expected);
}

#[wasm_bindgen_test]
fn draws_the_same_model_that_ironcalc_edits() {
    let mut renderer = renderer();
    let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
    renderer.render(&model, 1, 0).unwrap();
    let canvas = renderer.session.backend().canvas().clone();
    let original = canvas.to_data_url().unwrap();
    assert!(
        renderer
            .draw_model_view(&model, INITIAL)
            .unwrap()
            .unwrap()
            .grid_reused
    );

    model.set_user_input(0, 1, 1, "Edited").unwrap();
    renderer.render(&model, 1, 1).unwrap();
    assert_ne!(canvas.to_data_url().unwrap(), original);

    model.new_sheet().unwrap();
    renderer.render(&model, 1, 2).unwrap();
    assert_eq!(renderer.session.committed_frame().unwrap().sheet.get(), 1);
    model.set_top_left_visible_cell(3, 2).unwrap();
    assert!(
        !renderer
            .draw_model_view(
                &model,
                RevisionToken {
                    workbook_id: 1,
                    revision: 2,
                }
            )
            .unwrap()
            .unwrap()
            .grid_reused
    );
}

#[wasm_bindgen_test]
fn header_setting_applies_to_both_draw_methods_and_survives_resize() {
    let mut renderer = renderer();
    let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
    renderer.render(&model, 1, 0).unwrap();
    let visible = renderer.cell_rect(1, 1).unwrap();
    assert!(visible[0] > 0 && visible[1] > 0);

    renderer.set_show_headers(false);
    assert_eq!(renderer.cell_rect(1, 1).unwrap(), visible);
    renderer.render_view(&mut model, 1, 0).unwrap();
    assert_eq!(&renderer.cell_rect(1, 1).unwrap()[..2], &[0, 0]);
    let (_, pane) = renderer.active_view.unwrap();
    assert_eq!((pane.width, pane.height), (640, 400));

    renderer.resize(500.0, 300.0, 1.0).unwrap();
    renderer.render(&model, 1, 0).unwrap();
    assert_eq!(&renderer.cell_rect(1, 1).unwrap()[..2], &[0, 0]);

    renderer.set_show_headers(true);
    renderer.render_view(&mut model, 1, 0).unwrap();
    assert_eq!(renderer.cell_rect(1, 1).unwrap(), visible);
}

#[wasm_bindgen_test]
fn renders_an_imported_model_with_a_new_identity() {
    const XLSX: &[u8] =
        include_bytes!("../../../../crates/iron-canvas-ironcalc/tests/fixtures/cf_tests.xlsx");
    let mut renderer = renderer();
    let initial = Model::new("Workbook", "en", "UTC", "en").unwrap();
    renderer.render(&initial, 1, 0).unwrap();
    let canvas = renderer.session.backend().canvas().clone();
    let original = canvas.to_data_url().unwrap();

    let imported = Model::from_xlsx(XLSX, "Imported", "en", "UTC", "en").unwrap();
    renderer.render(&imported, 2, 0).unwrap();
    assert_ne!(canvas.to_data_url().unwrap(), original);
}

#[wasm_bindgen_test]
fn font_invalidation_and_failed_draw_preserve_the_committed_frame() {
    let mut renderer = renderer();
    let model = Model::new("Workbook", "en", "UTC", "en").unwrap();
    renderer.render(&model, 1, 0).unwrap();
    let canvas = renderer.session.backend().canvas().clone();
    let pixels = canvas.to_data_url().unwrap();
    let frame = renderer.session.committed_frame().cloned();
    let metrics = renderer.metrics;

    renderer.fonts_changed();
    renderer.metrics = CanvasMetrics::new(CanvasSize { w: 320.0, h: 200.0 }, 1.0).unwrap();
    assert!(renderer.render(&model, 1, 0).is_err());
    assert_eq!(renderer.session.committed_frame(), frame.as_ref());
    assert_eq!(canvas.to_data_url().unwrap(), pixels);

    renderer.metrics = metrics;
    assert!(
        !renderer
            .draw_model_view(&model, INITIAL)
            .unwrap()
            .unwrap()
            .grid_reused
    );
    assert!(
        renderer
            .draw_model_view(&model, INITIAL)
            .unwrap()
            .unwrap()
            .grid_reused
    );
}

#[wasm_bindgen_test]
fn render_returns_the_original_javascript_backend_error() {
    let mut renderer = renderer();
    let model = Model::new("Workbook", "en", "UTC", "en").unwrap();
    renderer.render(&model, 1, 0).unwrap();
    let canvas = renderer.session.backend().canvas().clone();
    let committed = renderer.session.committed_frame().cloned();

    let expected = reject_canvas_draw(&canvas);
    let result = renderer.render(&model, 1, 1);
    restore_canvas_draw(&canvas);

    assert_eq!(result.unwrap_err(), expected);
    assert_eq!(renderer.session.committed_frame(), committed.as_ref());
    renderer.render(&model, 1, 1).unwrap();
}

#[wasm_bindgen_test]
fn fractional_resize_waits_for_drawable_pixels() {
    let mut renderer = renderer();
    let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
    for (width, height) in [(0.5, 80.0), (200.0, 0.5)] {
        renderer.resize(width, height, 1.0).unwrap();
        renderer.render(&model, 1, 0).unwrap();
        renderer.render_view(&mut model, 1, 0).unwrap();
        assert!(renderer.active_view.is_none());
        assert!(renderer.session.committed_frame().is_none());
    }
    renderer.resize(200.0, 80.0, 1.0).unwrap();
    renderer.render_view(&mut model, 1, 0).unwrap();
    assert!(renderer.active_view.is_some());
    assert!(renderer.session.committed_frame().is_some());
}

fn range_mark(
    sheet: u32,
    first_row: i32,
    first_col: i32,
    last_row: i32,
    last_col: i32,
    style: &str,
) -> Object {
    let object = Object::new();
    for (name, value) in [
        ("sheet", JsValue::from_f64(f64::from(sheet))),
        ("firstRow", JsValue::from_f64(f64::from(first_row))),
        ("firstCol", JsValue::from_f64(f64::from(first_col))),
        ("lastRow", JsValue::from_f64(f64::from(last_row))),
        ("lastCol", JsValue::from_f64(f64::from(last_col))),
        ("style", JsValue::from_str(style)),
        ("colorIndex", JsValue::from_f64(0.0)),
    ] {
        Reflect::set(&object, &JsValue::from_str(name), &value).unwrap();
    }
    object
}

#[wasm_bindgen_test]
fn range_marks_reach_both_draw_paths_and_clear_without_new_grid_content() {
    let mut renderer = renderer();
    let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
    renderer.render(&model, 1, 0).unwrap();
    let canvas = renderer.session.backend().canvas().clone();
    let plain = canvas.to_data_url().unwrap();

    let marks = Array::new();
    marks.push(&range_mark(0, 1, 1, 4, 4, "tint").into());
    renderer.set_range_marks(marks).unwrap();
    // The same revision reuses the grid layer, so only the overlay changes.
    renderer.render(&model, 1, 0).unwrap();
    let marked = canvas.to_data_url().unwrap();
    assert_ne!(marked, plain);

    renderer.render_view(&mut model, 1, 0).unwrap();
    assert_ne!(canvas.to_data_url().unwrap(), plain);

    renderer.set_range_marks(Array::new()).unwrap();
    renderer.render(&model, 1, 0).unwrap();
    assert_eq!(canvas.to_data_url().unwrap(), plain);
}

#[wasm_bindgen_test]
fn invalid_range_marks_fail_the_draw_and_keep_the_previous_frame() {
    let mut renderer = renderer();
    let model = Model::new("Workbook", "en", "UTC", "en").unwrap();
    renderer.render(&model, 1, 0).unwrap();
    let canvas = renderer.session.backend().canvas().clone();
    let pixels = canvas.to_data_url().unwrap();
    let frame = renderer.session.committed_frame().cloned();

    let marks = Array::new();
    marks.push(&range_mark(9, 1, 1, 2, 2, "outline").into());
    renderer.set_range_marks(marks).unwrap();
    assert!(renderer.render(&model, 1, 1).is_err());
    assert_eq!(renderer.session.committed_frame(), frame.as_ref());
    assert_eq!(canvas.to_data_url().unwrap(), pixels);

    let marks = Array::new();
    marks.push(&range_mark(0, 1, 1, 2, 2, "solid").into());
    assert!(renderer.set_range_marks(marks).is_err());
}

#[wasm_bindgen_test]
fn resize_draws_to_the_new_surface() {
    let mut renderer = renderer();
    let model = Model::new("Workbook", "en", "UTC", "en").unwrap();
    renderer.render(&model, 1, 0).unwrap();
    assert!(renderer.resize(-1.0, 200.0, 1.0).is_err());
    assert!(renderer.session.committed_frame().is_some());

    renderer.resize(320.0, 200.0, 1.25).unwrap();
    let canvas = renderer.session.backend().canvas();
    assert_eq!((canvas.width(), canvas.height()), (400, 250));
    assert!(renderer.session.committed_frame().is_none());
    renderer.render(&model, 1, 0).unwrap();
    let frame = renderer.session.committed_frame().unwrap();
    assert_eq!(frame.sequence, 1);
    assert_eq!(frame.sheet.get(), model.selected_sheet());
}

#[wasm_bindgen_test]
fn model_draw_aligns_cells_and_interactive_draw_restores_pixel_offsets() {
    let mut renderer = renderer();
    let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
    renderer.render_view(&mut model, 1, 0).unwrap();
    renderer.scroll_by(&mut model, 1, 0, 3.0, 5.0).unwrap();
    let interactive = renderer.session.committed_frame().unwrap().viewport.scroll;
    assert_eq!((interactive.offset_x, interactive.offset_y), (3, 5));

    renderer.render(&model, 1, 0).unwrap();
    let aligned = renderer.session.committed_frame().unwrap().viewport.scroll;
    assert_eq!(aligned.first_cell, interactive.first_cell);
    assert_eq!((aligned.offset_x, aligned.offset_y), (0, 0));

    renderer.render_view(&mut model, 1, 0).unwrap();
    assert_eq!(
        renderer.session.committed_frame().unwrap().viewport.scroll,
        interactive
    );
}

#[wasm_bindgen_test]
fn interactive_draw_imports_a_direct_scroll_origin_change() {
    let mut renderer = renderer();
    let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
    renderer.render_view(&mut model, 1, 0).unwrap();
    renderer.scroll_by(&mut model, 1, 0, 3.0, 5.0).unwrap();

    model.set_top_left_visible_cell(20, 1).unwrap();
    renderer.render_view(&mut model, 1, 0).unwrap();
    let position = renderer.session.committed_frame().unwrap().viewport.scroll;
    assert_eq!(position.first_cell, CellCoord { row: 20, col: 1 });
    assert_eq!((position.offset_x, position.offset_y), (3, 0));
}

#[wasm_bindgen_test]
fn interactive_input_draws_a_direct_scroll_origin_change() {
    let mut renderer = renderer();
    let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
    renderer.render_view(&mut model, 1, 0).unwrap();

    model.set_top_left_visible_cell(20, 3).unwrap();
    renderer.scroll_by(&mut model, 1, 0, 0.0, 0.0).unwrap();
    assert_eq!(
        renderer.session.scroll_origin(),
        Some(CellCoord { row: 20, col: 3 })
    );
}

#[wasm_bindgen_test]
fn interactive_resize_normalizes_a_direct_scroll_origin_change() {
    let mut renderer = renderer();
    let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
    renderer.render_view(&mut model, 1, 0).unwrap();

    model.set_top_left_visible_cell(1_048_576, 16_384).unwrap();
    renderer.resize(480.0, 330.0, 1.0).unwrap();
    renderer.render_view(&mut model, 1, 0).unwrap();
    let frame = renderer.session.committed_frame().unwrap();
    let origin = frame.viewport.scroll.first_cell;
    assert!(origin.row > 1_048_500 && origin.col > 16_300);
    assert!(origin.row < 1_048_576 && origin.col < 16_384);
    assert_eq!(
        (model.top_row(), model.left_column()),
        (origin.row, origin.col)
    );
}

#[wasm_bindgen_test]
fn interactive_view_scrolls_past_hidden_cells_and_restores_the_pane() {
    let mut renderer = renderer();
    let mut model = Model::new("Workbook", "en", "UTC", "en").unwrap();
    model.user_model_mut().set_frozen_rows_count(0, 1).unwrap();
    model
        .user_model_mut()
        .set_frozen_columns_count(0, 1)
        .unwrap();
    model
        .user_model_mut()
        .set_rows_hidden(0, 3, 3, true)
        .unwrap();
    model
        .user_model_mut()
        .set_columns_hidden(0, 3, 3, true)
        .unwrap();
    model.new_sheet().unwrap();
    model.set_selected_sheet(0).unwrap();
    renderer.render_view(&mut model, 1, 0).unwrap();
    let (_, pane) = renderer.active_view.unwrap();
    let rect = renderer.session.scroll_pane_rect().unwrap();
    assert_eq!((pane.width, pane.height), (rect.width, rect.height));
    let selection = model.user_model().get_selected_cell();
    let dx = model.user_model().get_column_width(0, 2).unwrap().round() + 3.0;
    let dy = model.user_model().get_row_height(0, 2).unwrap().round() + 5.0;
    renderer.scroll_by(&mut model, 1, 0, dx, dy).unwrap();
    let position = renderer.session.committed_frame().unwrap().viewport.scroll;
    assert_eq!(position.first_cell, CellCoord { row: 4, col: 4 });
    assert_eq!((position.offset_x, position.offset_y), (3, 5));
    assert_eq!(model.user_model().get_selected_cell(), selection);

    model.set_selected_sheet(1).unwrap();
    renderer.render_view(&mut model, 1, 0).unwrap();
    assert_ne!(
        renderer.session.committed_frame().unwrap().viewport.scroll,
        position
    );
    model.set_selected_sheet(0).unwrap();
    renderer.resize(480.0, 330.0, 1.25).unwrap();
    renderer.render_view(&mut model, 1, 0).unwrap();
    assert_eq!(
        renderer.session.committed_frame().unwrap().viewport.scroll,
        position
    );

    let mut new_model = Model::new("New", "en", "UTC", "en").unwrap();
    renderer.render_view(&mut new_model, 2, 0).unwrap();
    assert_eq!(
        renderer
            .session
            .committed_frame()
            .unwrap()
            .viewport
            .scroll
            .first_cell,
        CellCoord { row: 1, col: 1 }
    );
}
