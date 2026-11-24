//! Host intents derived only from the committed worksheet snapshot.
use crate::{CanvasSession, RenderBackend};
use iron_canvas_core::{
    CellCoord, PixelRect, Point,
    scene_geometry::{
        AxisBand, GridGeometry, GridHit, GridRange, GridResize, RangeFragment, RefZone,
    },
};
pub(crate) use iron_canvas_ironcalc::{LAST_COLUMN, LAST_ROW};
use iron_canvas_ironcalc::{
    MergeRange, SheetIndex, WorksheetViewport,
    autofit::{self, AutoFitError},
};
use ironcalc_base::{UserModel, links::CellLinkView, types::MergedCell};

/// Pointer tolerance around a formula reference edge or corner.
const REF_HANDLE_HIT_PAD_PX: i32 = 8;

/// Autofill-handle size in canvas pixels, applied on each side of the
/// selection's bottom-right corner.
pub const AUTOFILL_HANDLE_PX: i32 = 6;

#[derive(Debug, Clone, PartialEq)]
pub struct DisplayCell<'a> {
    pub physical: CellCoord,
    pub anchor: CellCoord,
    pub merged: Option<MergedCell>,
    pub fragment: RangeFragment,
    pub link: Option<&'a CellLinkView>,
}

/// A draggable formula reference under the pointer in the committed frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormulaRefHit {
    /// Index in the committed request's `formula_references` list.
    pub ref_idx: usize,
    pub zone: RefZone,
    /// Cell under the pointer. The host uses this to keep the drag offset.
    pub grab_cell: CellCoord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerAction {
    Select,
    ExtendSelection,
    ActivateLink,
}
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostIntent {
    Select {
        sheet: SheetIndex,
        anchor: CellCoord,
        range: GridRange,
        extend: bool,
    },
    ActivateLink {
        sheet: SheetIndex,
        link: CellLinkView,
    },
    ResizeRow {
        sheet: SheetIndex,
        row: i32,
        pixels: i32,
    },
    ResizeColumn {
        sheet: SheetIndex,
        column: i32,
        pixels: i32,
    },
}
impl<B: RenderBackend> CanvasSession<B> {
    pub fn hit_test(&self, point: Point) -> Option<GridHit> {
        self.committed_frame()?.worksheet.geometry.hit_test(point)
    }

    /// Resolve a draggable formula-reference overlay against the committed
    /// frame. Only indices in `draggable_ref_indices` can produce a hit.
    /// Other sheets, headers, and off-grid points do not produce a hit.
    pub fn formula_ref_hit_test(
        &self,
        point: Point,
        draggable_ref_indices: &[usize],
    ) -> Option<FormulaRefHit> {
        let frame = self.committed_frame()?;
        let geometry = &frame.worksheet.geometry;
        let GridHit::Cell(grab_cell) = geometry.hit_test(point)? else {
            return None;
        };
        for (ref_idx, reference) in frame.formula_references.iter().enumerate().rev() {
            if !draggable_ref_indices.contains(&ref_idx) || reference.sheet != frame.sheet {
                continue;
            }
            for fragment in geometry.fragments(reference.range).iter().rev() {
                if let Some(zone) = fragment.ref_zone(point, REF_HANDLE_HIT_PAD_PX) {
                    return Some(FormulaRefHit {
                        ref_idx,
                        zone,
                        grab_cell,
                    });
                }
            }
        }
        None
    }

