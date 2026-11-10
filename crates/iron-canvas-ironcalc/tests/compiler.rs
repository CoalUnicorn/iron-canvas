use iron_canvas_core::{
    CanvasTheme, CellCoord, PixelRect, Point, painter::TextMetrics, scene::Primitive,
};
use iron_canvas_ironcalc::{
    AxesScope, AxisSource, CellPlacement, CellReadOperation, PreparedWorksheet, WorksheetAxes,
    WorksheetAxesInput, WorksheetCompiler, WorksheetContext, WorksheetViewport, get_column_sizes,
    get_row_sizes,
};
use ironcalc_base::UserModel;
use ironcalc_base::expressions::types::Area;
use ironcalc_base::types as ic;
struct Metrics;
impl TextMetrics for Metrics {
    fn measure_text_width(&self, text: &str, _: &str) -> f64 {
        text.chars().count() as f64 * 8.0
    }
}

/// Compile a small viewport with the shared metrics/theme the other tests use.
fn prepared(workbook: &UserModel<'_>) -> PreparedWorksheet {
    WorksheetCompiler::new()
        .prepare(
            WorksheetContext {
                workbook,
                sheet: 0,
                theme: &CanvasTheme::light(),
            },
            WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 100, 30),
            &Metrics,
        )
        .unwrap()
}

fn external(target: &str) -> ic::Link {
    ic::Link::External {
        target: target.to_string(),
        tooltip: None,
    }
}

#[test]
fn preparation_includes_offscreen_links_and_merges() {
    let mut workbook = UserModel::new_empty("workbook", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "visible").unwrap();
    workbook
        .set_cell_link(0, 100, 1, external("https://example.com"), None)
        .unwrap();
    workbook
        .merge_cells(&Area {
            sheet: 0,
            row: 100,
            column: 3,
            width: 2,
            height: 1,
        })
        .unwrap();
    let frame = prepared(&workbook);
    assert_eq!(frame.links.len(), 1);
    assert_eq!((frame.links[0].row, frame.links[0].column), (100, 1));
    assert_eq!(frame.merges.len(), 1);
    assert_eq!((frame.merges[0].row, frame.merges[0].column), (100, 3));
}

#[test]
fn supplied_axes_match_the_individual_dimension_path() {
    let mut workbook = UserModel::new_empty("axes", "en", "UTC", "en").unwrap();
    for row in 1..=40 {
        workbook
            .set_rows_height(0, row, row, 10.0 + f64::from(row % 7))
            .unwrap();
    }
    for column in 1..=20 {
        workbook
            .set_columns_width(0, column, column, 20.0 + f64::from(column % 5))
            .unwrap();
    }
    workbook.set_rows_hidden(0, 5, 7, true).unwrap();
    workbook.set_columns_hidden(0, 3, 3, true).unwrap();
    workbook
        .set_user_input(0, 1, 1, "text that spills past a cell")
        .unwrap();
    workbook.set_user_input(0, 6, 2, "hidden value").unwrap();
    workbook
        .merge_cells(&Area {
            sheet: 0,
            row: 10,
            column: 2,
            width: 3,
            height: 2,
        })
        .unwrap();
    let compiler = WorksheetCompiler::new();
    let theme = CanvasTheme::light();
    let viewport = WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 700, 400);

    let direct = compiler
        .prepare(
            WorksheetContext {
                workbook: &workbook,
                sheet: 0,
                theme: &theme,
            },
            viewport,
            &Metrics,
        )
        .unwrap();
    let source = AxisSource::resolve(&workbook, 0, 9, 4).unwrap();
    let axes = WorksheetAxes::from_sizes(
        &get_row_sizes(&workbook, 0).unwrap(),
        &get_column_sizes(&workbook, 0).unwrap(),
    )
    .unwrap()
    .with_scope(AxesScope {
        workbook_id: 9,
        sheet_id: source.sheet_id,
        revision: 4,
    });
    let supplied_axes = Some(WorksheetAxesInput {
        axes: &axes,
        workbook_id: 9,
        revision: 4,
    });
    let supplied = compiler
        .prepare_with_axes(
            WorksheetContext {
                workbook: &workbook,
                sheet: 0,
                theme: &theme,
            },
            viewport,
            &Metrics,
            supplied_axes,
        )
        .unwrap();
    assert_eq!(supplied.scene, direct.scene);
    assert_eq!(supplied.geometry, direct.geometry);
    assert_eq!(supplied.merges, direct.merges);

    // Another workbook or revision is a request error, not a silent resample.
    for (workbook_id, revision) in [(8, 4), (9, 5)] {
        let stale = Some(WorksheetAxesInput {
            axes: &axes,
            workbook_id,
            revision,
        });
        let error = compiler
            .prepare_with_axes(
                WorksheetContext {
                    workbook: &workbook,
                    sheet: 0,
                    theme: &theme,
                },
                viewport,
                &Metrics,
                stale,
            )
            .unwrap_err();
        assert_eq!(error.operation, CellReadOperation::Request, "{error}");
    }
    // The scope sheet ID must match the compiled worksheet index.
    workbook.new_sheet().unwrap();
    let error = compiler
        .prepare_with_axes(
            WorksheetContext {
                workbook: &workbook,
                sheet: 1,
                theme: &theme,
            },
            viewport,
            &Metrics,
            supplied_axes,
        )
        .unwrap_err();
    assert_eq!(error.operation, CellReadOperation::Request, "{error}");
}

