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

use crate::{LAST_COLUMN, LAST_ROW, SheetIndex, merge_range};
pub use iron_canvas_core::scroll::ScrollPosition;
use iron_canvas_core::{CanvasTheme, CellCoord, PixelRect};
use iron_canvas_core::{
    painter::TextMetrics,
    scene::{GridScene, Primitive, SceneBuilder},
    scene_geometry::{GridGeometry, GridRange},
    text_layout::TextLine,
};
use ironcalc_base::{
    UserModel,
    cf_types::ExtendedStyle,
    links::CellLinkView,
    types::{CellType, Color, MergedCell, Worksheet},
};
use std::{collections::HashMap, fmt, rc::Rc};

/// Borrowed inputs for one worksheet compilation.
/// The host retains ownership of the workbook and theme.
/// `'a` covers these borrows. `'m` covers references inside the workbook.
#[derive(Clone, Copy)]
pub struct WorksheetContext<'a, 'm> {
    pub workbook: &'a UserModel<'m>,
    pub sheet: SheetIndex,
    pub theme: &'a CanvasTheme,
}

impl<'a, 'm> WorksheetContext<'a, 'm> {
    /// Borrow the worksheet that this context names.
    pub(crate) fn worksheet(&self) -> Result<&'a Worksheet, String> {
        self.workbook
            .get_model()
            .workbook
            .worksheet(self.sheet.get())
    }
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
/// Metadata covers the viewport: `merges` holds each merge that reaches it,
/// and `links` holds each link that can paint in it. Offscreen records are
/// not kept.
#[derive(Debug, Clone, PartialEq)]
pub struct WorksheetQueryData {
    pub geometry: GridGeometry,
    pub frozen: FrozenAxes,
    /// Merges that intersect the viewport. An anchor can be offscreen.
    pub merges: Vec<MergedCell>,
    /// Links on visible cells, reachable spill sources, and merge anchors.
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
    pub sheet: SheetIndex,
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
        Attempt::prepare(context, viewport, metrics)
    }

    /// Compose with a row-header width measured by [`Self::row_header_width`].
    ///
    /// Use this when one text backend prepares many frames. It avoids a
    /// repeat of the fixed-label measurement. `None` keeps the minimum width.
    pub fn prepare_with_header_width(
        &self,
        context: WorksheetContext<'_, '_>,
        viewport: WorksheetViewport,
        metrics: &dyn TextMetrics,
        measured_header_width: Option<i32>,
    ) -> Result<PreparedWorksheet, WorksheetCompileError> {
        Attempt::prepare_with_header_width(context, viewport, metrics, measured_header_width)
    }
}

/// The five drawing passes of one frame, in paint order.
///
/// Each pass paints over the earlier passes. The field order matches the
/// output order, so no numeric index reaches a call site.
#[derive(Default)]
struct ScenePasses {
    fill: SceneBuilder,
    cf: SceneBuilder,
    grid: SceneBuilder,
    border: SceneBuilder,
    text: SceneBuilder,
}

impl ScenePasses {
    /// Reserve space for the passes that scale with the cell count.
    fn with_capacity(cells: usize, clips: usize) -> Self {
        Self {
            grid: SceneBuilder::with_capacity(cells * 2 + clips),
            text: SceneBuilder::with_capacity(cells * 3 + clips),
            ..Self::default()
        }
    }

    /// Open one pane clip in every pass.
    fn push_clip(&mut self, clip: PixelRect) {
        self.fill.push_clip(clip);
        self.cf.push_clip(clip);
        self.grid.push_clip(clip);
        self.border.push_clip(clip);
        self.text.push_clip(clip);
    }

    /// Close the clip that [`Self::push_clip`] opened in every pass.
    fn pop_clip(&mut self) {
        self.fill.pop_clip();
        self.cf.pop_clip();
        self.grid.pop_clip();
        self.border.pop_clip();
        self.text.pop_clip();
    }

    /// Finish the passes in paint order.
    fn finish(self) -> Vec<Rc<[Primitive]>> {
        [self.fill, self.cf, self.grid, self.border, self.text]
            .into_iter()
            .map(SceneBuilder::finish)
            .collect()
    }
}
/// The engine cell type reduced to a copyable value for borrowed views.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CellKind {
    Number,
    Text,
    LogicalValue,
    ErrorValue,
    Array,
    CompoundData,
}

impl CellKind {
    fn from_engine(kind: &CellType) -> Self {
        match kind {
            CellType::Number => Self::Number,
            CellType::Text => Self::Text,
            CellType::LogicalValue => Self::LogicalValue,
            CellType::ErrorValue => Self::ErrorValue,
            CellType::Array => Self::Array,
            CellType::CompoundData => Self::CompoundData,
        }
    }