    pub fn display_cell_at(&self, point: Point) -> Option<DisplayCell<'_>> {
        let worksheet = &self.committed_frame()?.worksheet;
        let geometry = &worksheet.geometry;
        let GridHit::Cell(physical) = geometry.hit_test(point)? else {
            return None;
        };
        let merged = worksheet
            .merges
            .iter()
            .find(|m| m.contains(physical.row, physical.col))
            .copied();
        let range = merged.map_or(
            GridRange {
                first: physical,
                last: physical,
            },
            |merge| merge.range(),
        );
        let fragment = geometry
            .fragments(range)
            .into_iter()
            .find(|f| f.rect.contains(point))?;
        Some(DisplayCell {
            physical,
            anchor: range.first,
            merged,
            fragment,
            link: worksheet
                .links
                .iter()
                .find(|l| l.row == range.first.row && l.column == range.first.col),
        })
    }
    /// Visible pieces of a range, clipped to each pane. Use [`cell_rect`] for
    /// an editor's full text box and these fragments to clip its surface.
    /// An empty result hides the editor surface.
    ///
    /// [`cell_rect`]: Self::cell_rect
    pub fn visible_fragments(&self, range: GridRange) -> Vec<RangeFragment> {
        self.committed_frame()
            .map(|f| &f.worksheet.geometry)
            .map_or_else(Vec::new, |g| g.fragments(range))
    }
    pub fn link_at(&self, point: Point) -> Option<&CellLinkView> {
        self.display_cell_at(point)?.link
    }
    /// Slot rectangle of one cell from the committed frame, before viewport
    /// clipping. `None` before the first commit or outside the sampled panes.
    pub fn cell_rect(&self, row: i32, col: i32) -> Option<PixelRect> {
        self.committed_geometry()?.cell_rect(row, col)
    }
    /// Canvas-space rect of the scrollable pane, or `None` before the first
    /// commit. A frozen band that consumes an axis collapses that extent to 0.
    pub fn scroll_pane_rect(&self) -> Option<PixelRect> {
        Some(self.committed_geometry()?.scroll_pane_rect())
    }
    /// Bottom-right autofill-handle corner for `range`'s last cell, before
    /// viewport clipping. The host suppresses it at the model's last row/column.
    pub fn autofill_handle(&self, range: GridRange) -> Option<Point> {
        self.committed_geometry()?.autofill_handle(range)
    }
    /// Visible autofill handle in the pane that owns its anchor.
    /// Use this rectangle for pointer hit tests.
    pub fn autofill_handle_rect(&self, range: GridRange) -> Option<PixelRect> {
        self.committed_geometry()?
            .autofill_handle_rect(range, AUTOFILL_HANDLE_PX)
    }
    /// Header edge within `tolerance` of `point` from the committed frame.
    pub fn resize_target(&self, point: Point, tolerance: i32) -> Option<GridResize> {
        self.committed_geometry()?.resize_target(point, tolerance)
    }
    /// The viewport of the last committed request, after a successful commit.
    pub fn committed_viewport(&self) -> Option<WorksheetViewport> {
        self.committed_frame().map(|committed| committed.viewport)
    }
    /// The `(row, column)` origin the committed frame actually scrolled to,
    /// after freeze clamping. Falls back to the requested viewport on an axis
    /// with no scrolling band (a frozen band that consumed the extent).
    pub fn scroll_origin(&self) -> Option<CellCoord> {
        let requested = self.committed_frame()?.viewport.scroll.first_cell;
        let geometry = self.committed_geometry();
        let row = geometry
            .and_then(|g| g.row_bands.iter().find(|b| !b.frozen))
            .map_or(requested.row, |b| b.first_index);
        let col = geometry
            .and_then(|g| g.column_bands.iter().find(|b| !b.frozen))
            .map_or(requested.col, |b| b.first_index);
        Some(CellCoord { row, col })
    }
    /// Return a cell-aligned origin that reveals the target in the committed pane.
    /// Apply the result with both pixel offsets set to zero. The result can
    /// name the current first cell if its leading edge is clipped.
    /// Return `None` when no scroll is needed or no origin can be calculated.
    pub fn scroll_to_show(
        &self,
        workbook: &UserModel<'_>,
        row: i32,
        column: i32,
    ) -> Option<(i32, i32)> {
        let frame = self.committed_frame()?;
        let sheet = self.live_committed_sheet(workbook)?;
        let geometry = &frame.worksheet.geometry;
        let frozen = frame.worksheet.frozen;
        let origin = self.scroll_origin()?;
        let height = |id| {
            workbook
                .get_row_height(sheet.get(), id)
                .ok()
                .map(|h| h.round() as i32)
        };
        let width = |id| {
            workbook
                .get_column_width(sheet.get(), id)
                .ok()
                .map(|w| w.round() as i32)
        };
        let (top, scroll_y) =
            aligned_origin_showing(row, origin.row, frozen.rows, &geometry.row_bands, height)?;
        let (left, scroll_x) = aligned_origin_showing(
            column,
            origin.col,
            frozen.cols,
            &geometry.column_bands,
            width,
        )?;
        (scroll_y || scroll_x).then_some((top, left))
    }
    /// Widest formatted value across `col` over `[first_row, last_row]`, plus
    /// padding, measured with the committed backend's text metrics.
    /// Pass the workbook that produced the committed frame.
    pub fn fit_column_width(
        &self,
        workbook: &UserModel<'_>,
        col: i32,
        first_row: i32,
        last_row: i32,
    ) -> Result<Option<f64>, AutoFitError> {
        let sheet = self
            .live_committed_sheet(workbook)
            .ok_or(AutoFitError::Sheet)?;
        autofit::fit_width(
            workbook,
            self.backend().metrics(),
            sheet,
            col,
            first_row,
            last_row,
        )
    }
    /// Tallest wrapped text block across `row` over `[first_col, last_col]`,
    /// plus padding, measured with the committed backend's text metrics.
    /// Pass the workbook that produced the committed frame.
    pub fn fit_row_height(
        &self,
        workbook: &UserModel<'_>,
        row: i32,
        first_col: i32,
        last_col: i32,
    ) -> Result<Option<f64>, AutoFitError> {
        let sheet = self
            .live_committed_sheet(workbook)
            .ok_or(AutoFitError::Sheet)?;
        autofit::fit_height(
            workbook,
            self.backend().metrics(),
            sheet,
            row,
            first_col,
            last_col,
        )
    }
    fn live_committed_sheet(&self, workbook: &UserModel<'_>) -> Option<SheetIndex> {
        let frame = self.committed_frame()?;
        let workbook = &workbook.get_model().workbook;
        // The saved index is sufficient while it still holds the same sheet.
        if workbook
            .worksheets
            .get(frame.sheet.get() as usize)
            .is_some_and(|worksheet| worksheet.sheet_id == frame.sheet_id.get())
        {
            return Some(frame.sheet);
        }
        frame.sheet_id.index_in(workbook)
    }
    fn committed_geometry(&self) -> Option<&GridGeometry> {
        Some(&self.committed_frame()?.worksheet.geometry)
    }
    /// Return an intent. The host decides whether and how to apply it.
    pub fn pointer_intent(&self, point: Point, action: PointerAction) -> Option<HostIntent> {
        let frame = self.committed_frame()?;
        if action == PointerAction::ActivateLink {
            return Some(HostIntent::ActivateLink {
                sheet: frame.sheet,
                link: self.link_at(point)?.clone(),
            });
        }
        let (anchor, range) = match self.hit_test(point)? {
            GridHit::Cell(_) => {
                let cell = self.display_cell_at(point)?;
                (
                    cell.anchor,
                    cell.merged.map_or(
                        GridRange {
                            first: cell.anchor,
                            last: cell.anchor,
                        },
                        |merge| merge.range(),
                    ),
                )
            }
            GridHit::RowHeader(row) => {
                let first = CellCoord { row, col: 1 };
                (
                    first,
                    GridRange {
                        first,
                        last: CellCoord {
                            row,
                            col: LAST_COLUMN,
                        },
                    },
                )
            }
            GridHit::ColumnHeader(col) => {
                let first = CellCoord { row: 1, col };
                (
                    first,
                    GridRange {
                        first,
                        last: CellCoord { row: LAST_ROW, col },
                    },
                )
            }
            GridHit::Corner => {
                let first = CellCoord { row: 1, col: 1 };
                (
                    first,
                    GridRange {
                        first,
                        last: CellCoord {
                            row: LAST_ROW,
                            col: LAST_COLUMN,
                        },
                    },
                )
            }
        };
        Some(HostIntent::Select {
            sheet: frame.sheet,
            anchor,
            range,
            extend: action == PointerAction::ExtendSelection,
        })
    }
    /// Build an intent for the exact header divider at `point`.
    /// For a tolerance-based drag, retain the target from `resize_target`.
    pub fn resize_intent(&self, point: Point, pixels: i32) -> Option<HostIntent> {
        if pixels < 0 {
            return None;
        }
        let sheet = self.committed_frame()?.sheet;
        match self.resize_target(point, 0)? {
            GridResize::Row(row) => Some(HostIntent::ResizeRow { sheet, row, pixels }),
            GridResize::Column(column) => Some(HostIntent::ResizeColumn {
                sheet,
                column,
                pixels,
            }),
        }
    }
}
/// Return an aligned origin and whether the target needs a scroll on this axis.
fn aligned_origin_showing(
    target: i32,
    current: i32,
    frozen: i32,
    bands: &[AxisBand],
    mut measure: impl FnMut(i32) -> Option<i32>,
) -> Option<(i32, bool)> {
    let Some(band) = bands.iter().find(|band| !band.frozen) else {
        return Some((current, false));
    };
    if target <= frozen {
        return Some((current, false));
    }
    if target < current {
        return Some((target, true));
    }
    let slot = band.cells.iter().find(|cell| cell.index == target);
    let clips_start = slot.is_some_and(|cell| cell.start < band.start);
    let fully_visible = slot.is_some_and(|cell| {
        cell.start >= band.start && cell.start + cell.extent <= band.start + band.extent
    });

    // Find an aligned origin even when this axis already shows the target.
    // Moving on the other axis clears both offsets and can hide a trailing cell.
    let mut smallest = target;
    let mut run = measure(target)?;
    while smallest > frozen + 1 {
        let previous = measure(smallest - 1)?;
        if i64::from(run) + i64::from(previous) > i64::from(band.extent) {
            break;
        }
        smallest -= 1;
        run += previous;
    }
    let aligned = current.max(smallest);
    Some((
        aligned,
        clips_start || (!fully_visible && aligned != current),
    ))
}