#[test]
fn viewport_placements_keep_pane_order_and_full_bounds() {
    let mut workbook = UserModel::new_empty("workbook", "en", "UTC", "en").unwrap();
    workbook.set_rows_height(0, 1, 10, 24.0).unwrap();
    workbook.set_columns_width(0, 1, 10, 60.0).unwrap();
    workbook.set_frozen_rows_count(0, 2).unwrap();
    workbook.set_frozen_columns_count(0, 2).unwrap();
    workbook.set_rows_hidden(0, 2, 2, true).unwrap();
    workbook.set_columns_hidden(0, 2, 2, true).unwrap();
    let viewport = WorksheetViewport::aligned(CellCoord { row: 5, col: 5 }, 180, 82);
    let prepared = WorksheetCompiler::new()
        .prepare(
            WorksheetContext {
                workbook: &workbook,
                sheet: 0,
                theme: &CanvasTheme::light(),
            },
            viewport,
            &Metrics,
        )
        .unwrap();

    // The last row and column cross the viewport edge. Their placements
    // retain full bounds so callers can position text before clipping.
    // The reserved header fits seven digits: 7 * 8 + 16 = 72.
    let expected: Vec<_> = [
        (1, 1, 72, 24),
        (1, 5, 132, 24),
        (5, 1, 72, 48),
        (6, 1, 72, 72),
        (5, 5, 132, 48),
        (6, 5, 132, 72),
    ]
    .into_iter()
    .map(|(row, col, x, y)| CellPlacement {
        coordinate: CellCoord { row, col },
        bounds: PixelRect {
            top_left: Point { x, y },
            width: 60,
            height: 24,
        },
    })
    .collect();
    assert_eq!(prepared.cell_count(), expected.len());
    assert_eq!(prepared.cells().collect::<Vec<_>>(), expected);

    let cloned = prepared.clone();
    drop(prepared);
    assert_eq!(cloned.cells().collect::<Vec<_>>(), expected);
}

#[test]
fn empty_viewports_have_no_placements() {
    let workbook = UserModel::new_empty("workbook", "en", "UTC", "en").unwrap();
    for (width, height) in [(0, 0), (0, 100), (100, 0), (48, 100), (100, 24)] {
        let prepared = WorksheetCompiler::new()
            .prepare(
                WorksheetContext {
                    workbook: &workbook,
                    sheet: 0,
                    theme: &CanvasTheme::light(),
                },
                WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, width, height),
                &Metrics,
            )
            .unwrap();
        assert_eq!(prepared.cell_count(), 0);
        assert_eq!(prepared.cells().next(), None);
    }
}

