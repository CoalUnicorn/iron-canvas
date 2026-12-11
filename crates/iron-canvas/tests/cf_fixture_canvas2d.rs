#![cfg(target_arch = "wasm32")]

//! Browser proof that the conditional-formatting workbook fixture reaches the
//! real Canvas2D backend through the M1 compiler and shared session.

#[path = "support/selection.rs"]
mod test_selection;

use iron_canvas::{CanvasSession, RenderRequest, RevisionToken, SheetIndex, SheetRef};
use iron_canvas_canvas2d::Canvas2dSceneBackend;
use iron_canvas_core::{
    CanvasMetrics, CanvasSize, CanvasTheme, CellCoord, scene_geometry::GridRange,
};
use iron_canvas_ironcalc::WorksheetViewport;
use ironcalc::import::load_from_xlsx_bytes;
use ironcalc_base::{Model, UserModel};
use wasm_bindgen::JsCast;
use wasm_bindgen_test::*;
use web_sys::HtmlCanvasElement;

wasm_bindgen_test_configure!(run_in_browser);

const FIXTURE: &[u8] = include_bytes!("../../iron-canvas-ironcalc/tests/fixtures/cf_tests.xlsx");

fn make_canvas() -> HtmlCanvasElement {
    let document = web_sys::window()
        .expect("browser window")
        .document()
        .expect("browser document");
    document
        .create_element("canvas")
        .expect("canvas element creates")
        .dyn_into::<HtmlCanvasElement>()
        .expect("element is a canvas")
}

fn pixels(canvas: &HtmlCanvasElement) -> Vec<u8> {
    canvas
        .get_context("2d")
        .unwrap()
        .unwrap()
        .dyn_into::<web_sys::CanvasRenderingContext2d>()
        .unwrap()
        .get_image_data(
            0.0,
            0.0,
            f64::from(canvas.width()),
            f64::from(canvas.height()),
        )
        .unwrap()
        .data()
        .0
}

#[wasm_bindgen_test]
fn commit_replaces_old_pixels_after_target_composite_state_changes() {
    use iron_canvas_core::{
        PixelRect, Point,
        scene::{GridScene, Primitive, RenderBackend},
    };
    use std::rc::Rc;

    for reset_size in [false, true] {
        let canvas = make_canvas();
        let mut backend = Canvas2dSceneBackend::new(
            canvas.clone(),
            CanvasMetrics::new(CanvasSize { w: 8.0, h: 8.0 }, 1.0).unwrap(),
        )
        .unwrap();
        let clip = PixelRect {
            top_left: Point::default(),
            width: 8,
            height: 8,
        };
        let scene = GridScene {
            clip,
            passes: vec![Rc::from([Primitive::RectFill {
                rect: clip,
                color: Rc::from("red"),
            }])],
        };
        let staged = backend.stage_frame(&scene).unwrap();
        backend.commit_frame(staged).unwrap();
        if reset_size {
            canvas.set_width(canvas.width());
        }
        let context = canvas
            .get_context("2d")
            .unwrap()
            .unwrap()
            .dyn_into::<web_sys::CanvasRenderingContext2d>()
            .unwrap();
        context
            .set_global_composite_operation("source-over")
            .unwrap();
        context.set_fill_style_str("red");
        context.fill_rect(0.0, 0.0, 8.0, 8.0);
        assert!(
            pixels(&canvas)
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| pixel[3] == 255)
        );

        let empty = GridScene {
            clip,
            passes: Vec::new(),
        };
        let staged = backend.stage_frame(&empty).unwrap();
        backend.commit_frame(staged).unwrap();
        assert!(pixels(&canvas).iter().all(|channel| *channel == 0));
    }
}

#[wasm_bindgen_test]
fn cf_fixture_session_paints_colored_primitives_and_preserves_pixels_on_failure() {
    let workbook = load_from_xlsx_bytes(FIXTURE, "cf_tests", "en", "UTC").unwrap();
    let workbook = UserModel::from_model(Model::from_workbook(workbook, "en").unwrap());
    for dpr in [1.0, 1.25] {
        let canvas = make_canvas();
        let backend = Canvas2dSceneBackend::new(
            canvas.clone(),
            CanvasMetrics::new(
                CanvasSize {
                    w: 1100.0,
                    h: 700.0,
                },
                dpr,
            )
            .unwrap(),
        )
        .unwrap();
        let mut session = CanvasSession::new(backend);
        let mut request = RenderRequest {
            sheet: SheetIndex::new(0),
            revision: RevisionToken {
                workbook_id: 1,
                revision: 1,
            },
            viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 1100, 700),
            theme: CanvasTheme::light(),
            overlays: Default::default(),
        };
        for sheet in [SheetIndex::new(0), SheetIndex::new(1)] {
            request.sheet = sheet;
            session.render(&workbook, &request).unwrap();
            let painted = pixels(&canvas);
            let colorful = painted
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] > 0 && p[0].abs_diff(p[1]) > 30)
                .count();
            assert!(
                colorful > 500,
                "fixture needs colored CF pixels, got {colorful}"
            );
            let committed = session.committed_frame().cloned();
            request.sheet = SheetIndex::new(u32::MAX);
            assert!(session.render(&workbook, &request).is_err());
            assert_eq!(session.committed_frame(), committed.as_ref());
            assert_eq!(pixels(&canvas), painted);
            request.sheet = sheet;
            // A staging-size failure must also preserve the visible canvas.
            request.viewport.width = 1000;
            assert!(session.render(&workbook, &request).is_err());
            assert_eq!(session.committed_frame(), committed.as_ref());
            assert_eq!(pixels(&canvas), painted);
            request.viewport.width = 1100;
            session.render(&workbook, &request).unwrap();
            assert_eq!(
                pixels(&canvas),
                painted,
                "retries produce the same complete frame"
            );
        }
    }
}

