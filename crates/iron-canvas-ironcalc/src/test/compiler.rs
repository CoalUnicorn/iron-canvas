use crate::test_utils::{
    Metrics, external_link, prepare, prepare_with, try_prepare, try_prepare_with, viewport,
};
use crate::{
    CellPlacement, HeaderLayout, PreparedWorksheet, SheetIndex, WorksheetCompiler, WorksheetContext,
};
use iron_canvas_core::{
    CanvasTheme, CellCoord, PixelRect, Point, Side, scene::Primitive, scene_geometry::GridRange,
};
use ironcalc_base::expressions::types::Area;
use ironcalc_base::{
    UserModel,
    types::{BorderItem, BorderStyle, Color, Link},
};

/// Compile a viewport tall enough for the metadata cases.
fn prepared(workbook: &UserModel<'_>) -> PreparedWorksheet {
    prepare(workbook, viewport(1, 1, 400, 200), &Metrics::new(8.0))
}

#[test]
fn negative_header_width_uses_the_default_for_rendering_and_scrolling() {
    let workbook = UserModel::new_empty("headers", "en", "UTC", "en").unwrap();
    let sheet = SheetIndex::new(0);
    let viewport = viewport(1, 1, 200, 80);
    let fallback =
        WorksheetCompiler::scrollable_pane(&workbook, sheet, viewport.width, viewport.height, None)
            .unwrap();

    for width in [-1, i32::MIN] {
        let headers = HeaderLayout::Visible {
            measured_row_width: Some(width),
        };
        let pane = WorksheetCompiler::scrollable_pane_with_headers(
            &workbook,
            sheet,
            viewport.width,
            viewport.height,
            headers,
        )
        .unwrap();
        assert_eq!(pane, fallback);

        let prepared = WorksheetCompiler::new()
            .prepare_with_headers(
                WorksheetContext {
                    workbook: &workbook,
                    sheet,
                    theme: &CanvasTheme::light(),
                },
                viewport,
                &Metrics::new(8.0),
                headers,
            )
            .unwrap();
        assert_eq!(
            prepared.data.geometry.scroll_pane_rect().width,
            fallback.width
        );
    }
}

#[test]
fn preparation_keeps_metadata_that_reaches_the_viewport() {
    let mut workbook = UserModel::new_empty("workbook", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "visible").unwrap();
    workbook
        .set_cell_link(0, 2, 2, external_link("https://visible.example"), None)
        .unwrap();
    workbook
        .merge_cells(&Area {
            sheet: 0,
            row: 4,
            column: 2,
            width: 2,
            height: 2,
        })
        .unwrap();
    // Metadata outside the viewport is not kept.
    workbook
        .set_cell_link(0, 100, 1, external_link("https://offscreen.example"), None)
        .unwrap();
    // A visible row cannot paint a link beyond the spill search span.
    workbook
        .set_cell_link(0, 2, 100, external_link("https://far.example"), None)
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
    assert_eq!(frame.data.links.len(), 1);
    assert_eq!(
        (frame.data.links[0].row, frame.data.links[0].column),
        (2, 2)
    );
    assert_eq!(frame.data.merges.len(), 1);
    assert_eq!(
        (frame.data.merges[0].row, frame.data.merges[0].column),
        (4, 2)
    );
}

#[test]
fn variable_sizes_and_hidden_cells_shape_the_visible_geometry() {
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
    let direct = prepare(&workbook, viewport(1, 1, 700, 400), &Metrics::new(8.0));
    let cells: Vec<_> = direct.data.cells().collect();
    assert!(!cells.is_empty());
    for cell in &cells {
        assert!(!(5..=7).contains(&cell.coordinate.row));
        assert_ne!(cell.coordinate.col, 3);
        assert_eq!(
            cell.bounds.height,
            workbook
                .get_row_height(0, cell.coordinate.row)
                .unwrap()
                .round() as i32
        );
        assert_eq!(
            cell.bounds.width,
            workbook
                .get_column_width(0, cell.coordinate.col)
                .unwrap()
                .round() as i32
        );
    }
    let after_hidden_rows = cells
        .iter()
        .find(|cell| cell.coordinate == CellCoord { row: 8, col: 4 })
        .unwrap();
    // Row 1 is taller after `set_user_input` auto-fits it. Hidden rows 5-7
    // contribute zero extent. Derive the offset from the current getters.
    let visible_rows: i32 = (1..=4)
        .map(|row| workbook.get_row_height(0, row).unwrap().round() as i32)
        .sum();
    assert_eq!(
        after_hidden_rows.bounds.top_left,
        Point {
            x: direct.data.geometry.origin.x + 21 + 22,
            y: direct.data.geometry.origin.y + visible_rows,
        }
    );
    assert_eq!(direct.data.merges.len(), 1);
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
    let prepared = prepare(&workbook, viewport(5, 5, 180, 82), &Metrics::new(8.0));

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
    assert_eq!(prepared.data.cell_count(), expected.len());
    assert_eq!(prepared.data.cells().collect::<Vec<_>>(), expected);

    let cloned = prepared.clone();
    drop(prepared);
    assert_eq!(cloned.data.cells().collect::<Vec<_>>(), expected);
}