#[test]
fn compiler_reads_visible_cells_without_changing_workbook_or_view() {
    let mut workbook = UserModel::new_empty("workbook", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "42").unwrap();
    workbook.set_rows_height(0, 1, 1, 30.0).unwrap();
    workbook.set_columns_width(0, 1, 1, 100.0).unwrap();
    let before = workbook.to_bytes();
    let frame = WorksheetCompiler::new()
        .prepare(
            WorksheetContext {
                workbook: &workbook,
                sheet: 0,
                theme: &CanvasTheme::light(),
            },
            WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 172, 54),
            &Metrics,
        )
        .unwrap();
    assert_eq!(frame.extended_style_reads, 1);
    assert_eq!(frame.cell_count(), 1);
    assert_eq!(workbook.to_bytes(), before);
    assert!(
        frame.scene.passes[4]
            .iter()
            .any(|op| matches!(op, Primitive::Text { text, .. } if text == "42"))
    );
}

#[test]
fn explicit_black_font_color_is_preserved_on_dark_theme() {
    let mut workbook = UserModel::new_empty("workbook", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "explicit black").unwrap();
    workbook.set_user_input(0, 1, 2, "default color").unwrap();
    workbook
        .update_range_style(
            &Area {
                sheet: 0,
                row: 1,
                column: 1,
                width: 1,
                height: 1,
            },
            "font.color",
            "#000000",
        )
        .unwrap();

    let theme = CanvasTheme::dark();
    let prepared = WorksheetCompiler::new()
        .prepare(
            WorksheetContext {
                workbook: &workbook,
                sheet: 0,
                theme: &theme,
            },
            WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 500, 44),
            &Metrics,
        )
        .unwrap();
    let text_colors: Vec<_> = prepared.scene.passes[4]
        .iter()
        .filter_map(|primitive| match primitive {
            Primitive::Text { text, color, .. } => Some((text.as_str(), color.as_ref())),
            _ => None,
        })
        .collect();

    assert!(text_colors.contains(&("explicit black", "#000000")));
    assert!(text_colors.contains(&("default color", theme.default_text_color.as_ref())));
}

#[test]
fn invalid_sheet_is_rejected_even_without_cells() {
    let workbook = UserModel::new_empty("workbook", "en", "UTC", "en").unwrap();
    assert!(
        WorksheetCompiler::new()
            .prepare(
                WorksheetContext {
                    workbook: &workbook,
                    sheet: u32::MAX,
                    theme: &CanvasTheme::light()
                },
                WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 0, 0),
                &Metrics,
            )
            .is_err()
    );
}

#[test]
fn invalid_coordinates_return_an_error_instead_of_a_scene() {
    let workbook = UserModel::new_empty("workbook", "en", "UTC", "en").unwrap();
    for coordinate in [
        CellCoord { row: 0, col: 1 },
        CellCoord { row: 1, col: 0 },
        CellCoord {
            row: 1_048_577,
            col: 1,
        },
        CellCoord {
            row: 1,
            col: 16_385,
        },
    ] {
        assert!(
            WorksheetCompiler::new()
                .prepare(
                    WorksheetContext {
                        workbook: &workbook,
                        sheet: 0,
                        theme: &CanvasTheme::light()
                    },
                    WorksheetViewport::aligned(coordinate, 172, 54),
                    &Metrics,
                )
                .is_err()
        );
    }
}