#[wasm_bindgen_test]
fn composed_merge_overlay_restores_candidate_pixels_at_both_scales() {
    use iron_canvas::{HostIntent, OverlayState, PointerAction};
    use iron_canvas_core::{Point, scene_geometry::GridRange};
    use ironcalc_base::{expressions::types::Area, types::Link};
    let coord = |row, col| CellCoord { row, col };
    let mut workbook = UserModel::new_empty("composition", "en", "UTC", "en").unwrap();
    workbook.set_rows_height(0, 1, 20, 30.0).unwrap();
    workbook.set_columns_width(0, 1, 20, 70.0).unwrap();
    workbook.set_frozen_rows_count(0, 1).unwrap();
    workbook.set_frozen_columns_count(0, 1).unwrap();
    workbook.set_rows_hidden(0, 2, 2, true).unwrap();
    workbook.set_columns_hidden(0, 2, 2, true).unwrap();
    workbook.set_user_input(0, 3, 3, "linked merge").unwrap();
    workbook
        .merge_cells(&Area {
            sheet: 0,
            row: 3,
            column: 3,
            width: 4,
            height: 4,
        })
        .unwrap();
    workbook
        .set_cell_link(
            0,
            3,
            3,
            Link::External {
                target: "https://example.com".into(),
                tooltip: None,
            },
            None,
        )
        .unwrap();
    for dpr in [1.0, 1.25] {
        let canvas = make_canvas();
        let metrics = CanvasMetrics::new(CanvasSize { w: 500.0, h: 300.0 }, dpr).unwrap();
        let mut session =
            CanvasSession::new(Canvas2dSceneBackend::new(canvas.clone(), metrics).unwrap());
        let mut request = RenderRequest {
            sheet: SheetIndex::new(0),
            revision: RevisionToken {
                workbook_id: 5,
                revision: 1,
            },
            viewport: WorksheetViewport::aligned(coord(4, 4), 500, 300),
            theme: CanvasTheme::light(),
            overlays: OverlayState::default(),
        };
        session.render(&workbook, &request).unwrap();
        let base = pixels(&canvas);
        let merge = GridRange {
            first: coord(3, 3),
            last: coord(6, 6),
        };
        let rect = session.visible_fragments(merge)[0].rect;
        let point = rect.center();
        assert!(matches!(
            session.pointer_intent(point, PointerAction::ActivateLink),
            Some(HostIntent::ActivateLink { .. })
        ));
        request.overlays.selection_snapshot = Some(test_selection::snapshot(
            request.sheet_ref(),
            request.revision.revision,
            vec![GridRange {
                first: coord(1, 1),
                last: coord(9, 9),
            }],
            coord(4, 4),
        ));
        session.render(&workbook, &request).unwrap();
        let selected = pixels(&canvas);
        assert_ne!(selected, base);
        let interior = rect.inset(3, 3);
        for y in ((f64::from(interior.top()) * dpr).ceil() as usize)
            ..((f64::from(interior.bottom()) * dpr).floor() as usize)
        {
            for x in ((f64::from(interior.left()) * dpr).ceil() as usize)
                ..((f64::from(interior.right()) * dpr).floor() as usize)
            {
                let i = (y * canvas.width() as usize + x) * 4;
                assert_eq!(
                    &selected[i..i + 4],
                    &base[i..i + 4],
                    "active merge interior must restore prepared pixels"
                );
            }
        }
        let before = workbook.to_bytes();
        let old_link = session.link_at(point).cloned();
        workbook.delete_cell_link(0, 3, 3).unwrap();
        request.viewport.width = 499;
        assert!(session.render(&workbook, &request).is_err());
        assert_eq!(session.link_at(point), old_link.as_ref());
        assert_eq!(pixels(&canvas), selected);
        assert!(session.hit_test(Point { x: 1, y: 1 }).is_some());
        workbook = UserModel::from_bytes(&before, "en").unwrap();
        request.viewport.width = 500;
        session.render(&workbook, &request).unwrap();
        assert_eq!(pixels(&canvas), selected);
    }
}

// A new session detects stale output from earlier frames.
// It does not provide an independent reference for compiler output.
fn assert_new_session_pixels(
    session: &CanvasSession<Canvas2dSceneBackend>,
    model: &UserModel<'_>,
    request: &RenderRequest,
    dpr: f64,
) {
    let canvas = make_canvas();
    let metrics = CanvasMetrics::new(
        CanvasSize {
            w: f64::from(request.viewport.width),
            h: f64::from(request.viewport.height),
        },
        dpr,
    )
    .unwrap();
    let mut reference =
        CanvasSession::new(Canvas2dSceneBackend::new(canvas.clone(), metrics).unwrap());
    reference.render(model, request).unwrap();
    let actual = pixels(session.backend().canvas());
    let expected = pixels(&canvas);
    let differences = actual.iter().zip(&expected).filter(|(a, b)| a != b).count();
    let device_width = (f64::from(request.viewport.width) * dpr).round() as usize;
    let mut first = None;
    let mut min = (usize::MAX, usize::MAX);
    let mut max = (0usize, 0usize);
    for index in 0..actual.len().min(expected.len()) {
        if actual[index] == expected[index] {
            continue;
        }
        first.get_or_insert(index);
        let x = index / 4 % device_width;
        let y = index / 4 / device_width;
        min = (min.0.min(x), min.1.min(y));
        max = (max.0.max(x), max.1.max(y));
    }
    assert_eq!(
        differences,
        0,
        "Canvas2D output depends on earlier session state: dpr={dpr} offset=({}, {}) first={:?} box={min:?}..{max:?} actual={:?} expected={:?}",
        request.viewport.scroll.offset_x,
        request.viewport.scroll.offset_y,
        first.map(|index| (index / 4 % device_width, index / 4 / device_width)),
        first.map(|index| &actual[index..index + 4]),
        first.map(|index| &expected[index..index + 4]),
    );
}

#[wasm_bindgen_test]
fn text_spill_edits_offscreen_sources_and_overlays_match_a_new_session() {
    use iron_canvas_core::scene_geometry::GridRange;
    use ironcalc_base::expressions::types::Area;

    for (dpr, source_width) in [1.0, 1.25, 2.0]
        .into_iter()
        .flat_map(|dpr| [1.0, 60.0].map(|width| (dpr, width)))
    {
        let mut model = UserModel::new_empty("spill pixels", "en", "UTC", "en").unwrap();
        model.set_columns_width(0, 1, 12, 60.0).unwrap();
        model.set_columns_width(0, 1, 1, source_width).unwrap();
        model.set_rows_height(0, 1, 20, 32.0).unwrap();
        let left_text = "Offscreen left source extends into empty cells";
        let right_text = "Offscreen right source extends into empty cells";
        for row in 2..=8 {
            let (col, text, alignment) = match row % 3 {
                0 => (8, right_text, "right"),
                1 => (4, "Centered text extends on both sides", "center"),
                _ => (1, left_text, "left"),
            };
            model.set_user_input(0, row, col, text).unwrap();
            model
                .update_range_style(
                    &Area {
                        sheet: 0,
                        row,
                        column: col,
                        width: 1,
                        height: 1,
                    },
                    "alignment.horizontal",
                    alignment,
                )
                .unwrap();
        }
        let metrics = CanvasMetrics::new(CanvasSize { w: 348.0, h: 280.0 }, dpr).unwrap();
        let mut session =
            CanvasSession::new(Canvas2dSceneBackend::new(make_canvas(), metrics).unwrap());
        let mut request = RenderRequest {
            sheet: SheetIndex::new(0),
            revision: RevisionToken {
                workbook_id: 1,
                revision: 0,
            },
            viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 2 }, 348, 280),
            theme: CanvasTheme::light(),
            overlays: Default::default(),
        };
        session.render(&model, &request).unwrap();
        assert_new_session_pixels(&session, &model, &request, dpr);
        let before = pixels(session.backend().canvas());
        for step in 0..10 {
            match step {
                0 => model.set_user_input(0, 2, 1, "short").unwrap(),
                1 => model.set_user_input(0, 2, 1, left_text).unwrap(),
                2 => model.set_user_input(0, 2, 2, "=\"\"").unwrap(),
                3 => model
                    .range_clear_contents(&Area {
                        sheet: 0,
                        row: 2,
                        column: 2,
                        width: 1,
                        height: 1,
                    })
                    .unwrap(),
                4 => {
                    request.overlays.selection_snapshot = Some(test_selection::snapshot(
                        request.sheet_ref(),
                        request.revision.revision,
                        vec![GridRange {
                            first: CellCoord { row: 2, col: 2 },
                            last: CellCoord { row: 5, col: 5 },
                        }],
                        CellCoord { row: 2, col: 2 },
                    ));
                }
                5 => {
                    request.overlays = Default::default();
                    request.viewport.scroll.first_cell.row = 2;
                }
                6 => model.set_columns_hidden(0, 3, 3, true).unwrap(),
                7 => model.set_columns_hidden(0, 3, 3, false).unwrap(),
                8 => {
                    model.set_frozen_columns_count(0, 2).unwrap();
                    model.set_frozen_rows_count(0, 2).unwrap();
                    request.viewport.scroll.first_cell.col = 4;
                }
                _ => model
                    .merge_cells(&Area {
                        sheet: 0,
                        row: 4,
                        column: 4,
                        width: 2,
                        height: 1,
                    })
                    .unwrap(),
            }
            if step != 4 && step != 5 {
                request.revision.revision += 1;
            }
            session.render(&model, &request).unwrap();
            assert_new_session_pixels(&session, &model, &request, dpr);
            if step == 0 {
                assert_ne!(pixels(session.backend().canvas()), before);
            }
            if step == 1 || step == 3 {
                assert_eq!(pixels(session.backend().canvas()), before);
            }
        }
    }
}

