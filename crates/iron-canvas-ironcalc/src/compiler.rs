//! Read only IronCalc worksheet compilation. No legacy model adapter is used.
mod borders;
#[cfg(test)]
#[path = "../tests/cells_block_evidence.rs"]
mod cells_block_evidence;
#[cfg(test)]
mod cells_block_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../tests/cells_fill_tests.rs"]
mod cells_fill_tests;
mod cf;
mod composition;
mod glyphs;
mod spill;
mod text;
pub(crate) use text::font_css;

pub use cf::{CfDataBarPaint, CfDecorationPaint, CfIconPaint, CfRatingPaint};
pub use composition::row_header_width;

use crate::axis_sizes::WorksheetAxes;
pub use iron_canvas_core::scroll::ScrollPosition;
use iron_canvas_core::{CanvasTheme, CellCoord, PixelRect};
use iron_canvas_core::{
    painter::{PaintColor, TextMetrics},
    scene::{GridScene, SceneBuilder},
    scene_geometry::GridGeometry,
};
use ironcalc_base::{
    UserModel,
    cf_types::ExtendedStyle,
    links::CellLinkView,
    types::{CellType, MergedCell, Worksheet},
};
use std::rc::Rc;
use std::{collections::HashMap, fmt};

// The pinned engine keeps these limits private. Keep the worksheet limits
// here, outside the generic core geometry.
const LAST_ROW: i32 = 1_048_576;
const LAST_COLUMN: i32 = 16_384;

/// Borrowed inputs for one worksheet compilation.
/// The host retains ownership of the workbook and theme.
/// `'a` covers these borrows. `'m` covers references inside the workbook.
#[derive(Clone, Copy)]
pub struct WorksheetContext<'a, 'm> {
    pub workbook: &'a UserModel<'m>,
    pub sheet: u32,
    pub theme: &'a CanvasTheme,
}

/// A cell and its full logical drawing rectangle. Multiple fragments can share
/// a coordinate; the compiler reads its engine content once per preparation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CellPlacement {
    pub coordinate: CellCoord,
    pub bounds: PixelRect,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorksheetViewport {
    pub scroll: ScrollPosition,
    pub width: i32,
    pub height: i32,
}

impl WorksheetViewport {
    /// Align the first visible cell with the pane corner.
    /// The host normalizes the cell against frozen and hidden dimensions
    /// before it submits the viewport.
    pub const fn aligned(first_cell: CellCoord, width: i32, height: i32) -> Self {
        Self {
            scroll: ScrollPosition::aligned(first_cell),
            width,
            height,
        }
    }
}

/// Frozen row and column counts of the compiled viewport. Query paths use
/// them instead of re-reading the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FrozenAxes {
    pub rows: i32,
    pub cols: i32,
}

/// Worksheet content and query data from [`WorksheetCompiler`].
/// Use [`Self::cell_count`] and [`Self::cells`] to inspect placements.
/// Viewports derive placements from [`Self::geometry`].
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedWorksheet {
    pub scene: GridScene,
    /// Number of leading scene passes that contain worksheet content. Later
    /// passes are host overlays.
    pub model_passes: usize,
    pub geometry: Option<Rc<GridGeometry>>,
    pub frozen: FrozenAxes,
    pub merges: Rc<[MergedCell]>,
    pub links: Rc<[CellLinkView]>,
    /// Calls to `get_extended_cell_style` during this preparation.
    pub extended_style_reads: usize,
}

/// Borrowed full-sheet axes and the identity they must match.
///
/// The scope sheet ID must equal the live worksheet ID. The index selects the
/// worksheet; it is not part of the axes identity.
#[derive(Debug, Clone, Copy)]
pub struct WorksheetAxesInput<'a> {
    pub axes: &'a WorksheetAxes,
    /// Workbook identity from the render request.
    pub workbook_id: u64,
    /// Content revision from the render request.
    pub revision: u64,
}

impl PreparedWorksheet {
    /// Count visible placements. Exclude extra text-spill and merge reads.
    pub fn cell_count(&self) -> usize {
        self.geometry
            .iter()
            .flat_map(|geometry| &geometry.panes)
            .map(|pane| pane.rows.len() * pane.columns.len())
            .sum()
    }