#[test]
fn explicit_sheet_does_not_change_selection() {
    let mut workbook = UserModel::new_empty("workbook", "en", "UTC", "en").unwrap();
    workbook.new_sheet().unwrap();
    workbook.set_user_input(0, 1, 1, "first sheet").unwrap();
    workbook.set_user_input(1, 1, 1, "second sheet").unwrap();
    let before = workbook.to_bytes();
    let result = WorksheetCompiler::new()
        .prepare(
            WorksheetContext {
                workbook: &workbook,
                sheet: 0,
                theme: &CanvasTheme::light(),
            },
            WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 100, 30),
            &Metrics,
        )
        .unwrap();
    assert!(
        result.scene.passes[4]
            .iter()
            .any(|p| matches!(p, Primitive::Text {text, ..} if text == "first sheet"))
    );
    assert_eq!(workbook.to_bytes(), before);
}

/// The compiler surfaces the engine's worksheet links: a static link and a
/// formula link are both reported, the static one wins at an address that has
/// both, and `dynamic` distinguishes them.
#[test]
fn prepared_worksheet_reports_static_and_formula_links_with_static_precedence() {
    let mut workbook = UserModel::new_empty("workbook", "en", "UTC", "en").unwrap();
    workbook
        .set_cell_link(0, 1, 1, external("https://static.example"), None)
        .expect("static link write");
    workbook
        .set_user_input(0, 2, 1, "=HYPERLINK(\"https://formula.example\",\"x\")")
        .expect("formula write");
    workbook
        .set_user_input(0, 3, 1, "=HYPERLINK(\"https://dynamic.example\",\"y\")")
        .expect("formula write");
    workbook.evaluate();
    workbook
        .set_cell_link(0, 3, 1, external("https://static-wins.example"), None)
        .expect("static link write");
    workbook.evaluate();

    let links = prepared(&workbook).links;
    let at = |row, column| {
        links
            .iter()
            .find(|link| link.row == row && link.column == column)
            .unwrap_or_else(|| panic!("no link at ({row}, {column})"))
    };

    let static_link = at(1, 1);
    assert!(!static_link.dynamic);
    assert_eq!(static_link.link, external("https://static.example"));

    let dynamic_link = at(2, 1);
    assert!(dynamic_link.dynamic);
    assert_eq!(
        dynamic_link.link,
        external("https://formula.example"),
        "a formula link keeps its dynamic flag"
    );

    let both = at(3, 1);
    assert!(!both.dynamic, "a worksheet link takes precedence");
    assert_eq!(both.link, external("https://static-wins.example"));
}

/// An internal formula target (`#Sheet1!A5`) keeps its kind — the engine
/// strips the `#` — and stays dynamic.
#[test]
fn prepared_worksheet_preserves_internal_formula_link_kind() {
    let mut workbook = UserModel::new_empty("workbook", "en", "UTC", "en").unwrap();
    workbook
        .set_user_input(0, 2, 1, "=HYPERLINK(\"#Sheet1!A5\",\"go\")")
        .expect("formula write");
    workbook.evaluate();

    let links = prepared(&workbook).links;
    let link = links
        .iter()
        .find(|link| (link.row, link.column) == (2, 1))
        .expect("the formula link is reported");
    assert!(link.dynamic);
    assert_eq!(
        link.link,
        ic::Link::Internal {
            location: "Sheet1!A5".to_string(),
            tooltip: None,
        }
    );
}

/// A precedent edit changes the formula link's target while the displayed
/// label stays put, and an erroring formula drops the link entirely — the
/// engine rebuilds `Model::links` on every evaluation.
#[test]
fn precedent_edit_moves_the_link_target_and_an_error_drops_it() {
    let mut workbook = UserModel::new_empty("workbook", "en", "UTC", "en").unwrap();
    workbook
        .set_user_input(0, 1, 1, "https://one.example")
        .expect("precedent write");
    workbook
        .set_user_input(0, 3, 1, "=HYPERLINK(A1,\"label\")")
        .expect("formula write");
    workbook.evaluate();

    let target_at = |workbook: &UserModel<'_>, row, column| {
        prepared(workbook)
            .links
            .iter()
            .find(|link| (link.row, link.column) == (row, column))
            .map(|link| link.link.clone())
    };
    let dynamic = target_at(&workbook, 3, 1).expect("the formula link is reported");
    assert_eq!(dynamic, external("https://one.example"));

    // Move the precedent: the label is unchanged, so only the target moves.
    workbook
        .set_user_input(0, 1, 1, "https://two.example")
        .expect("precedent write");
    workbook.evaluate();
    assert_eq!(
        target_at(&workbook, 3, 1),
        Some(external("https://two.example"))
    );
    assert_eq!(
        workbook
            .get_formatted_cell_value(0, 3, 1)
            .expect("the label is readable"),
        "label"
    );

    workbook
        .set_user_input(0, 1, 1, "=1/0")
        .expect("precedent write");
    workbook.evaluate();
    assert!(
        target_at(&workbook, 3, 1).is_none(),
        "an erroring HYPERLINK attaches no link at the formula cell"
    );
}