#[path = "support/text_spill.rs"]
mod text_spill;

#[wasm_bindgen_test]
fn spill_paints_over_fills_and_keeps_borders_after_style_changes() {
    for dpr in [1.0, 1.25, 2.0] {
        let (mut model, mut request) = text_spill::fixture();
        let metrics = CanvasMetrics::new(
            CanvasSize {
                w: f64::from(request.viewport.width),
                h: f64::from(request.viewport.height),
            },
            dpr,
        )
        .unwrap();
        let mut session =
            CanvasSession::new(Canvas2dSceneBackend::new(make_canvas(), metrics).unwrap());
        session.render(&model, &request).unwrap();
        for color in ["#ffffff", "#00bfff", "#ffffff"] {
            text_spill::format(&mut model, color);
            request.revision.revision += 1;
            session.render(&model, &request).unwrap();
            assert_new_session_pixels(&session, &model, &request, dpr);
            let before = pixels(session.backend().canvas());
            let cell = session.cell_rect(2, 2).unwrap();
            let stride = session.backend().canvas().width() as usize * 4;
            model.set_user_input(0, 2, 1, "").unwrap();
            request.revision.revision += 1;
            session.render(&model, &request).unwrap();
            assert_new_session_pixels(&session, &model, &request, dpr);
            assert_ne!(
                text_spill::interior_pixels(&before, stride, cell, dpr),
                text_spill::interior_pixels(&pixels(session.backend().canvas()), stride, cell, dpr),
                "text must reach the formatted destination at scale {dpr}"
            );
            model.set_user_input(0, 2, 1, text_spill::TEXT).unwrap();
            request.revision.revision += 1;
            session.render(&model, &request).unwrap();
            assert_new_session_pixels(&session, &model, &request, dpr);
            assert_eq!(pixels(session.backend().canvas()), before);
        }
    }
}

#[wasm_bindgen_test]
fn text_layout_updates_after_wrap_style_and_theme_changes() {
    use ironcalc_base::expressions::types::Area;

    let mut model = UserModel::new_empty("text layout", "en", "UTC", "en").unwrap();
    let area = Area {
        sheet: 0,
        row: 1,
        column: 1,
        width: 3,
        height: 8,
    };
    model
        .update_range_style(&area, "alignment.wrap_text", "true")
        .unwrap();
    model.set_columns_width(0, 1, 3, 85.0).unwrap();
    model.set_rows_height(0, 1, 8, 54.0).unwrap();
    for row in 1..=8 {
        for col in 1..=3 {
            model
                .set_user_input(0, row, col, "  one  two\nthree ")
                .unwrap();
        }
    }
    for dpr in [1.0, 1.25, 2.0] {
        model.set_columns_width(0, 1, 3, 85.0).unwrap();
        model.update_range_style(&area, "font.b", "false").unwrap();
        let metrics = CanvasMetrics::new(CanvasSize { w: 400.0, h: 300.0 }, dpr).unwrap();
        let mut session =
            CanvasSession::new(Canvas2dSceneBackend::new(make_canvas(), metrics).unwrap());

        let mut request = RenderRequest {
            sheet: SheetIndex::new(0),
            revision: RevisionToken {
                workbook_id: 1,
                revision: 0,
            },
            viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 400, 300),
            theme: CanvasTheme::light(),
            overlays: Default::default(),
        };

        session.render(&model, &request).unwrap();
        assert_new_session_pixels(&session, &model, &request, dpr);
        for step in 0..6 {
            match step {
                0 => {} // An equal request still prepares text.
                1 => request.viewport.scroll.first_cell.row = 2,
                2 => model.set_columns_width(0, 1, 3, 65.0).unwrap(),
                3 => model.update_range_style(&area, "font.b", "true").unwrap(),
                4 => request.theme.default_text_color = "#654321".into(),
                _ => model.update_range_style(&area, "font.size", "16").unwrap(),
            }
            request.revision.revision += 1;
            let outcome = session.render(&model, &request).unwrap();

            assert!(outcome.extended_style_reads > 0);
            assert_new_session_pixels(&session, &model, &request, dpr);
        }
    }
}

#[wasm_bindgen_test]
fn offset_viewports_repaint_and_keep_queries_correct() {
    use ironcalc_base::types::Link;

    let mut model = UserModel::new_empty("offset viewport", "en", "UTC", "en").unwrap();
    model.set_rows_height(0, 1, 20, 24.0).unwrap();
    model.set_columns_width(0, 1, 20, 60.0).unwrap();
    model.set_user_input(0, 5, 5, "offset viewport").unwrap();
    model
        .set_cell_link(
            0,
            5,
            5,
            Link::External {
                target: "https://example.test".into(),
                tooltip: None,
            },
            None,
        )
        .unwrap();
    let mut request = RenderRequest {
        sheet: SheetIndex::new(0),
        revision: RevisionToken {
            workbook_id: 1,
            revision: 0,
        },
        viewport: WorksheetViewport::aligned(CellCoord { row: 5, col: 5 }, 400, 300),
        theme: CanvasTheme::light(),
        overlays: Default::default(),
    };
    let dpr = 1.25;
    let canvas = make_canvas();
    let metrics = CanvasMetrics::new(CanvasSize { w: 400.0, h: 300.0 }, dpr).unwrap();
    let mut session =
        CanvasSession::new(Canvas2dSceneBackend::new(canvas.clone(), metrics).unwrap());

    session.render(&model, &request).unwrap();
    session.render(&model, &request).unwrap();

    request.viewport.scroll.offset_x = 7;
    request.viewport.scroll.offset_y = 5;
    session.render(&model, &request).unwrap();
    assert_new_session_pixels(&session, &model, &request, dpr);
    session.render(&model, &request).unwrap();

    // A failed preparation keeps the committed frame.
    let frame = session.committed_frame().cloned();
    let before = pixels(&canvas);
    let mut invalid = request.clone();
    invalid.viewport.scroll.offset_x = 10_000;
    assert!(session.render(&model, &invalid).is_err());
    assert_eq!(session.committed_frame(), frame.as_ref());
    assert_eq!(pixels(&canvas), before);
    session.render(&model, &request).unwrap();
    assert_eq!(pixels(&canvas), before);
}