    fn from_code(code: i32) -> Option<Self> {
        Some(match code {
            1 => Self::Number,
            2 => Self::Text,
            4 => Self::LogicalValue,
            16 => Self::ErrorValue,
            64 => Self::Array,
            128 => Self::CompoundData,
            _ => return None,
        })
    }
}

/// The engine reads one painted cell needs.
struct CellRecord {
    extended: ExtendedStyle,
    kind: CellKind,
    value: String,
    occupied: bool,
}

/// Borrow current cell data without copying its style or text.
#[derive(Clone, Copy)]
struct CellView<'a> {
    extended: &'a ExtendedStyle,
    kind: CellKind,
    value: &'a str,
    occupied: bool,
}

impl CellRecord {
    fn view(&self) -> CellView<'_> {
        CellView {
            extended: &self.extended,
            kind: self.kind,
            value: &self.value,
            occupied: self.occupied,
        }
    }
}

/// Cell sources for one preparation.
///
/// A block cell answers from the block. Only cells outside the accepted
/// blocks get an owned record.
#[derive(Default)]
struct CellSources {
    blocks: blocks::Blocks,
    records: HashMap<CellCoord, CellRecord>,
}

impl CellSources {
    fn view(&self, cell: CellCoord) -> Option<CellView<'_>> {
        self.blocks
            .view(cell)
            .or_else(|| self.records.get(&cell).map(CellRecord::view))
    }
}

/// Cap for the linear color search. A workbook with more distinct colors
/// stops caching, so no cell scans a large list.
const MAX_CACHED_COLORS: usize = 64;

/// Resolved CSS colors for one preparation.
///
/// The workbook theme and the color values are fixed while a preparation
/// runs. A workbook uses a small palette, so a linear scan is cheaper than
/// hashing a color for every cell.
#[derive(Default)]
struct ResolvedColors {
    entries: Vec<(Color, Rc<str>)>,
}

impl ResolvedColors {
    fn resolve(&mut self, workbook: &UserModel<'_>, color: &Color) -> Rc<str> {
        if let Some((_, resolved)) = self.entries.iter().find(|(cached, _)| cached == color) {
            return Rc::clone(resolved);
        }
        // `Rgb` resolves to its own string and `None` to an empty string.
        // Build the shared value directly and avoid a temporary `String`.
        let resolved: Rc<str> = match color {
            Color::Rgb(value) => Rc::from(value.as_str()),
            Color::None => Rc::from(""),
            Color::Theme(..) => Rc::from(workbook.resolve_color(color)),
        };
        if self.entries.len() < MAX_CACHED_COLORS {
            self.entries.push((color.clone(), Rc::clone(&resolved)));
        }
        resolved
    }
}