/// The compiler reports the engine's merged list: a real `merge_cells` shows
/// up, and unmerging clears it.
#[test]
fn prepared_worksheet_reports_the_engine_merged_list() {
    let mut workbook = UserModel::new_empty("workbook", "en", "UTC", "en").unwrap();
    let area = Area {
        sheet: 0,
        row: 2,
        column: 2,
        width: 3,
        height: 2,
    };
    workbook.merge_cells(&area).expect("merge must succeed");

    let merges = prepared(&workbook).merges;
    assert_eq!(merges.len(), 1);
    assert_eq!(
        (
            merges[0].row,
            merges[0].column,
            merges[0].width,
            merges[0].height
        ),
        (2, 2, 3, 2)
    );

    workbook.unmerge_cells(&area).expect("unmerge must succeed");
    assert!(prepared(&workbook).merges.is_empty());
}

/// Both link kinds look like links: hyperlink color and an underline.
///
/// A static link carries that look in the cell style. A formula link does not,
/// so the text pass must supply it.
#[test]
fn linked_cells_paint_the_link_color_and_an_underline() {
    let mut workbook = UserModel::new_empty("links", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "static").unwrap();
    workbook
        .set_user_input(0, 2, 1, "=HYPERLINK(\"https://example.com\",\"formula\")")
        .unwrap();
    workbook.set_user_input(0, 3, 1, "plain").unwrap();
    workbook
        .set_cell_link(0, 1, 1, external("https://example.com"), None)
        .expect("link write");
    workbook.evaluate();

    let theme = CanvasTheme::light();
    let paint = |row: i32| -> (String, usize, usize) {
        let prepared = WorksheetCompiler::new()
            .prepare(
                WorksheetContext {
                    workbook: &workbook,
                    sheet: 0,
                    theme: &theme,
                },
                WorksheetViewport::aligned(CellCoord { row, col: 1 }, 172, 44),
                &Metrics,
            )
            .expect("cell preparation");
        let mut color = String::new();
        let mut texts = 0;
        let mut underlines = 0;
        for op in prepared.scene.passes[4].iter() {
            match op {
                Primitive::Text {
                    color: op_color, ..
                } => {
                    color = op_color.to_string();
                    texts += 1;
                }
                Primitive::TextLine { .. } => underlines += 1,
                _ => {}
            }
        }
        (color, texts, underlines)
    };

    let (static_color, static_texts, static_underlines) = paint(1);
    let (formula_color, formula_texts, formula_underlines) = paint(2);
    let (plain_color, plain_texts, plain_underlines) = paint(3);
    assert_eq!((static_texts, formula_texts, plain_texts), (1, 1, 1));
    assert_eq!(
        (static_underlines, formula_underlines, plain_underlines),
        (1, 1, 0)
    );
    assert_eq!(static_color, formula_color);
    assert_ne!(static_color, plain_color);
    assert_eq!(plain_color, theme.default_text_color.as_ref());
}