#[wasm_bindgen_test]
fn selection_union_headers_freeze_and_removal_match_a_new_session_at_four_scales() {
    use iron_canvas::{
        AreaId, SelectionArea, SelectionKind, SelectionMode, SelectionSnapshot, SelectionTarget,
    };
    use iron_canvas_core::{Point, scene_geometry::GridRange};
    use ironcalc_base::expressions::types::Area;
    let mut model = UserModel::new_empty("selection union", "en", "UTC", "en").unwrap();
    model.set_rows_height(0, 1, 50, 24.0).unwrap();
    model.set_columns_width(0, 1, 20, 60.0).unwrap();
    model.set_frozen_rows_count(0, 2).unwrap();
    model.set_frozen_columns_count(0, 2).unwrap();
    model.set_rows_hidden(0, 2, 2, true).unwrap();
    model.set_columns_hidden(0, 2, 2, true).unwrap();
    model
        .merge_cells(&Area {
            sheet: 0,
            row: 5,
            column: 5,
            width: 2,
            height: 2,
        })
        .unwrap();
    let cell = |row, col| CellCoord { row, col };
    let area = |id, first, last| {
        SelectionArea::new(
            AreaId(id),
            SelectionTarget::new(SelectionKind::Cells, first, last, GridRange { first, last })
                .unwrap(),
        )
    };
    for dpr in [1.0, 1.25, 1.5, 2.0] {
        let canvas = make_canvas();
        let metrics = CanvasMetrics::new(CanvasSize { w: 640.0, h: 400.0 }, dpr).unwrap();
        let mut session =
            CanvasSession::new(Canvas2dSceneBackend::new(canvas.clone(), metrics).unwrap());
        let first = area(1, cell(1, 1), cell(6, 6));
        let second = area(2, cell(3, 3), cell(8, 8));
        let mut request = RenderRequest {
            sheet: SheetIndex::new(0),
            revision: RevisionToken {
                workbook_id: 1,
                revision: 0,
            },
            viewport: WorksheetViewport::aligned(cell(3, 3), 640, 400),
            theme: CanvasTheme::light(),
            overlays: Default::default(),
        };
        let sheet_ref = request.sheet_ref();
        let revision = request.revision.revision;
        let snapshot = |areas| {
            SelectionSnapshot::new(
                sheet_ref,
                revision,
                areas,
                AreaId(1),
                cell(5, 5),
                SelectionMode::Normal,
            )
            .unwrap()
        };
        request.overlays.selection_snapshot = Some(snapshot(vec![first]));
        session.render(&model, &request).unwrap();
        let base = pixels(&canvas);
        let rect = session.cell_rect(4, 4).unwrap();
        let points = [
            rect.center(),
            Point {
                x: 1,
                y: rect.center().y,
            },
            Point {
                x: rect.center().x,
                y: 1,
            },
        ];
        request.overlays.selection_snapshot = Some(snapshot(vec![first, second]));
        let outcome = session.render(&model, &request).unwrap();
        assert!(outcome.grid_reused);
        assert_eq!(outcome.extended_style_reads, 0);
        let union = pixels(&canvas);
        for point in points {
            let x = (f64::from(point.x) * dpr).floor() as usize;
            let y = (f64::from(point.y) * dpr).floor() as usize;
            let offset = (y * canvas.width() as usize + x) * 4;
            assert_eq!(
                &union[offset..offset + 4],
                &base[offset..offset + 4],
                "one fill at {point:?}, scale {dpr}"
            );
        }
        assert_new_session_pixels(&session, &model, &request, dpr);
        let old_frame = session.committed_frame().cloned();
        request.revision.workbook_id = 2;
        assert!(session.render(&model, &request).is_err());
        assert_eq!(session.committed_frame(), old_frame.as_ref());
        assert_eq!(pixels(&canvas), union);
        request.revision.workbook_id = 1;
        request.viewport.scroll.first_cell = cell(4, 4);
        session.render(&model, &request).unwrap();
        assert_new_session_pixels(&session, &model, &request, dpr);
        request.overlays.selection_snapshot = None;
        session.render(&model, &request).unwrap();
        assert_new_session_pixels(&session, &model, &request, dpr);
    }
}