// Keep reads, metadata, and layout state only for this operation. Text spill
// and merge paint need cells that ordinary paint also reads. No state outlives
// a completed preparation.
struct Attempt<'w, 'm> {
    context: WorksheetContext<'w, 'm>,
    viewport: WorksheetViewport,
    metrics: &'w dyn TextMetrics,
    measured_header_width: Option<i32>,
    /// Rounded extents already read during this attempt.
    row_extents: HashMap<i32, i32>,
    column_extents: HashMap<i32, i32>,
    show_grid: bool,
    sources: CellSources,
    reads: usize,
    links: Vec<CellLinkView>,
    lines: Vec<iron_canvas_core::text_layout::TextLine>,
    fonts: text::FontCssCache,
    colors: ResolvedColors,
}
impl<'w, 'm> Attempt<'w, 'm> {
    fn new(
        context: WorksheetContext<'w, 'm>,
        viewport: WorksheetViewport,
        metrics: &'w dyn TextMetrics,
        measured_header_width: Option<i32>,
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
            .get_show_grid_lines(sheet.get())
            .map_err(|e| err(CellReadOperation::Sheet, e))?;
        Ok(Self {
            context,
            viewport,
            metrics,
            measured_header_width,
            row_extents: HashMap::new(),
            column_extents: HashMap::new(),
            show_grid,
            sources: CellSources::default(),
            reads: 0,
            links: Vec::new(),
            lines: Vec::new(),
            fonts: text::FontCssCache::default(),
            colors: ResolvedColors::default(),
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
            .worksheet()
            .map_err(|e| self.error(cell, CellReadOperation::Sheet, e))
    }
    /// Fetch one bounded block for each visible pane rectangle.
    ///
    /// A budget overflow keeps the direct-read path. A fetch or validation
    /// failure fails the attempt.
    fn prefetch_blocks(&mut self, geometry: &GridGeometry) -> Result<(), WorksheetCompileError> {
        let Some(rects) = blocks::plan(geometry) else {
            // With no blocks every visible cell needs an owned record.
            let cells = geometry
                .panes
                .iter()
                .map(|pane| pane.rows.len() * pane.columns.len())
                .sum();
            self.sources.records.reserve(cells);
            return Ok(());
        };
        match self.context.fetch_blocks(rects) {
            Ok(blocks) => {
                self.sources.blocks = blocks;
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
        if let Some((block, offset)) = self.sources.blocks.locate(cell) {
            if self.sources.blocks.mark(block, offset) {
                self.reads += 1;
            }
            return Ok(());
        }
        if self.sources.records.contains_key(&cell) {
            return Ok(());
        }
        self.reads += 1;

        let style = self
            .context
            .workbook
            .get_extended_cell_style(self.context.sheet.get(), cell.row, cell.col)
            .map_err(|e| self.error(cell, CellReadOperation::ExtendedStyle, format!("{e:?}")))?;
        let text = self
            .context
            .workbook
            .get_formatted_cell_value(self.context.sheet.get(), cell.row, cell.col)
            .map_err(|e| self.error(cell, CellReadOperation::FormattedValue, e))?;
        // Display text cannot identify empty cells: formulas and number formats
        // can hide occupied values. One stored-cell read gives kind and occupancy.
        let sheet = self.worksheet(cell)?;
        let stored = spill::occupied_kind_in(sheet, cell);
        let occupied = stored.is_some();
        let kind = stored
            .as_ref()
            .map_or(CellKind::Number, CellKind::from_engine);
        self.sources.records.insert(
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
        passes: &mut ScenePasses,
        merged: bool,
        spill_clip: Option<PixelRect>,
        hide_left_grid: bool,
        cached: Option<&text::CachedTextLayout>,
    ) -> Result<(), WorksheetCompileError> {
        if !placement.bounds.is_valid() {
            return Err(self.error(
                placement.coordinate,
                CellReadOperation::Request,
                "invalid cell placement".into(),
            ));
        }
        self.read(placement.coordinate)?;
        let context = self.context;
        let view = self
            .sources
            .view(placement.coordinate)
            .expect("read created a cell source");
        let rect = placement.bounds;
        let style = &view.extended.style;
        let fill = self.colors.resolve(context.workbook, &style.fill.color);
        // A merge covers earlier cell content. An ordinary empty fill leaves
        // the sheet background unchanged, including its transparency.
        if merged || !fill.is_empty() {
            passes.fill.rect_fill(
                rect,
                if fill.is_empty() {
                    context.theme.cell_bg.as_ref()
                } else {
                    fill.as_ref()
                },
            );
        }
        let cf = cf::CfDecorationPaint::resolve(view.extended, context.workbook);
        cf.paint(&mut passes.cf, rect);
        if !merged {
            // Explicit edges paint in the border pass; fallback edges use the
            // grid pass.
            borders::compile_borders(
                &mut passes.border,
                &mut passes.grid,
                context,
                &mut self.colors,
                &style.border,
                rect,
                borders::GridEdges {
                    top: self.show_grid && fill.is_empty(),
                    left: self.show_grid && fill.is_empty() && !hide_left_grid,
                },
            );
        }
        TextPaint {
            view,
            context,
            metrics: self.metrics,
            links: &self.links,
            placement,
            spill_clip,
            cf: &cf,
            cached,
        }
        .paint(
            &mut passes.text,
            &mut self.lines,
            &mut self.fonts,
            &mut self.colors,
        );
        Ok(())
    }
}

/// Inputs for one text paint that reads no owned cell record.
struct TextPaint<'a, 'w, 'm> {
    view: CellView<'a>,
    context: WorksheetContext<'w, 'm>,
    metrics: &'w dyn TextMetrics,
    links: &'a [CellLinkView],
    placement: CellPlacement,
    spill_clip: Option<PixelRect>,
    cf: &'a cf::CfDecorationPaint,
    cached: Option<&'a text::CachedTextLayout>,
}

impl TextPaint<'_, '_, '_> {
    /// Emit text without cell backgrounds. Offscreen sources use this path
    /// because their backgrounds and query rectangles are outside the pane.
    fn paint(
        self,
        out: &mut SceneBuilder,
        lines: &mut Vec<TextLine>,
        fonts: &mut text::FontCssCache,
        colors: &mut ResolvedColors,
    ) {
        let TextPaint {
            view,
            context,
            metrics,
            links,
            placement,
            spill_clip,
            cf,
            cached,
        } = self;
        let rect = placement.bounds;
        if !cf.hides_value() {
            let link = links
                .binary_search_by_key(
                    &(placement.coordinate.row, placement.coordinate.col),
                    |link| (link.row, link.column),
                )
                .ok()
                .map(|index| &links[index]);
            text::compile_text(
                out,
                context,
                text::CellTextPaint {
                    record: view,
                    bounds: rect,
                    reserved_left: cf.reserved_left(rect),
                    spill_clip,
                    has_link: link.is_some(),
                    cached,
                },
                metrics,
                lines,
                fonts,
                colors,
            );
        }
    }
}
