//! Bounded block planning, validation, and read equivalence.

use super::spill::WorksheetCells;
use super::*;
use crate::test_utils::Metrics;
use iron_canvas_core::scene_geometry::{AxisBand, AxisCell, GridGeometry, sample_bands};
use iron_canvas_core::{PixelRect, Point};
use ironcalc_base::{CellsBlock, expressions::types::Area};

fn band(indices: &[i32]) -> AxisBand {
    let cells: Vec<AxisCell> = indices
        .iter()
        .enumerate()
        .map(|(slot, &index)| AxisCell {
            index,
            start: slot as i32 * 10,
            extent: 10,
        })
        .collect();
    AxisBand {
        first_index: indices[0],
        last_index: indices[indices.len() - 1],
        start: 0,
        extent: cells.len() as i32 * 10,
        frozen: false,
        cells: cells.into(),
    }
}

fn geometry(rows: &[i32], columns: &[i32]) -> GridGeometry {
    GridGeometry::new(
        PixelRect {
            top_left: Point { x: 0, y: 0 },
            width: 400,
            height: 300,
        },
        Point { x: 0, y: 0 },
        vec![band(rows)],
        vec![band(columns)],
    )
}

fn attempt<'w, 'm>(
    workbook: &'w UserModel<'m>,
    theme: &'w CanvasTheme,
    metrics: &'w Metrics,
) -> Attempt<'w, 'm> {
    Attempt::new(
        WorksheetContext {
            workbook,
            sheet: SheetIndex::new(0),
            theme,
        },
        WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 100, 30),
        metrics,
        None,
    )
    .unwrap()
}

#[test]
fn plan_splits_hidden_gaps_into_consecutive_runs() {
    let geometry = geometry(&[1, 2, 4], &[1, 3]);
    let rects = blocks::Blocks::plan(&geometry).expect("block plan");
    assert_eq!(
        rects,
        vec![
            blocks::BlockRect {
                row: 1,
                column: 1,
                width: 1,
                height: 2,
            },
            blocks::BlockRect {
                row: 1,
                column: 3,
                width: 1,
                height: 2,
            },
            blocks::BlockRect {
                row: 4,
                column: 1,
                width: 1,
                height: 1,
            },
            blocks::BlockRect {
                row: 4,
                column: 3,
                width: 1,
                height: 1,
            },
        ]
    );
}

#[test]
fn plan_rejects_a_fragmented_viewport() {
    let rows: Vec<i32> = (0..300).map(|slot| slot * 2 + 1).collect();
    let geometry = geometry(&rows, &[1]);
    assert!(blocks::Blocks::plan(&geometry).is_none());
}

#[test]
fn validation_rejects_an_inconsistent_block() {
    let block = CellsBlock {
        row: 1,
        column: 1,
        width: 2,
        height: 1,
        styles: Vec::new(),
        style_indices: vec![0],
        texts: Vec::new(),
        fills: Vec::new(),
    };
    let rect = blocks::BlockRect {
        row: 1,
        column: 1,
        width: 2,
        height: 1,
    };
    assert!(rect.validate(&block).is_err());
}

#[test]
fn sampled_viewport_plan_fetches_from_the_engine() {
    let model = UserModel::new_empty("sampled", "en", "UTC", "en").unwrap();
    let rows = sample_bands(1, LAST_ROW, 0, 0, 200, 0, |index| {
        model.get_row_height(0, index)
    })
    .unwrap();
    let columns = sample_bands(1, LAST_COLUMN, 0, 0, 200, 0, |index| {
        model.get_column_width(0, index)
    })
    .unwrap();
    let geometry = GridGeometry::new(
        PixelRect {
            top_left: Point { x: 0, y: 0 },
            width: 200,
            height: 200,
        },
        Point { x: 0, y: 0 },
        rows,
        columns,
    );
    let rects = blocks::Blocks::plan(&geometry).expect("block plan");
    assert!(!rects.is_empty());
    let theme = CanvasTheme::light();
    let context = WorksheetContext {
        workbook: &model,
        sheet: SheetIndex::new(0),
        theme: &theme,
    };
    let blocks = context.fetch_blocks(rects).unwrap();
    let pane = &geometry.panes[0];
    let cell = CellCoord {
        row: pane.rows[0].index,
        col: pane.columns[0].index,
    };
    assert!(blocks.view(cell).is_some());
}

#[test]
fn block_reads_match_direct_engine_getters() {
    let mut model = UserModel::new_empty("blocks", "en", "UTC", "en").unwrap();
    model.set_user_input(0, 1, 1, "hello").unwrap();
    model.set_user_input(0, 1, 3, "7").unwrap();
    model.set_user_input(0, 2, 2, "42").unwrap();
    model.set_user_input(0, 3, 3, "=\"\"").unwrap();
    model
        .update_range_style(
            &Area {
                sheet: 0,
                row: 1,
                column: 1,
                width: 1,
                height: 1,
            },
            "font.b",
            "true",
        )
        .unwrap();
    model
        .update_range_style(
            &Area {
                sheet: 0,
                row: 2,
                column: 2,
                width: 1,
                height: 1,
            },
            "num_fmt",
            ";;;",
        )
        .unwrap();
    let theme = CanvasTheme::light();
    let metrics = Metrics::new(1.0);
    let mut attempt = attempt(&model, &theme, &metrics);
    attempt.sources.blocks = attempt
        .context
        .fetch_blocks(vec![blocks::BlockRect {
            row: 1,
            column: 1,
            width: 3,
            height: 3,
        }])
        .unwrap();
    let sheet = model.get_model().workbook.worksheet(0).unwrap();
    for row in 1..=3 {
        for column in 1..=3 {
            let cell = CellCoord { row, col: column };
            attempt.read(cell).unwrap();
            let view = attempt.sources.view(cell).expect("view");
            let expected = model.get_extended_cell_style(0, row, column).unwrap();
            assert_eq!(
                view.extended.style, expected.style,
                "style at ({row}, {column})"
            );
            assert_eq!(
                view.value,
                model.get_formatted_cell_value(0, row, column).unwrap(),
                "text at ({row}, {column})"
            );
            let stored = sheet.occupied_kind(cell);
            assert_eq!(
                view.occupied,
                stored.is_some(),
                "occupancy at ({row}, {column})"
            );
            let expected_kind = stored
                .as_ref()
                .map_or(CellKind::Number, CellKind::from_engine);
            assert_eq!(view.kind, expected_kind);
        }
    }
    assert!(attempt.sources.records.is_empty());
    assert_eq!(attempt.reads, 9);
}

#[test]
fn cells_outside_blocks_use_direct_reads() {
    let mut model = UserModel::new_empty("fallback", "en", "UTC", "en").unwrap();
    model.set_user_input(0, 2, 2, "outside").unwrap();
    let theme = CanvasTheme::light();
    let metrics = Metrics::new(1.0);
    let mut attempt = attempt(&model, &theme, &metrics);
    attempt.sources.blocks = attempt
        .context
        .fetch_blocks(vec![blocks::BlockRect {
            row: 1,
            column: 1,
            width: 1,
            height: 1,
        }])
        .unwrap();
    let cell = CellCoord { row: 2, col: 2 };
    assert!(attempt.sources.view(cell).is_none());
    attempt.read(cell).unwrap();
    let view = attempt.sources.view(cell).expect("view");
    assert_eq!(view.value, "outside");
    assert!(view.occupied);
    assert_eq!(view.kind, CellKind::Text);
    assert_eq!(attempt.sources.records.len(), 1);
    assert_eq!(attempt.reads, 1);
}