#[wasm_bindgen_test]
fn sheet_changes_and_pane_overlays_match_a_new_session() {
    use iron_canvas::OverlayState;
    use iron_canvas_core::scene_geometry::GridRange;

    let mut model = UserModel::new_empty("panes", "en", "UTC", "en").unwrap();
    model.new_sheet().unwrap();
    for sheet in 0..2 {
        for row in 1..20 {
            model
                .set_user_input(sheet, row, 1, &format!("sheet {sheet} row {row}"))
                .unwrap();
        }
    }
    for dpr in [1.0, 1.25, 2.0] {
        let metrics = CanvasMetrics::new(CanvasSize { w: 640.0, h: 400.0 }, dpr).unwrap();
        let mut first =
            CanvasSession::new(Canvas2dSceneBackend::new(make_canvas(), metrics).unwrap());
        let mut second =
            CanvasSession::new(Canvas2dSceneBackend::new(make_canvas(), metrics).unwrap());

        let mut request = RenderRequest {
            sheet: SheetIndex::new(0),
            revision: RevisionToken {
                workbook_id: 1,
                revision: 0,
            },
            viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 640, 400),
            theme: CanvasTheme::light(),
            overlays: Default::default(),
        };

        for sheet in [0, 1, 0] {
            request.sheet = SheetIndex::new(sheet);
            let outcome = first.render(&model, &request).unwrap();

            assert!(outcome.extended_style_reads > 0);
            assert_new_session_pixels(&first, &model, &request, dpr);
        }
        request.overlays.selection_snapshot = Some(test_selection::snapshot(
            request.sheet_ref(),
            request.revision.revision,
            vec![GridRange {
                first: CellCoord { row: 2, col: 1 },
                last: CellCoord { row: 3, col: 2 },
            }],
            CellCoord { row: 2, col: 1 },
        ));
        second.render(&model, &request).unwrap();
        assert_new_session_pixels(&second, &model, &request, dpr);
        first.render(&model, &request).unwrap();
        assert_new_session_pixels(&first, &model, &request, dpr);
        request.overlays = OverlayState::default();
        first.render(&model, &request).unwrap();
        assert_new_session_pixels(&first, &model, &request, dpr);
        request.viewport.scroll.first_cell.row = 2;
        first.render(&model, &request).unwrap();
        assert_new_session_pixels(&first, &model, &request, dpr);

        first.render(&model, &request).unwrap();
        assert_new_session_pixels(&first, &model, &request, dpr);
        first.render(&model, &request).unwrap();

        assert_new_session_pixels(&first, &model, &request, dpr);
    }
}
#[wasm_bindgen_test]
fn edits_scroll_overlays_and_reverts_match_a_new_session() {
    use iron_canvas_core::scene_geometry::GridRange;
    for dpr in [1.0, 1.25, 1.3, 1.5] {
        let mut model = UserModel::new_empty("complete frames", "en", "UTC", "en").unwrap();
        model.set_rows_height(0, 1, 80, 24.0).unwrap();
        model.set_columns_width(0, 1, 20, 80.0).unwrap();
        for row in 1..40 {
            for col in 1..8 {
                model
                    .set_user_input(0, row, col, &format!("{row}-{col}"))
                    .unwrap();
            }
        }
        let mut request = RenderRequest {
            sheet: SheetIndex::new(0),
            revision: RevisionToken {
                workbook_id: 1,
                revision: 0,
            },
            viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 640, 400),
            theme: CanvasTheme::light(),
            overlays: Default::default(),
        };
        let metrics = CanvasMetrics::new(CanvasSize { w: 640.0, h: 400.0 }, dpr).unwrap();
        let mut s = CanvasSession::new(Canvas2dSceneBackend::new(make_canvas(), metrics).unwrap());
        s.render(&model, &request).unwrap();
        let same = s.render(&model, &request).unwrap();

        assert!(same.grid_reused);
        assert_eq!(same.extended_style_reads, 0);
        for text in ["changed", "6-3", ""] {
            model.set_user_input(0, 6, 3, text).unwrap();
            request.revision.revision += 1;
            s.render(&model, &request).unwrap();
            assert_new_session_pixels(&s, &model, &request, dpr);
        }
        for row in [2, 3, 2, 1] {
            request.viewport.scroll.first_cell.row = row;
            s.render(&model, &request).unwrap();
            assert_new_session_pixels(&s, &model, &request, dpr);
        }
        request.overlays.selection_snapshot = Some(test_selection::snapshot(
            request.sheet_ref(),
            request.revision.revision,
            vec![GridRange {
                first: CellCoord { row: 3, col: 2 },
                last: CellCoord { row: 7, col: 4 },
            }],
            CellCoord { row: 4, col: 3 },
        ));
        let outcome = s.render(&model, &request).unwrap();
        assert!(outcome.grid_reused);
        assert_eq!(outcome.extended_style_reads, 0);
        assert_new_session_pixels(&s, &model, &request, dpr);
        request.overlays = Default::default();
        s.render(&model, &request).unwrap();
        assert_new_session_pixels(&s, &model, &request, dpr);
        model.set_frozen_rows_count(0, 2).unwrap();
        model.set_frozen_columns_count(0, 2).unwrap();
        model.set_rows_hidden(0, 4, 4, true).unwrap();
        model.set_columns_hidden(0, 3, 3, true).unwrap();
        request.revision.revision += 1;
        s.render(&model, &request).unwrap();
        assert_new_session_pixels(&s, &model, &request, dpr);
        model.set_user_input(0, 6, 5, "frozen edit").unwrap();
        request.revision.revision += 1;
        s.render(&model, &request).unwrap();
        assert_new_session_pixels(&s, &model, &request, dpr);
        request.theme = CanvasTheme::dark();
        s.render(&model, &request).unwrap();
        assert_new_session_pixels(&s, &model, &request, dpr);
    }
}
#[wasm_bindgen_test]
fn cf_revisions_repaint_visible_results_of_offscreen_edits() {
    use ironcalc_base::{
        cf_types::{CfRuleInput, Cfvo},
        types::Color,
    };
    for dpr in [1.0, 1.25] {
        let mut model = UserModel::new_empty("cf dependency", "en", "UTC", "en").unwrap();
        model.set_user_input(0, 1, 1, "5").unwrap();
        model.set_user_input(0, 100, 1, "10").unwrap();
        model
            .add_conditional_formatting(
                0,
                "A1:A100",
                CfRuleInput::DataBar {
                    min: Some(Cfvo::Number(0.0)),
                    max: None,
                    positive_color: Color::Rgb("#638EC6".into()),
                    negative_color: Color::Rgb("#FF0000".into()),
                    is_gradient: true,
                    show_value: true,
                },
            )
            .unwrap();
        let mut request = RenderRequest {
            sheet: SheetIndex::new(0),
            revision: RevisionToken {
                workbook_id: 1,
                revision: 0,
            },
            viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 400, 160),
            theme: CanvasTheme::light(),
            overlays: Default::default(),
        };
        let mut s = CanvasSession::new(
            Canvas2dSceneBackend::new(
                make_canvas(),
                CanvasMetrics::new(CanvasSize { w: 400.0, h: 160.0 }, dpr).unwrap(),
            )
            .unwrap(),
        );
        s.render(&model, &request).unwrap();
        let before = pixels(s.backend().canvas());
        model.set_user_input(0, 100, 1, "100").unwrap();
        request.revision.revision += 1;
        let outcome = s.render(&model, &request).unwrap();
        assert!(outcome.extended_style_reads > 0);
        assert_ne!(pixels(s.backend().canvas()), before);
        assert_new_session_pixels(&s, &model, &request, dpr);
    }
}

#[wasm_bindgen_test]
fn pixel_scrolling_matches_a_new_session_at_four_scales() {
    for dpr in [1.0, 1.25, 1.5, 2.0] {
        let mut model = UserModel::new_empty("pixel scroll", "en", "UTC", "en").unwrap();
        model.set_rows_height(0, 1, 80, 24.0).unwrap();
        model.set_columns_width(0, 1, 20, 80.0).unwrap();
        for row in 1..40 {
            for col in 1..8 {
                model
                    .set_user_input(0, row, col, &format!("{row}-{col}"))
                    .unwrap();
            }
        }
        let mut request = RenderRequest {
            sheet: SheetIndex::new(0),
            revision: RevisionToken {
                workbook_id: 1,
                revision: 0,
            },
            viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 640, 400),
            theme: CanvasTheme::light(),
            overlays: iron_canvas::OverlayState {
                selection_snapshot: Some(test_selection::snapshot(
                    SheetRef::new(1, SheetIndex::new(0)),
                    0,
                    vec![GridRange {
                        first: CellCoord { row: 3, col: 2 },
                        last: CellCoord { row: 5, col: 4 },
                    }],
                    CellCoord { row: 4, col: 3 },
                )),
                ..Default::default()
            },
        };
        let metrics = CanvasMetrics::new(CanvasSize { w: 640.0, h: 400.0 }, dpr).unwrap();
        let mut session =
            CanvasSession::new(Canvas2dSceneBackend::new(make_canvas(), metrics).unwrap());
        session.render(&model, &request).unwrap();
        for offset in [4, 8, 4, 0] {
            request.viewport.scroll.offset_y = offset;
            session.render(&model, &request).unwrap();
            assert_new_session_pixels(&session, &model, &request, dpr);
        }
        // Check horizontal pixel movement.
        request.viewport.scroll.offset_x = 4;
        session.render(&model, &request).unwrap();
        request.viewport.scroll.offset_x = 0;
        session.render(&model, &request).unwrap();
        if dpr == 1.25 {
            // One logical pixel is not an integral device pixel at 1.25.
            request.viewport.scroll.offset_y = 3;
            session.render(&model, &request).unwrap();
            request.viewport.scroll.offset_y = 4;
            session.render(&model, &request).unwrap();
        }
        // Check scrolling beside frozen panes.
        model.set_frozen_rows_count(0, 1).unwrap();
        request.viewport.scroll.first_cell.row = 2;
        request.viewport.scroll.offset_y = 0;
        session.render(&model, &request).unwrap();
    }
}

