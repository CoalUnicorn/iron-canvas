//! Bounded visible-cell blocks from `UserModel::get_cells_block`.
//!
//! One block request covers the sampled visible cells of one pane rectangle.
//! Hidden rows and columns split the rectangle into consecutive index runs.
//! The block is the source for resolved styles and display text.
//! Stored-cell occupancy and kind are read once when the block is fetched.

use super::{CellKind, CellView, WorksheetContext};
use iron_canvas_core::scene_geometry::{AxisCell, CellCoord, GridGeometry};
use ironcalc_base::{CellsBlock, types::Cell};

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
    /// Stored-cell occupancy. A formula with empty display text stays true.
    occupied: Vec<bool>,
    /// Stored-cell kind, or `Number` for an absent cell.
    kinds: Vec<CellKind>,
    /// Whether `read` already counted each cell.
    seen: Vec<bool>,
    /// Whether each block row has a text-kind cell. Spill planning uses this
    /// flag to reject rows that cannot hold an eligible source.
    text_rows: Vec<bool>,
}

/// Accepted blocks for one preparation attempt.
#[derive(Default)]
pub(super) struct Blocks {
    blocks: Vec<Block>,
}

impl Blocks {
    /// Return the block and offset that cover `cell`.
    pub(super) fn locate(&self, cell: CellCoord) -> Option<(usize, usize)> {
        for (index, block) in self.blocks.iter().enumerate() {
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
            return Some((index, offset));
        }
        None
    }

    /// Return whether any accepted block row holds a text-kind cell.
    /// `None` means no block covers the row, so the caller must read the
    /// visible cells. Hidden column gaps can split one row across blocks; the
    /// flags are combined.
    pub(super) fn row_has_text(&self, row: i32) -> Option<bool> {
        let mut covered = false;
        let mut has_text = false;
        for block in &self.blocks {
            let offset = row - block.rect.row;
            if offset < 0 || offset >= block.rect.height {
                continue;
            }
            covered = true;
            has_text |= block.text_rows[offset as usize];
        }
        covered.then_some(has_text)
    }

    /// Mark one cell as read. Return true on the first read.
    pub(super) fn mark(&mut self, block: usize, offset: usize) -> bool {
        let seen = &mut self.blocks[block].seen[offset];
        let first = !*seen;
        *seen = true;
        first
    }

    /// Borrow the block entry for `cell`, if an accepted block covers it.
    pub(super) fn view(&self, cell: CellCoord) -> Option<CellView<'_>> {
        let (block_index, offset) = self.locate(cell)?;
        let block = &self.blocks[block_index];
        let style_index = block.block.style_indices[offset] as usize;
        let value = match block.text_at[offset] {
            Some(index) => block.block.texts[index].text.as_str(),
            None => "",
        };
        Some(CellView {
            extended: &block.block.styles[style_index],
            kind: block.kinds[offset],
            value,
            occupied: block.occupied[offset],
        })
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
}

impl BlockRect {
    /// Check the block contract before any cell uses it.
    pub(super) fn validate(&self, block: &CellsBlock) -> Result<Vec<Option<usize>>, String> {
        if (block.row, block.column, block.width, block.height)
            != (self.row, self.column, self.width, self.height)
        {
            return Err("block bounds differ from the request".into());
        }
        let cells = self.width as usize * self.height as usize;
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
            if CellKind::from_code(text.cell_type).is_none() {
                return Err(format!("unknown cell type {}", text.cell_type));
            }
            let row = text.row - self.row;
            let column = text.column - self.column;
            if row < 0 || row >= self.height || column < 0 || column >= self.width {
                return Err("block text is outside the block".into());
            }
            let offset = row as usize * self.width as usize + column as usize;
            if text_at[offset].replace(index).is_some() {
                return Err("block has two texts for one cell".into());
            }
        }
        Ok(text_at)
    }
}

impl WorksheetContext<'_, '_> {
    /// Fetch and validate one block for each rectangle.
    pub(super) fn fetch_blocks(&self, rects: Vec<BlockRect>) -> Result<Blocks, BlockError> {
        let worksheet = self.worksheet().map_err(|message| BlockError {
            cell: CellCoord { row: 1, col: 1 },
            message,
        })?;
        let sheet = self.sheet.get();
        let mut blocks = Vec::with_capacity(rects.len());
        for rect in rects {
            let cell = CellCoord {
                row: rect.row,
                col: rect.column,
            };
            let block = self
                .workbook
                .get_cells_block(sheet, rect.row, rect.column, rect.width, rect.height)
                .map_err(|message| BlockError { cell, message })?;
            let text_at = rect
                .validate(&block)
                .map_err(|message| BlockError { cell, message })?;
            let cells = rect.width as usize * rect.height as usize;
            let mut occupied = vec![false; cells];
            let mut kinds = vec![CellKind::Number; cells];
            for (offset, slot) in text_at.iter().enumerate() {
                if let Some(index) = slot {
                    let text = &block.texts[*index];
                    occupied[offset] = true;
                    kinds[offset] =
                        CellKind::from_code(text.cell_type).expect("validated cell type");
                }
            }
            // The block omits empty display text. A stored formula or a number
            // hidden by its format still occupies the cell.
            for row in rect.row..=rect.row + rect.height - 1 {
                let last_column = rect.column + rect.width - 1;
                for (column, value) in
                    worksheet
                        .sheet_data
                        .cells_in_row_between(row, rect.column, last_column)
                {
                    if matches!(value.as_ref(), Cell::EmptyCell { .. }) {
                        continue;
                    }
                    let offset = (row - rect.row) as usize * rect.width as usize
                        + (column - rect.column) as usize;
                    occupied[offset] = true;
                    kinds[offset] = CellKind::from_engine(&value.get_type());
                }
            }
            let mut text_rows = vec![false; rect.height as usize];
            for (offset, slot) in text_at.iter().enumerate() {
                if slot.is_some() && kinds[offset] == CellKind::Text {
                    text_rows[offset / rect.width as usize] = true;
                }
            }
            blocks.push(Block {
                rect,
                block,
                text_at,
                occupied,
                kinds,
                seen: vec![false; cells],
                text_rows,
            });
        }
        Ok(Blocks { blocks })
    }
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