    /// Return placements in pane, row, and column order.
    /// Bounds include the full cell, even where the pane clips it.
    /// Exclude additional cells read for text spill and merge anchors.
    pub fn cells(&self) -> impl Iterator<Item = CellPlacement> + '_ {
        self.geometry
            .iter()
            .flat_map(|geometry| &geometry.panes)
            .flat_map(|pane| {
                pane.rows.iter().flat_map(move |row| {
                    pane.columns.iter().map(move |col| CellPlacement {
                        coordinate: CellCoord {
                            row: row.index,
                            col: col.index,
                        },
                        bounds: composition::cell_rect(row, col),
                    })
                })
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellReadOperation {
    Request,
    Sheet,
    Freeze,
    Merges,
    Links,
    RowHeight,
    ColumnWidth,
    ExtendedStyle,
    FormattedValue,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorksheetCompileError {
    pub sheet: u32,
    pub cell: CellCoord,
    pub operation: CellReadOperation,
    pub message: String,
}
impl fmt::Display for WorksheetCompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "failed to read {:?} for sheet {}, cell ({}, {}): {}",
            self.operation, self.sheet, self.cell.row, self.cell.col, self.message
        )
    }
}
impl std::error::Error for WorksheetCompileError {}

#[derive(Debug, Default, Clone, Copy)]
pub struct WorksheetCompiler;
impl WorksheetCompiler {
    pub const fn new() -> Self {
        Self
    }

    /// Compose a complete worksheet viewport from current model data.
    pub fn prepare(
        &self,
        context: WorksheetContext<'_, '_>,
        viewport: WorksheetViewport,
        metrics: &dyn TextMetrics,
    ) -> Result<PreparedWorksheet, WorksheetCompileError> {
        self.prepare_with_axes(context, viewport, metrics, None)
    }

    /// Prepare current content with optional checked worksheet axes.
    pub fn prepare_with_axes(
        &self,
        context: WorksheetContext<'_, '_>,
        viewport: WorksheetViewport,
        metrics: &dyn TextMetrics,
        axes: Option<WorksheetAxesInput<'_>>,
    ) -> Result<PreparedWorksheet, WorksheetCompileError> {
        composition::prepare(context, viewport, metrics, axes)
    }
}

fn valid_rect(rect: PixelRect) -> bool {
    rect.width >= 0
        && rect.height >= 0
        && rect.left().checked_add(rect.width).is_some()
        && rect.top().checked_add(rect.height).is_some()
}
fn new_passes() -> [SceneBuilder; 5] {
    std::array::from_fn(|_| SceneBuilder::default())
}
/// The engine reads one painted cell needs.
struct CellRecord {
    extended: ExtendedStyle,
    kind: CellType,
    value: String,
    occupied: bool,
}

/// Borrow current cell data without copying its style or text.
#[derive(Clone, Copy)]
struct CellView<'a> {
    extended: &'a ExtendedStyle,
    kind: &'a CellType,
    value: &'a str,
    occupied: bool,
}

impl CellRecord {
    fn view(&self) -> CellView<'_> {
        CellView {
            extended: &self.extended,
            kind: &self.kind,
            value: &self.value,
            occupied: self.occupied,
        }
    }
}

// Keep records only for this operation. Text spill and merge paint need cells
// that ordinary paint also reads. No record survives a completed preparation.
struct Attempt<'w, 'm> {
    context: WorksheetContext<'w, 'm>,
    metrics: &'w dyn TextMetrics,
    show_grid: bool,
    records: HashMap<CellCoord, CellRecord>,
    reads: usize,
    links: Rc<[CellLinkView]>,
    lines: Vec<iron_canvas_core::text_layout::TextLine>,
}
impl<'w, 'm> Attempt<'w, 'm> {
    fn new(
        context: WorksheetContext<'w, 'm>,
        metrics: &'w dyn TextMetrics,
    ) -> Result<Self, WorksheetCompileError> {
        let WorksheetContext {
            workbook, sheet, ..
        } = context;
        let err = |operation, message| WorksheetCompileError {
            sheet,
            cell: CellCoord { row: 1, col: 1 },
            operation,
            message,
        };
        let show_grid = workbook
            .get_show_grid_lines(sheet)
            .map_err(|e| err(CellReadOperation::Sheet, e))?;
        let links = workbook
            .get_links_list(sheet)
            .map_err(|e| err(CellReadOperation::Links, e))?
            .into();
        Ok(Self {
            context,
            metrics,
            show_grid,
            records: HashMap::new(),
            reads: 0,
            links,
            lines: Vec::new(),
        })
    }
    fn error(
        &self,
        cell: CellCoord,
        operation: CellReadOperation,
        message: String,
    ) -> WorksheetCompileError {
        WorksheetCompileError {
            sheet: self.context.sheet,
            cell,
            operation,
            message,
        }
    }