#[wasm_bindgen_test]
fn active_cell_overlay_survives_scroll_across_row_boundaries() {
    for dpr in [1.0, 1.25, 1.5, 2.0] {
        let mut model = UserModel::new_empty("active scroll", "en", "UTC", "en").unwrap();
        model.set_rows_height(0, 1, 80, 24.0).unwrap();
        model.set_columns_width(0, 1, 20, 80.0).unwrap();
        for row in 1..40 {
            for col in 1..8 {
                model
                    .set_user_input(0, row, col, &format!("{row}-{col}"))
                    .unwrap();
            }
        }
        let mut request = RenderRequest {
            sheet: SheetIndex::new(0),
            revision: RevisionToken {
                workbook_id: 1,
                revision: 0,
            },
            viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 640, 400),
            theme: CanvasTheme::light(),
            overlays: iron_canvas::OverlayState {
                selection_snapshot: Some(test_selection::snapshot(
                    SheetRef::new(1, SheetIndex::new(0)),
                    0,
                    vec![GridRange {
                        first: CellCoord { row: 4, col: 3 },
                        last: CellCoord { row: 4, col: 3 },
                    }],
                    CellCoord { row: 4, col: 3 },
                )),
                ..Default::default()
            },
        };
        let metrics = CanvasMetrics::new(CanvasSize { w: 640.0, h: 400.0 }, dpr).unwrap();
        let mut session =
            CanvasSession::new(Canvas2dSceneBackend::new(make_canvas(), metrics).unwrap());
        session.render(&model, &request).unwrap();
        for (row, offset) in [
            (1, 4),
            (2, 0),
            (2, 8),
            (3, 0),
            (8, 0),
            (8, 8),
            (2, 0),
            (1, 0),
        ] {
            request.viewport.scroll.first_cell.row = row;
            request.viewport.scroll.offset_y = offset;
            session.render(&model, &request).unwrap();
            assert_new_session_pixels(&session, &model, &request, dpr);
        }
    }
}

#[wasm_bindgen_test]
fn active_cell_entering_and_leaving_the_viewport_repaints_its_overlay() {
    for dpr in [1.0, 1.25] {
        let mut model = UserModel::new_empty("active offscreen", "en", "UTC", "en").unwrap();
        model.set_rows_height(0, 1, 80, 24.0).unwrap();
        model.set_columns_width(0, 1, 20, 80.0).unwrap();
        for row in 1..40 {
            for col in 1..8 {
                model
                    .set_user_input(0, row, col, &format!("{row}-{col}"))
                    .unwrap();
            }
        }
        let mut request = RenderRequest {
            sheet: SheetIndex::new(0),
            revision: RevisionToken {
                workbook_id: 1,
                revision: 0,
            },
            viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 640, 400),
            theme: CanvasTheme::light(),
            overlays: iron_canvas::OverlayState {
                selection_snapshot: Some(
                    iron_canvas::SelectionSnapshot::for_active_cell(
                        SheetRef::new(1, SheetIndex::new(0)),
                        0,
                        CellCoord { row: 18, col: 5 },
                    )
                    .unwrap(),
                ),
                ..Default::default()
            },
        };
        let metrics = CanvasMetrics::new(CanvasSize { w: 640.0, h: 400.0 }, dpr).unwrap();
        let mut session =
            CanvasSession::new(Canvas2dSceneBackend::new(make_canvas(), metrics).unwrap());
        session.render(&model, &request).unwrap();
        for (row, offset) in [(2, 0), (6, 4), (10, 0), (16, 0), (16, 8), (10, 0), (2, 0)] {
            request.viewport.scroll.first_cell.row = row;
            request.viewport.scroll.offset_y = offset;
            session.render(&model, &request).unwrap();
            assert_new_session_pixels(&session, &model, &request, dpr);
        }
    }
}

#[wasm_bindgen_test]
fn moving_active_cell_during_scroll_does_not_copy_old_overlay_ink() {
    for dpr in [1.0, 1.25, 1.5] {
        let mut model = UserModel::new_empty("moving active", "en", "UTC", "en").unwrap();
        model.set_rows_height(0, 1, 80, 24.0).unwrap();
        model.set_columns_width(0, 1, 20, 80.0).unwrap();
        for row in 1..40 {
            for col in 1..8 {
                model
                    .set_user_input(0, row, col, &format!("{row}-{col}"))
                    .unwrap();
            }
        }
        let mut request = RenderRequest {
            sheet: SheetIndex::new(0),
            revision: RevisionToken {
                workbook_id: 1,
                revision: 0,
            },
            viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 640, 400),
            theme: CanvasTheme::light(),
            overlays: iron_canvas::OverlayState {
                selection_snapshot: Some(test_selection::snapshot(
                    SheetRef::new(1, SheetIndex::new(0)),
                    0,
                    vec![GridRange {
                        first: CellCoord { row: 1, col: 2 },
                        last: CellCoord { row: 1, col: 3 },
                    }],
                    CellCoord { row: 1, col: 2 },
                )),
                ..Default::default()
            },
        };
        let metrics = CanvasMetrics::new(CanvasSize { w: 640.0, h: 400.0 }, dpr).unwrap();
        let mut session =
            CanvasSession::new(Canvas2dSceneBackend::new(make_canvas(), metrics).unwrap());
        session.render(&model, &request).unwrap();
        for (row, offset) in [(2, 0), (2, 8), (3, 0), (3, 4), (2, 4), (1, 0)] {
            request.viewport.scroll.first_cell.row = row;
            request.viewport.scroll.offset_y = offset;
            request.overlays.selection_snapshot = Some(test_selection::snapshot(
                request.sheet_ref(),
                request.revision.revision,
                vec![GridRange {
                    first: CellCoord { row, col: 2 },
                    last: CellCoord { row, col: 3 },
                }],
                CellCoord { row, col: 2 },
            ));
            session.render(&model, &request).unwrap();
            assert_new_session_pixels(&session, &model, &request, dpr);
        }
    }
}

