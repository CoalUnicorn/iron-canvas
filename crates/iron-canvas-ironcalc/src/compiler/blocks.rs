//! Bounded visible-cell blocks from `UserModel::get_cells_block`.
//!
//! One block request covers the sampled visible cells of one pane rectangle.
//! Hidden rows and columns split the rectangle into consecutive index runs.
//! The block is the source for resolved styles and non-empty display text.
//! Stored-cell occupancy stays a separate read.

use iron_canvas_core::scene_geometry::{AxisCell, CellCoord, GridGeometry};
use ironcalc_base::{CellText, CellsBlock, UserModel, cf_types::ExtendedStyle, types::CellType};

/// Maximum cells in one block request.
pub(super) const MAX_BLOCK_CELLS: u64 = 65_536;

/// Maximum cells across the accepted blocks of one attempt.
pub(super) const MAX_TOTAL_CELLS: u64 = 65_536;

/// Maximum block requests in one attempt.
pub(super) const MAX_BLOCKS: usize = 256;

/// A validated block request rectangle. Rows and columns start at 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BlockRect {
    pub(super) row: i32,
    pub(super) column: i32,
    pub(super) width: i32,
    pub(super) height: i32,
}

/// Borrowed view of one cell inside an accepted block.
pub(super) struct BlockCell<'a> {
    pub(super) style: &'a ExtendedStyle,
    /// Display text and type. `None` means empty display text.
    pub(super) text: Option<&'a CellText>,
}

/// A failed block request or an invalid block result.
#[derive(Debug)]
pub(super) struct BlockError {
    pub(super) cell: CellCoord,
    pub(super) message: String,
}

struct Block {
    rect: BlockRect,
    block: CellsBlock,
    /// The text entry of each cell, by row-major offset in the block.
    text_at: Vec<Option<usize>>,
}

/// Accepted blocks for one preparation attempt.
#[derive(Default)]
pub(super) struct Blocks {
    blocks: Vec<Block>,
}

impl Blocks {
    /// Return the block entry for `cell`, if an accepted block covers it.
    pub(super) fn cell(&self, cell: CellCoord) -> Option<BlockCell<'_>> {
        for block in &self.blocks {
            let rect = block.rect;
            if cell.row < rect.row
                || cell.row - rect.row >= rect.height
                || cell.col < rect.column
                || cell.col - rect.column >= rect.width
            {
                continue;
            }
            let offset = (cell.row - rect.row) as usize * rect.width as usize
                + (cell.col - rect.column) as usize;
            let style_index = block.block.style_indices[offset] as usize;
            return Some(BlockCell {
                style: &block.block.styles[style_index],
                text: block.text_at[offset].map(|index| &block.block.texts[index]),
            });
        }
        None
    }
}

/// Plan one rectangle for each consecutive row run x column run.
///
/// Return `None` when the plan exceeds a budget. The attempt then uses
/// direct reads, so a large or fragmented viewport stays bounded.
pub(super) fn plan(geometry: &GridGeometry) -> Option<Vec<BlockRect>> {
    let mut rects = Vec::new();
    let mut total = 0_u64;
    for pane in &geometry.panes {
        let row_runs = runs(&pane.rows);
        let column_runs = runs(&pane.columns);
        for &(first_row, last_row) in &row_runs {
            for &(first_column, last_column) in &column_runs {
                let width = i64::from(last_column) - i64::from(first_column) + 1;
                let height = i64::from(last_row) - i64::from(first_row) + 1;
                let cells = width as u64 * height as u64;
                if cells == 0 || cells > MAX_BLOCK_CELLS {
                    return None;
                }
                total = total.checked_add(cells)?;
                if total > MAX_TOTAL_CELLS || rects.len() == MAX_BLOCKS {
                    return None;
                }
                rects.push(BlockRect {
                    row: first_row,
                    column: first_column,
                    width: width as i32,
                    height: height as i32,
                });
            }
        }
    }
    Some(rects)
}

/// Fetch and validate one block for each rectangle.
pub(super) fn fetch(
    workbook: &UserModel<'_>,
    sheet: u32,
    rects: Vec<BlockRect>,
) -> Result<Blocks, BlockError> {
    let mut blocks = Vec::with_capacity(rects.len());
    for rect in rects {
        let cell = CellCoord {
            row: rect.row,
            col: rect.column,
        };
        let block = workbook
            .get_cells_block(sheet, rect.row, rect.column, rect.width, rect.height)
            .map_err(|message| BlockError { cell, message })?;
        let text_at = validate(rect, &block).map_err(|message| BlockError { cell, message })?;
        blocks.push(Block {
            rect,
            block,
            text_at,
        });
    }
    Ok(Blocks { blocks })
}

/// Return the engine cell type for a block text entry.
pub(super) fn cell_type(value: i32) -> Option<CellType> {
    Some(match value {
        1 => CellType::Number,
        2 => CellType::Text,
        4 => CellType::LogicalValue,
        16 => CellType::ErrorValue,
        64 => CellType::Array,
        128 => CellType::CompoundData,
        _ => return None,
    })
}

fn runs(cells: &[AxisCell]) -> Vec<(i32, i32)> {
    let mut runs: Vec<(i32, i32)> = Vec::new();
    for cell in cells {
        match runs.last_mut() {
            Some((_, last)) if *last + 1 == cell.index => *last = cell.index,
            _ => runs.push((cell.index, cell.index)),
        }
    }
    runs
}

/// Check the block contract before any cell uses it.
pub(super) fn validate(rect: BlockRect, block: &CellsBlock) -> Result<Vec<Option<usize>>, String> {
    if (block.row, block.column, block.width, block.height)
        != (rect.row, rect.column, rect.width, rect.height)
    {
        return Err("block bounds differ from the request".into());
    }
    let cells = rect.width as usize * rect.height as usize;
    if block.style_indices.len() != cells {
        return Err(format!(
            "block has {} style indices, expected {cells}",
            block.style_indices.len()
        ));
    }
    if block
        .style_indices
        .iter()
        .any(|index| *index as usize >= block.styles.len())
    {
        return Err("block style index is out of range".into());
    }
    let mut text_at = vec![None; cells];
    for (index, text) in block.texts.iter().enumerate() {
        let row = text.row - rect.row;
        let column = text.column - rect.column;
        if row < 0 || row >= rect.height || column < 0 || column >= rect.width {
            return Err("block text is outside the block".into());
        }
        let offset = row as usize * rect.width as usize + column as usize;
        if text_at[offset].replace(index).is_some() {
            return Err("block has two texts for one cell".into());
        }
    }
    Ok(text_at)
}