    /// Borrow the worksheet independently of the records for this operation.
    fn worksheet(&self, cell: CellCoord) -> Result<&'w Worksheet, WorksheetCompileError> {
        self.context
            .workbook
            .get_model()
            .workbook
            .worksheet(self.context.sheet)
            .map_err(|e| self.error(cell, CellReadOperation::Sheet, e))
    }
    fn read(&mut self, cell: CellCoord) -> Result<(), WorksheetCompileError> {
        if !(1..=LAST_ROW).contains(&cell.row) || !(1..=LAST_COLUMN).contains(&cell.col) {
            return Err(self.error(
                cell,
                CellReadOperation::Request,
                "invalid cell coordinate".into(),
            ));
        }
        if self.records.contains_key(&cell) {
            return Ok(());
        }
        self.reads += 1;
        let style = self
            .context
            .workbook
            .get_extended_cell_style(self.context.sheet, cell.row, cell.col)
            .map_err(|e| self.error(cell, CellReadOperation::ExtendedStyle, format!("{e:?}")))?;
        let text = self
            .context
            .workbook
            .get_formatted_cell_value(self.context.sheet, cell.row, cell.col)
            .map_err(|e| self.error(cell, CellReadOperation::FormattedValue, e))?;
        // Display text cannot identify empty cells: formulas and number formats
        // can hide occupied values. One stored-cell read gives kind and occupancy.
        // The individual getter defaults an empty cell to `Number`.
        let sheet = self.worksheet(cell)?;
        let stored = spill::occupied_kind_in(sheet, cell);
        let occupied = stored.is_some();
        let kind = stored.unwrap_or(CellType::Number);
        self.records.insert(
            cell,
            CellRecord {
                extended: style,
                kind,
                value: text,
                occupied,
            },
        );
        Ok(())
    }
    fn paint(
        &mut self,
        placement: CellPlacement,
        passes: &mut [SceneBuilder; 5],
        merged: bool,
        spill_clip: Option<PixelRect>,
        hide_left_grid: bool,
    ) -> Result<(), WorksheetCompileError> {
        if !valid_rect(placement.bounds) {
            return Err(self.error(
                placement.coordinate,
                CellReadOperation::Request,
                "invalid cell placement".into(),
            ));
        }
        self.read(placement.coordinate)?;
        let record = self.records[&placement.coordinate].view();
        let rect = placement.bounds;
        let style = &record.extended.style;
        let fill = self.context.workbook.resolve_color(&style.fill.color);
        // A merge covers earlier cell content. An ordinary empty fill leaves
        // the sheet background unchanged, including its transparency.
        if merged || !fill.is_empty() {
            passes[0].rect_fill(
                rect,
                PaintColor::Borrowed(if fill.is_empty() {
                    &self.context.theme.cell_bg
                } else {
                    &fill
                }),
            );
        }
        let cf = cf::CfDecorationPaint::resolve(record.extended, self.context.workbook);
        cf.paint(&mut passes[1], rect);
        if !merged {
            // The border pass and the grid pass are two slots of one array.
            let (grid_side, border_side) = passes.split_at_mut(3);
            borders::compile_borders(
                &mut border_side[0],
                &mut grid_side[2],
                self.context,
                &style.border,
                rect,
                borders::GridEdges {
                    top: self.show_grid && fill.is_empty(),
                    left: self.show_grid && fill.is_empty() && !hide_left_grid,
                },
            );
        }
        self.paint_text(placement, &mut passes[4], spill_clip, &cf);
        Ok(())
    }

    /// Emit text without cell backgrounds. Offscreen sources use this path
    /// because their backgrounds and query rectangles are outside the pane.
    fn paint_text(
        &mut self,
        placement: CellPlacement,
        out: &mut SceneBuilder,
        spill_clip: Option<PixelRect>,
        cf: &cf::CfDecorationPaint,
    ) {
        let record = self.records[&placement.coordinate].view();
        let rect = placement.bounds;
        if !cf.hides_value() {
            let link = self
                .links
                .binary_search_by_key(&(placement.coordinate.row, placement.coordinate.col), |l| {
                    (l.row, l.column)
                })
                .ok()
                .map(|index| &self.links[index]);
            text::compile_text(
                out,
                self.context,
                text::CellTextPaint {
                    record,
                    bounds: rect,
                    reserved_left: cf.reserved_left(rect),
                    spill_clip,
                    has_link: link.is_some(),
                },
                self.metrics,
                &mut self.lines,
            );
        }
    }
}