#[wasm_bindgen_test]
fn failed_frames_keep_pixels_and_queries_until_retry() {
    use iron_canvas::RenderBackend;
    use iron_canvas_core::{painter::TextMetrics, scene::GridScene};
    use ironcalc_base::types::Link;
    use std::{cell::Cell, rc::Rc};
    struct Failing {
        inner: Canvas2dSceneBackend,
        fail: Rc<Cell<u8>>,
    }
    impl RenderBackend for Failing {
        type StagedFrame = <Canvas2dSceneBackend as RenderBackend>::StagedFrame;
        type Error = wasm_bindgen::JsValue;
        fn metrics(&self) -> &dyn TextMetrics {
            self.inner.metrics()
        }
        fn stage_frame(&mut self, s: &GridScene) -> Result<Self::StagedFrame, Self::Error> {
            let staged = self.inner.stage_frame(s)?;
            if self.fail.get() == 1 {
                Err("late stage".into())
            } else {
                Ok(staged)
            }
        }
        fn commit_frame(&mut self, s: Self::StagedFrame) -> Result<(), Self::Error> {
            if self.fail.get() == 2 {
                Err("commit".into())
            } else {
                self.inner.commit_frame(s)
            }
        }
    }
    let mut model = UserModel::new_empty("failure", "en", "UTC", "en").unwrap();
    model.set_user_input(0, 1, 1, "same label").unwrap();
    model
        .set_cell_link(
            0,
            1,
            1,
            Link::External {
                target: "https://old.example".into(),
                tooltip: None,
            },
            None,
        )
        .unwrap();
    let canvas = make_canvas();
    let fail = Rc::new(Cell::new(0));
    let mut session = CanvasSession::new(Failing {
        inner: Canvas2dSceneBackend::new(
            canvas.clone(),
            CanvasMetrics::new(CanvasSize { w: 400.0, h: 200.0 }, 1.25).unwrap(),
        )
        .unwrap(),
        fail: Rc::clone(&fail),
    });
    let mut request = RenderRequest {
        sheet: SheetIndex::new(0),
        revision: RevisionToken {
            workbook_id: 1,
            revision: 0,
        },
        viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 400, 200),
        theme: CanvasTheme::light(),
        overlays: Default::default(),
    };
    session.render(&model, &request).unwrap();
    let old = pixels(&canvas);
    let frame = session.committed_frame().cloned();
    let point = session.cell_rect(1, 1).expect("first cell rect").center();
    let link = session.link_at(point).cloned();
    model
        .set_cell_link(
            0,
            1,
            1,
            Link::External {
                target: "https://new.example".into(),
                tooltip: None,
            },
            None,
        )
        .unwrap();
    request.revision.revision += 1;
    for mode in [1, 2] {
        fail.set(mode);
        assert!(session.render(&model, &request).is_err());
        assert_eq!(pixels(&canvas), old);
        assert_eq!(session.committed_frame(), frame.as_ref());
        assert_eq!(session.link_at(point), link.as_ref());
    }
    fail.set(0);
    let done = session.render(&model, &request).unwrap();
    assert_eq!(done.sequence, 2);
    assert_ne!(session.link_at(point), link.as_ref());
    assert_eq!(pixels(&canvas), old);
    model.set_user_input(0, 3, 2, "new pixels").unwrap();
    request.revision.revision += 1;
    for mode in [1, 2] {
        fail.set(mode);
        assert!(session.render(&model, &request).is_err());
        assert_eq!(pixels(&canvas), old);
    }
    fail.set(0);
    session.render(&model, &request).unwrap();
    model.set_user_input(0, 3, 2, "").unwrap();
    request.revision.revision += 1;
    session.render(&model, &request).unwrap();
    assert_eq!(pixels(&canvas), old);
}

#[wasm_bindgen_test]
fn fixture_cf_edits_match_a_new_session_with_translucent_background() {
    let book = load_from_xlsx_bytes(FIXTURE, "cf_tests", "en", "UTC").unwrap();
    let mut model = UserModel::from_model(Model::from_workbook(book, "en").unwrap());
    for sheet in [0, 1] {
        let mut request = RenderRequest {
            sheet: SheetIndex::new(sheet),
            revision: RevisionToken {
                workbook_id: 1,
                revision: 0,
            },
            viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 1100, 700),
            theme: CanvasTheme::light(),
            overlays: Default::default(),
        };
        request.theme.cell_bg = "rgba(250,245,240,0.7)".into();
        let mut session = CanvasSession::new(
            Canvas2dSceneBackend::new(
                make_canvas(),
                CanvasMetrics::new(
                    CanvasSize {
                        w: 1100.0,
                        h: 700.0,
                    },
                    1.25,
                )
                .unwrap(),
            )
            .unwrap(),
        );
        session.render(&model, &request).unwrap();
        for value in ["3", "9", "-5"] {
            model
                .set_user_input(sheet, 2, if sheet == 0 { 8 } else { 2 }, value)
                .unwrap();
            request.revision.revision += 1;
            session.render(&model, &request).unwrap();
            assert_new_session_pixels(&session, &model, &request, 1.25);
        }
    }
}

#[path = "support/text_wrap.rs"]
mod text_wrap;

#[wasm_bindgen_test]
fn unicode_wrap_and_autofit_match_a_new_session_after_font_changes() {
    use iron_canvas_core::{
        painter::TextBaseline,
        scene::{Primitive, RenderBackend},
    };
    for dpr in [1.0, 1.25, 2.0] {
        let (mut model, mut request) = text_wrap::fixture();
        let mut session = CanvasSession::new(
            Canvas2dSceneBackend::new(
                make_canvas(),
                CanvasMetrics::new(CanvasSize { w: 500.0, h: 600.0 }, dpr).unwrap(),
            )
            .unwrap(),
        );
        text_wrap::fit(&mut model, session.backend().metrics());
        session.render(&model, &request).unwrap();
        assert_new_session_pixels(&session, &model, &request, dpr);
        // Check actual Canvas font extents, not only equality of two render paths.
        let frame = iron_canvas_ironcalc::WorksheetCompiler::new()
            .prepare(
                iron_canvas_ironcalc::WorksheetContext {
                    workbook: &model,
                    sheet: request.sheet,
                    theme: &request.theme,
                },
                request.viewport,
                session.backend().metrics(),
            )
            .unwrap();
        let mut count = 0;
        let mut last_baseline = None;
        let mut underlines = 0;
        for op in frame.scene.passes.iter().flat_map(|pass| pass.iter()) {
            if let Primitive::Text {
                y,
                font_css,
                baseline: TextBaseline::Alphabetic,
                ..
            } = op
            {
                let font = session.backend().metrics().font_metrics(font_css).unwrap();
                assert!(font.is_valid());
                assert!(frame.data.cells().any(|cell| cell.coordinate.col == 1
                    && *y - font.ascent >= f64::from(cell.bounds.top()) + 4.0 - 1e-8
                    && *y + font.descent <= f64::from(cell.bounds.bottom()) - 4.0 + 1e-8));
                count += 1;
                last_baseline = Some(*y);
            } else if let Primitive::TextLine { y, .. } = op {
                // This fixture has underlined cells and links, but no strike.
                assert!(*y > last_baseline.unwrap());
                underlines += 1;
            }
        }
        assert!(count > 4);
        assert!(underlines > 0);
        for step in 0..6 {
            text_wrap::update(&mut model, step);
            text_wrap::fit(&mut model, session.backend().metrics());
            request.revision.revision += 1;
            session.render(&model, &request).unwrap();
            assert_new_session_pixels(&session, &model, &request, dpr);
        }

        session.render(&model, &request).unwrap();
        assert_new_session_pixels(&session, &model, &request, dpr);
    }
}

