//! Check one-frame cell reads and their spreadsheet meaning.
//! Records last for one preparation only.
use super::*;
use crate::test_utils::Metrics;
use ironcalc_base::expressions::types::Area;

#[test]
fn cell_reads_distinguish_empty_display_text_from_empty_storage() {
    let mut model = UserModel::new_empty("cells", "en", "UTC", "en").unwrap();
    for (column, input) in ["text", "42", "=TRUE()", "=1/0", "=1+2", "=\"\"", "42"]
        .iter()
        .enumerate()
    {
        model
            .set_user_input(0, 2, column as i32 + 1, input)
            .unwrap();
    }
    for (column, key, value) in [(7, "num_fmt", ";;;"), (8, "font.b", "true")] {
        model
            .update_range_style(
                &Area {
                    sheet: 0,
                    row: 2,
                    column,
                    width: 1,
                    height: 1,
                },
                key,
                value,
            )
            .unwrap();
    }
    let theme = CanvasTheme::light();
    let metrics = Metrics::new(1.0);
    let mut attempt = Attempt::new(
        WorksheetContext {
            workbook: &model,
            sheet: SheetIndex::new(0),
            theme: &theme,
        },
        WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 100, 30),
        &metrics,
        HeaderLayout::Visible {
            measured_row_width: None,
        },
    )
    .unwrap();
    for column in 1..=9 {
        let coordinate = CellCoord {
            row: 2,
            col: column,
        };
        attempt.read(coordinate).unwrap();
        attempt.read(coordinate).unwrap();
        let cell = attempt.sources.view(coordinate).expect("view");
        assert_eq!(cell.stored_kind.is_some(), column <= 7);
        if column >= 6 {
            assert!(cell.display_text.is_empty());
        }
    }
    assert_eq!(attempt.reads, 9);
    for (column, kind) in [
        (1, CellType::Text),
        (2, CellType::Number),
        (3, CellType::LogicalValue),
        (4, CellType::ErrorValue),
    ] {
        assert_eq!(
            attempt
                .sources
                .view(CellCoord {
                    row: 2,
                    col: column
                })
                .expect("view")
                .stored_kind,
            Some(&kind)
        );
    }
}

#[test]
fn cell_reads_reject_invalid_coordinates_and_absent_sheets() {
    let model = UserModel::new_empty("errors", "en", "UTC", "en").unwrap();
    let theme = CanvasTheme::light();
    let metrics = Metrics::new(1.0);
    assert!(
        Attempt::new(
            WorksheetContext {
                workbook: &model,
                sheet: SheetIndex::new(u32::MAX),
                theme: &theme
            },
            WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 100, 30),
            &metrics,
            HeaderLayout::Visible {
                measured_row_width: None,
            },
        )
        .is_err()
    );
    let mut attempt = Attempt::new(
        WorksheetContext {
            workbook: &model,
            sheet: SheetIndex::new(0),
            theme: &theme,
        },
        WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 100, 30),
        &metrics,
        HeaderLayout::Visible {
            measured_row_width: None,
        },
    )
    .unwrap();
    for coordinate in [
        CellCoord { row: 0, col: 1 },
        CellCoord {
            row: LAST_ROW + 1,
            col: 1,
        },
        CellCoord {
            row: 1,
            col: LAST_COLUMN + 1,
        },
    ] {
        assert!(attempt.read(coordinate).is_err());
    }
    assert_eq!(attempt.reads, 0);
}

#[test]
fn cell_reads_keep_neighbour_borders_at_sheet_edges() {
    use ironcalc_base::types::{BorderItem, BorderStyle, Color};
    let mut model = UserModel::new_empty("borders", "en", "UTC", "en").unwrap();
    let mut style = model.get_cell_style(0, 1, 1).unwrap();
    style.border.right = Some(BorderItem {
        style: BorderStyle::Double,
        color: Color::Rgb("#123456".into()),
    });
    model.set_selected_cell(1, 1).unwrap();
    model.on_paste_styles(&[vec![style]]).unwrap();
    let theme = CanvasTheme::light();
    let metrics = Metrics::new(1.0);
    let mut attempt = Attempt::new(
        WorksheetContext {
            workbook: &model,
            sheet: SheetIndex::new(0),
            theme: &theme,
        },
        WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 100, 30),
        &metrics,
        HeaderLayout::Visible {
            measured_row_width: None,
        },
    )
    .unwrap();
    for coordinate in [
        CellCoord { row: 1, col: 2 },
        CellCoord {
            row: LAST_ROW,
            col: LAST_COLUMN,
        },
    ] {
        attempt.read(coordinate).unwrap();
    }
    let border = attempt
        .sources
        .view(CellCoord { row: 1, col: 2 })
        .expect("view")
        .extended
        .style
        .border
        .left
        .as_ref()
        .unwrap();
    assert_eq!(border.style, BorderStyle::Double);
    assert_eq!(border.color, Color::Rgb("#123456".into()));
}