#[test]
fn empty_viewports_have_no_placements() {
    let workbook = UserModel::new_empty("workbook", "en", "UTC", "en").unwrap();
    for (width, height) in [(0, 0), (0, 100), (100, 0), (48, 100), (100, 24)] {
        let prepared = prepare(&workbook, viewport(1, 1, width, height), &Metrics::new(8.0));
        assert_eq!(prepared.data.cell_count(), 0);
        assert_eq!(prepared.data.cells().next(), None);
    }
}

#[test]
fn compiler_reads_visible_cells_without_changing_workbook_or_view() {
    let mut workbook = UserModel::new_empty("workbook", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "42").unwrap();
    workbook.set_rows_height(0, 1, 1, 30.0).unwrap();
    workbook.set_columns_width(0, 1, 1, 100.0).unwrap();
    let before = workbook.to_bytes();
    let frame = prepare(&workbook, viewport(1, 1, 172, 54), &Metrics::new(8.0));
    assert_eq!(frame.extended_style_reads, 1);
    assert_eq!(frame.data.cell_count(), 1);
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
    let prepared = prepare_with(
        &workbook,
        SheetIndex::new(0),
        &theme,
        viewport(1, 1, 500, 44),
        &Metrics::new(8.0),
    );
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
        try_prepare_with(
            &workbook,
            SheetIndex::new(u32::MAX),
            &CanvasTheme::light(),
            viewport(1, 1, 0, 0),
            &Metrics::new(8.0),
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
            try_prepare(
                &workbook,
                viewport(coordinate.row, coordinate.col, 172, 54),
                &Metrics::new(8.0),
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
    let result = prepare(&workbook, viewport(1, 1, 100, 30), &Metrics::new(8.0));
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
        .set_cell_link(0, 1, 1, external_link("https://static.example"), None)
        .expect("static link write");
    workbook
        .set_user_input(0, 2, 1, "=HYPERLINK(\"https://formula.example\",\"x\")")
        .expect("formula write");
    workbook
        .set_user_input(0, 3, 1, "=HYPERLINK(\"https://dynamic.example\",\"y\")")
        .expect("formula write");
    workbook.evaluate();
    workbook
        .set_cell_link(0, 3, 1, external_link("https://static-wins.example"), None)
        .expect("static link write");
    workbook.evaluate();

    let links = prepared(&workbook).data.links;
    let at = |row, column| {
        links
            .iter()
            .find(|link| link.row == row && link.column == column)
            .unwrap_or_else(|| panic!("no link at ({row}, {column})"))
    };

    let static_link = at(1, 1);
    assert!(!static_link.dynamic);
    assert_eq!(static_link.link, external_link("https://static.example"));

    let dynamic_link = at(2, 1);
    assert!(dynamic_link.dynamic);
    assert_eq!(
        dynamic_link.link,
        external_link("https://formula.example"),
        "a formula link keeps its dynamic flag"
    );

    let both = at(3, 1);
    assert!(!both.dynamic, "a worksheet link takes precedence");
    assert_eq!(both.link, external_link("https://static-wins.example"));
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

    let links = prepared(&workbook).data.links;
    let link = links
        .iter()
        .find(|link| (link.row, link.column) == (2, 1))
        .expect("the formula link is reported");
    assert!(link.dynamic);
    assert_eq!(
        link.link,
        Link::Internal {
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
            .data
            .links
            .iter()
            .find(|link| (link.row, link.column) == (row, column))
            .map(|link| link.link.clone())
    };
    let dynamic = target_at(&workbook, 3, 1).expect("the formula link is reported");
    assert_eq!(dynamic, external_link("https://one.example"));

    // Move the precedent: the label is unchanged, so only the target moves.
    workbook
        .set_user_input(0, 1, 1, "https://two.example")
        .expect("precedent write");
    workbook.evaluate();
    assert_eq!(
        target_at(&workbook, 3, 1),
        Some(external_link("https://two.example"))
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

    let merges = prepared(&workbook).data.merges;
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
    assert!(prepared(&workbook).data.merges.is_empty());
}

#[test]
fn merged_cell_paints_perimeter_strokes_and_missing_edge_gridlines_in_order() {
    let mut workbook = UserModel::new_empty("merge borders", "en", "UTC", "en").unwrap();
    let edge = Some(BorderItem {
        style: BorderStyle::Thin,
        color: Color::Rgb("#123456".into()),
    });
    let mut anchor = workbook.get_cell_style(0, 2, 2).unwrap();
    anchor.border.left = edge.clone();
    anchor.border.bottom = edge;
    workbook.set_selected_cell(2, 2).unwrap();
    workbook.on_paste_styles(&[vec![anchor]]).unwrap();
    // IronCalc puts the anchor's borders on the merge perimeter.
    workbook
        .merge_cells(&Area {
            sheet: 0,
            row: 2,
            column: 2,
            width: 3,
            height: 3,
        })
        .unwrap();

    let frame = prepared(&workbook);
    let passes = &frame.scene.passes;
    let lines = |pass: usize| {
        passes[pass]
            .iter()
            .filter_map(|op| match op {
                Primitive::Line { line, .. } => Some(*line),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let line = |row, col, side: Side| side.line(frame.data.geometry.cell_rect(row, col).unwrap());
    assert_eq!(
        lines(passes.len() - 2),
        [
            line(2, 2, Side::Left),
            line(3, 2, Side::Left),
            line(4, 2, Side::Left),
            line(4, 2, Side::Bottom),
            line(4, 3, Side::Bottom),
            line(4, 4, Side::Bottom),
        ]
    );
    assert_eq!(
        lines(passes.len() - 3),
        [
            line(2, 2, Side::Top),
            line(2, 3, Side::Top),
            line(2, 4, Side::Right),
            line(2, 4, Side::Top),
            line(3, 4, Side::Right),
            line(4, 4, Side::Right),
        ]
    );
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
        .set_cell_link(0, 1, 1, external_link("https://example.com"), None)
        .expect("link write");
    workbook.evaluate();

    let theme = CanvasTheme::light();
    let paint = |row: i32| -> (String, usize, usize) {
        let prepared = prepare(&workbook, viewport(row, 1, 172, 44), &Metrics::new(8.0));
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
    let mut vp = viewport(3, 3, 200, 120);
    vp.scroll.offset_x = 7;
    vp.scroll.offset_y = 5;
    let prepared = prepare(&workbook, vp, &Metrics::new(8.0));
    let origin = prepared.data.geometry.origin;
    let rect = |row, col| {
        prepared
            .data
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
    let geometry = &prepared.data.geometry;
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
    let compile = |viewport| try_prepare(&workbook, viewport, &Metrics::new(8.0));
    let aligned = viewport(2, 2, 200, 100);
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

#[test]
fn query_data_resolves_merged_and_plain_logical_ranges() {
    let mut workbook = UserModel::new_empty("logical", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "merged").unwrap();
    workbook
        .merge_cells(&Area {
            sheet: 0,
            row: 1,
            column: 1,
            width: 2,
            height: 2,
        })
        .unwrap();
    let prepared = prepared(&workbook);
    let merged = GridRange {
        first: CellCoord { row: 1, col: 1 },
        last: CellCoord { row: 2, col: 2 },
    };
    assert_eq!(
        prepared.data.logical_range(CellCoord { row: 1, col: 1 }),
        merged
    );
    assert_eq!(
        prepared.data.logical_range(CellCoord { row: 2, col: 2 }),
        merged
    );
    assert_eq!(
        prepared.data.logical_range(CellCoord { row: 4, col: 4 }),
        GridRange {
            first: CellCoord { row: 4, col: 4 },
            last: CellCoord { row: 4, col: 4 },
        }
    );
}
