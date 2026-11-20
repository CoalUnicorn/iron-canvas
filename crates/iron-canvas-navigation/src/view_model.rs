//! Read the worksheet data that navigation uses for its view.

use crate::{GridError, SheetId, SheetIndex};
use iron_canvas_core::{CellCoord, scene_geometry::GridRange};
use iron_canvas_ironcalc::WorksheetAxes;
use ironcalc_base::{UserModel, types::Worksheet};

pub(crate) trait ViewModelExt {
    fn selected_worksheet(&self) -> Result<&Worksheet, GridError>;
    fn selected_sheet_id(&self) -> Result<SheetId, GridError>;
    fn view_origin(&self) -> CellCoord;

    /// Return the live sheet index so reveal can use the same worksheet.
    fn worksheet_axes(&self, sheet_id: SheetId) -> Result<(SheetIndex, WorksheetAxes), GridError>;

    fn cell_or_merge_range(
        &self,
        sheet: SheetIndex,
        cell: CellCoord,
    ) -> Result<GridRange, GridError>;
}

impl ViewModelExt for UserModel<'_> {
    fn selected_worksheet(&self) -> Result<&Worksheet, GridError> {
        self.get_model()
            .workbook
            .worksheet(self.get_selected_sheet())
            .map_err(GridError::Engine)
    }

    fn selected_sheet_id(&self) -> Result<SheetId, GridError> {
        Ok(SheetId::new(self.selected_worksheet()?.sheet_id))
    }

    fn view_origin(&self) -> CellCoord {
        let view = self.get_selected_view();
        CellCoord {
            row: view.top_row,
            col: view.left_column,
        }
    }

    fn worksheet_axes(&self, sheet_id: SheetId) -> Result<(SheetIndex, WorksheetAxes), GridError> {
        let sheet = self
            .get_model()
            .workbook
            .worksheets
            .iter()
            .position(|worksheet| worksheet.sheet_id == sheet_id.get())
            .and_then(|index| u32::try_from(index).ok())
            .map(SheetIndex::new)
            .ok_or(GridError::IdentityMismatch)?;
        let axes = WorksheetAxes::from_model(self, sheet)
            .map_err(|error| GridError::Engine(error.to_string()))?;
        Ok((sheet, axes))
    }

    fn cell_or_merge_range(
        &self,
        sheet: SheetIndex,
        cell: CellCoord,
    ) -> Result<GridRange, GridError> {
        let worksheet = self
            .get_model()
            .workbook
            .worksheet(sheet.get())
            .map_err(GridError::Engine)?;
        let Some(merge) = worksheet.merged_cell_containing(cell.row, cell.col) else {
            return Ok(GridRange {
                first: cell,
                last: cell,
            });
        };
        Ok(GridRange {
            first: CellCoord {
                row: merge.row,
                col: merge.column,
            },
            last: CellCoord {
                row: merge.last_row(),
                col: merge.last_column(),
            },
        })
    }
}
