//! Read only IronCalc worksheet compilation. No legacy model adapter is used.
mod blocks;
#[cfg(test)]
mod blocks_tests;
mod borders;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod cells_fill_tests;
#[cfg(test)]
mod cells_tests;
mod cf;
mod composition;
mod glyphs;
mod spill;
mod text;
pub(crate) use text::font_css;

pub use cf::{CfDataBarPaint, CfDecorationPaint, CfIconPaint, CfRatingPaint};

use crate::{LAST_COLUMN, LAST_ROW, merge_range};
pub use iron_canvas_core::scroll::ScrollPosition;
use iron_canvas_core::{CanvasTheme, CellCoord, PixelRect};
use iron_canvas_core::{
    painter::TextMetrics,
    scene::{GridScene, SceneBuilder},
    scene_geometry::{GridGeometry, GridRange},
};
use ironcalc_base::{
    UserModel,
    cf_types::ExtendedStyle,
    links::CellLinkView,
    types::{CellType, MergedCell, Worksheet},
};
use std::{collections::HashMap, fmt};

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

/// Drawing commands and query data for one render attempt.
/// Publish `data` after drawing succeeds. Drop `scene` after publication.
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedWorksheet {
    pub scene: GridScene,
    pub data: WorksheetQueryData,
    /// Cells whose style and text were read during this preparation.
    /// A cells block resolves each shared style once for its covered cells.
    pub extended_style_reads: usize,
}

/// Owned query data for one prepared viewport.
/// Derive cell placements from the geometry of the displayed frame.
#[derive(Debug, Clone, PartialEq)]
pub struct WorksheetQueryData {
    pub geometry: GridGeometry,
    pub frozen: FrozenAxes,
    pub merges: Vec<MergedCell>,
    pub links: Vec<CellLinkView>,
}

impl WorksheetQueryData {
    /// Count visible placements. Exclude extra text-spill and merge reads.
    pub fn cell_count(&self) -> usize {
        self.geometry
            .panes
            .iter()
            .map(|pane| pane.rows.len() * pane.columns.len())
            .sum()
    }

    /// Return placements in pane, row, and column order.
    /// Bounds include the full cell, even where the pane clips it.
    /// Exclude additional cells read for text spill and merge anchors.
    pub fn cells(&self) -> impl Iterator<Item = CellPlacement> + '_ {
        self.geometry.panes.iter().flat_map(|pane| {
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

    /// Range of the merged cell that contains `cell`, or the cell itself.
    pub fn logical_range(&self, cell: CellCoord) -> GridRange {
        self.merges
            .iter()
            .find(|merge| merge.contains(cell.row, cell.col))
            .copied()
            .map_or(
                GridRange {
                    first: cell,
                    last: cell,
                },
                merge_range,
            )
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
    CellsBlock,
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

    /// Measure the row-header strip width for a text backend.
    ///
    /// Compilation and file export use the same width. A shared width keeps
    /// the last exported column inside the page.
    pub fn row_header_width(metrics: &dyn TextMetrics) -> Option<i32> {
        composition::row_header_width(metrics)
    }

    /// Compose a complete worksheet viewport from current model data.
    pub fn prepare(
        &self,
        context: WorksheetContext<'_, '_>,
        viewport: WorksheetViewport,
        metrics: &dyn TextMetrics,
    ) -> Result<PreparedWorksheet, WorksheetCompileError> {
        composition::prepare(context, viewport, metrics)
    }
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
    blocks: blocks::Blocks,
    records: HashMap<CellCoord, CellRecord>,
    reads: usize,
    links: Vec<CellLinkView>,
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
            .map_err(|e| err(CellReadOperation::Links, e))?;
        Ok(Self {
            context,
            metrics,
            show_grid,
            blocks: blocks::Blocks::default(),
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
    /// Fetch one bounded block for each visible pane rectangle.
    ///
    /// A budget overflow keeps the direct-read path. A fetch or validation
    /// failure fails the attempt.
    fn prefetch_blocks(&mut self, geometry: &GridGeometry) -> Result<(), WorksheetCompileError> {
        let Some(rects) = blocks::plan(geometry) else {
            return Ok(());
        };
        match blocks::fetch(self.context.workbook, self.context.sheet, rects) {
            Ok(blocks) => {
                self.blocks = blocks;
                Ok(())
            }
            Err(error) => Err(self.error(error.cell, CellReadOperation::CellsBlock, error.message)),
        }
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

        // A block already holds the resolved style and, when the cell has
        // display text, its formatted value and type. Clone into the record so
        // no block borrow survives the update.
        let from_block = self.blocks.cell(cell).map(|entry| {
            (
                entry.style.clone(),
                entry.text.map(|text| (text.text.clone(), text.cell_type)),
            )
        });
        let record = match from_block {
            Some((extended, Some((value, cell_type)))) => {
                let kind = blocks::cell_type(cell_type).ok_or_else(|| {
                    self.error(
                        cell,
                        CellReadOperation::CellsBlock,
                        format!("unknown cell type {cell_type}"),
                    )
                })?;
                CellRecord {
                    extended,
                    kind,
                    value,
                    occupied: true,
                }
            }
            Some((extended, None)) => {
                // The block omits empty display text. A stored formula or a
                // hidden number still occupies the cell.
                let sheet = self.worksheet(cell)?;
                let stored = spill::occupied_kind_in(sheet, cell);
                let occupied = stored.is_some();
                CellRecord {
                    extended,
                    kind: stored.unwrap_or(CellType::Number),
                    value: String::new(),
                    occupied,
                }
            }
            None => {
                let style = self
                    .context
                    .workbook
                    .get_extended_cell_style(self.context.sheet, cell.row, cell.col)
                    .map_err(|e| {
                        self.error(cell, CellReadOperation::ExtendedStyle, format!("{e:?}"))
                    })?;
                let text = self
                    .context
                    .workbook
                    .get_formatted_cell_value(self.context.sheet, cell.row, cell.col)
                    .map_err(|e| self.error(cell, CellReadOperation::FormattedValue, e))?;
                let sheet = self.worksheet(cell)?;
                let stored = spill::occupied_kind_in(sheet, cell);
                let occupied = stored.is_some();
                CellRecord {
                    extended: style,
                    kind: stored.unwrap_or(CellType::Number),
                    value: text,
                    occupied,
                }
            }
        };
        self.records.insert(cell, record);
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
        if !placement.bounds.is_valid() {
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
                if fill.is_empty() {
                    &self.context.theme.cell_bg
                } else {
                    &fill
                },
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