#[wasm_bindgen_test]
fn overlay_changes_keep_grid_pixels_and_match_a_new_session() {
    let coord = |row, col| CellCoord { row, col };
    for dpr in [1.0, 1.25] {
        let mut model = UserModel::new_empty("overlay boundary", "en", "UTC", "en").unwrap();
        for row in 1..24 {
            for col in 1..8 {
                model
                    .set_user_input(0, row, col, &format!("{row}-{col}"))
                    .unwrap();
            }
        }
        let request = RenderRequest {
            sheet: SheetIndex::new(0),
            revision: RevisionToken {
                workbook_id: 1,
                revision: 0,
            },
            viewport: WorksheetViewport::aligned(coord(1, 1), 400, 200),
            theme: CanvasTheme::light(),
            overlays: iron_canvas::OverlayState::default(),
        };
        let canvas = make_canvas();
        let metrics = CanvasMetrics::new(CanvasSize { w: 400.0, h: 200.0 }, dpr).unwrap();
        let mut session =
            CanvasSession::new(Canvas2dSceneBackend::new(canvas.clone(), metrics).unwrap());
        session.render(&model, &request).unwrap();
        let base = pixels(&canvas);

        let mut selected = request.clone();
        selected.overlays.selection_snapshot = Some(test_selection::snapshot(
            request.sheet_ref(),
            request.revision.revision,
            vec![GridRange {
                first: coord(2, 2),
                last: coord(8, 5),
            }],
            coord(3, 3),
        ));
        let outcome = session.render(&model, &selected).unwrap();
        assert!(outcome.grid_reused);
        assert_eq!(outcome.extended_style_reads, 0);
        assert_ne!(pixels(&canvas), base);
        assert_new_session_pixels(&session, &model, &selected, dpr);

        // Overlay colours rebuild only the overlay layer.
        selected.theme.selection_color = "#FF8800".into();
        selected.theme.selection_fill = "rgba(255,136,0,0.2)".into();
        let outcome = session.render(&model, &selected).unwrap();
        assert!(outcome.grid_reused);
        assert_eq!(outcome.extended_style_reads, 0);
        assert_new_session_pixels(&session, &model, &selected, dpr);

        // Removing the overlay restores the grid-only pixels.
        let outcome = session.render(&model, &request).unwrap();
        assert!(outcome.grid_reused);
        assert_eq!(outcome.extended_style_reads, 0);
        assert_eq!(pixels(&canvas), base);
        assert_new_session_pixels(&session, &model, &request, dpr);
    }
}

#[wasm_bindgen_test]
fn passive_marks_match_fresh_at_fractional_scale_zoom_and_frozen_panes() {
    use iron_canvas::{RangeMark, RangeMarkStyle, RenderError};
    use ironcalc_base::expressions::types::Area;
    let range = |r1, c1, r2, c2| GridRange {
        first: CellCoord { row: r1, col: c1 },
        last: CellCoord { row: r2, col: c2 },
    };
    for dpr in [1.0, 1.25, 2.0] {
        for zoom in [0.75, 1.5] {
            let mut model = UserModel::new_empty("marks", "en", "UTC", "en").unwrap();
            model.new_sheet().unwrap();
            model.set_rows_height(0, 1, 30, 24.0 * zoom).unwrap();
            model.set_columns_width(0, 1, 20, 65.0 * zoom).unwrap();
            model.set_frozen_rows_count(0, 1).unwrap();
            model.set_frozen_columns_count(0, 1).unwrap();
            model.set_rows_hidden(0, 2, 2, true).unwrap();
            model.set_columns_hidden(0, 2, 2, true).unwrap();
            model.set_user_input(0, 4, 4, "merged content").unwrap();
            model
                .merge_cells(&Area {
                    sheet: 0,
                    row: 4,
                    column: 4,
                    width: 3,
                    height: 2,
                })
                .unwrap();
            let before = model.to_bytes();
            let mut request = RenderRequest {
                sheet: SheetIndex::new(0),
                revision: RevisionToken {
                    workbook_id: 1,
                    revision: 1,
                },
                viewport: WorksheetViewport::aligned(CellCoord { row: 4, col: 4 }, 440, 260),
                theme: if zoom < 1.0 {
                    CanvasTheme::light()
                } else {
                    CanvasTheme::dark()
                },
                overlays: Default::default(),
            };
            request.overlays.selection_snapshot = Some(test_selection::snapshot(
                request.sheet_ref(),
                1,
                vec![range(4, 4, 4, 4)],
                CellCoord { row: 4, col: 4 },
            ));
            let canvas = make_canvas();
            let metrics = CanvasMetrics::new(CanvasSize { w: 440.0, h: 260.0 }, dpr).unwrap();
            let mut session =
                CanvasSession::new(Canvas2dSceneBackend::new(canvas.clone(), metrics).unwrap());
            session.render(&model, &request).unwrap();
            let baseline = pixels(&canvas);
            for marks in [
                vec![
                    RangeMark {
                        sheet: 0,
                        range: range(1, 1, 8, 8),
                        style: RangeMarkStyle::InspectionTint,
                        color_index: 0,
                    },
                    RangeMark {
                        sheet: 0,
                        range: range(4, 4, 4, 4),
                        style: RangeMarkStyle::InspectionTint,
                        color_index: 1,
                    },
                ],
                vec![RangeMark {
                    sheet: 0,
                    range: range(7, 7, 4, 4),
                    style: RangeMarkStyle::InspectionOutline,
                    color_index: 3,
                }],
                vec![RangeMark {
                    sheet: 1,
                    range: range(1, 1, 8, 8),
                    style: RangeMarkStyle::InspectionTint,
                    color_index: 2,
                }],
                vec![],
            ] {
                request.overlays.range_marks = marks;
                assert_eq!(
                    session
                        .render(&model, &request)
                        .unwrap()
                        .extended_style_reads,
                    0
                );
                assert_new_session_pixels(&session, &model, &request, dpr);
                let committed = session.committed_frame().cloned();
                let visible = pixels(&canvas);
                let has_visible_marks = request
                    .overlays
                    .range_marks
                    .iter()
                    .any(|mark| mark.sheet == 0);
                assert_eq!(
                    visible != baseline,
                    has_visible_marks,
                    "DPR {dpr}, zoom {zoom}"
                );
                let mut invalid = request.clone();
                invalid.overlays.range_marks.push(RangeMark {
                    sheet: 1,
                    range: range(0, 1, 1, 1),
                    style: RangeMarkStyle::InspectionTint,
                    color_index: 0,
                });
                assert!(matches!(
                    session.render(&model, &invalid),
                    Err(RenderError::InvalidRangeMark { .. })
                ));
                assert_eq!(session.committed_frame(), committed.as_ref());
                assert_eq!(pixels(&canvas), visible);
            }
            assert_eq!(pixels(&canvas), baseline);
            assert_eq!(model.to_bytes(), before);
        }
    }
}