#[test]
fn pixel_offsets_shift_scrolling_slots_but_not_frozen_slots() {
    use iron_canvas_core::{Side, scene_geometry::GridRange};

    let mut workbook = UserModel::new_empty("offsets", "en", "UTC", "en").unwrap();
    workbook.set_rows_height(0, 1, 10, 20.0).unwrap();
    workbook.set_columns_width(0, 1, 10, 30.0).unwrap();
    workbook.set_frozen_rows_count(0, 1).unwrap();
    workbook.set_frozen_columns_count(0, 1).unwrap();
    let mut viewport = WorksheetViewport::aligned(CellCoord { row: 3, col: 3 }, 200, 120);
    viewport.scroll.offset_x = 7;
    viewport.scroll.offset_y = 5;
    let prepared = WorksheetCompiler::new()
        .prepare(
            WorksheetContext {
                workbook: &workbook,
                sheet: 0,
                theme: &CanvasTheme::light(),
            },
            viewport,
            &Metrics,
        )
        .unwrap();
    let origin = prepared.geometry.as_ref().unwrap().origin;
    let rect = |row, col| {
        prepared
            .cells()
            .find(|cell| cell.coordinate == CellCoord { row, col })
            .unwrap()
            .bounds
    };
    // Frozen slots do not move. Scrolling slots subtract both offsets.
    assert_eq!(
        rect(1, 1).top_left,
        Point {
            x: origin.x,
            y: origin.y
        }
    );
    assert_eq!(
        rect(3, 3).top_left,
        Point {
            x: origin.x + 30 - 7,
            y: origin.y + 20 - 5,
        }
    );
    let geometry = prepared.geometry.as_ref().unwrap();
    let fragment = geometry
        .fragments(GridRange {
            first: CellCoord { row: 3, col: 3 },
            last: CellCoord { row: 3, col: 3 },
        })
        .into_iter()
        .find(|fragment| fragment.range.first == CellCoord { row: 3, col: 3 })
        .unwrap();
    // The visible fragment clips at the scroll pane, not the cell start.
    assert_eq!(
        (fragment.rect.left(), fragment.rect.top()),
        (origin.x + 30, origin.y + 20)
    );
    assert!(!fragment.edges[Side::Left.index()]);
    assert!(!fragment.edges[Side::Top.index()]);
    assert!(fragment.edges[Side::Right.index()]);
    assert!(fragment.edges[Side::Bottom.index()]);
    assert_eq!(
        geometry.hit_test(Point {
            x: origin.x + 32,
            y: origin.y + 22,
        }),
        Some(iron_canvas_core::scene_geometry::GridHit::Cell(CellCoord {
            row: 3,
            col: 3,
        }))
    );
}

#[test]
fn invalid_scroll_origins_are_rejected_against_live_dimensions() {
    let mut workbook = UserModel::new_empty("origins", "en", "UTC", "en").unwrap();
    workbook.set_rows_hidden(0, 3, 3, true).unwrap();
    workbook.set_frozen_rows_count(0, 1).unwrap();
    workbook.set_frozen_columns_count(0, 1).unwrap();
    let compile = |viewport| {
        WorksheetCompiler::new().prepare(
            WorksheetContext {
                workbook: &workbook,
                sheet: 0,
                theme: &CanvasTheme::light(),
            },
            viewport,
            &Metrics,
        )
    };
    let aligned = WorksheetViewport::aligned(CellCoord { row: 2, col: 2 }, 200, 100);
    assert!(compile(aligned).is_ok());
    // The offset must stay inside the first cell.
    let mut outside = aligned;
    outside.scroll.offset_y = 25;
    assert!(compile(outside).is_err());
    // A hidden first cell cannot name a scrolling origin.
    let mut hidden = aligned;
    hidden.scroll.first_cell.row = 3;
    assert!(compile(hidden).is_err());
    // A frozen origin cannot carry a nonzero offset.
    let mut frozen = aligned;
    frozen.scroll.first_cell = CellCoord { row: 1, col: 1 };
    frozen.scroll.offset_x = 1;
    assert!(compile(frozen).is_err());
}
