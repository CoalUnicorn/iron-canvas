//! Bounded selection algebra. The host validates merges before acceptance.

use crate::{LAST_COLUMN, LAST_ROW, SheetIndex};
use iron_canvas_core::{CellCoord, scene_geometry::GridRange};

/// One worksheet position in one workbook.
///
/// The selection and the renderer share this identity. The source revision
/// stays separate so selection changes can reuse the prepared worksheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SheetRef {
    workbook_id: u64,
    sheet: SheetIndex,
}

impl SheetRef {
    pub const fn new(workbook_id: u64, sheet: SheetIndex) -> Self {
        Self { workbook_id, sheet }
    }

    pub const fn workbook_id(self) -> u64 {
        self.workbook_id
    }

    pub const fn sheet(self) -> SheetIndex {
        self.sheet
    }
}

pub const SELECTION_LIMIT: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AreaId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionKind {
    /// Paint only the active cell outline and handle. Do not tint its headers.
    ActiveCell,
    Cells,
    Rows,
    Columns,
    Sheet,
}

impl SelectionKind {
    /// Classify a range from the worksheet limits.
    pub fn of_range(range: GridRange) -> Self {
        let range = range.normalized();
        if range.first.col == 1 && range.last.col == LAST_COLUMN {
            if range.first.row == 1 && range.last.row == LAST_ROW {
                Self::Sheet
            } else {
                Self::Rows
            }
        } else if range.first.row == 1 && range.last.row == LAST_ROW {
            Self::Columns
        } else {
            Self::Cells
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionMode {
    Normal,
    Extend,
    Add,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionError {
    Bounds,
    InvalidArea,
    InvalidActiveArea,
    InvalidActiveCell,
    Empty,
    AreaLimit,
    PieceLimit,
    IdentityExhausted,
    RevisionExhausted,
    UnsupportedMerge,
}

impl std::fmt::Display for SelectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid selection: {self:?}")
    }
}
impl std::error::Error for SelectionError {}

/// Engine-resolved coordinates. Rectangle algebra alone cannot prove merge closure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionTarget {
    kind: SelectionKind,
    anchor: CellCoord,
    focus: CellCoord,
    range: GridRange,
}

impl SelectionTarget {
    pub fn new(
        kind: SelectionKind,
        anchor: CellCoord,
        focus: CellCoord,
        range: GridRange,
    ) -> Result<Self, SelectionError> {
        let range = range.normalized();
        if !valid_cell(range.first) || !valid_cell(range.last) {
            return Err(SelectionError::Bounds);
        }
        if !range.contains(anchor) || !range.contains(focus) {
            return Err(SelectionError::InvalidArea);
        }
        let full_rows = range.first.col == 1 && range.last.col == LAST_COLUMN;
        let full_cols = range.first.row == 1 && range.last.row == LAST_ROW;
        if match kind {
            SelectionKind::ActiveCell => {
                range.first != range.last || anchor != focus || anchor != range.first
            }
            SelectionKind::Cells => full_rows || full_cols,
            SelectionKind::Rows => !full_rows,
            SelectionKind::Columns => !full_cols,
            SelectionKind::Sheet => !(full_rows && full_cols),
        } {
            return Err(SelectionError::InvalidArea);
        }
        Ok(Self {
            kind,
            anchor,
            focus,
            range,
        })
    }
    pub fn range(&self) -> GridRange {
        self.range
    }
    pub fn anchor(&self) -> CellCoord {
        self.anchor
    }
    pub fn focus(&self) -> CellCoord {
        self.focus
    }
    pub fn kind(&self) -> SelectionKind {
        self.kind
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectionArea {
    id: AreaId,
    target: SelectionTarget,
}

impl SelectionArea {
    pub fn new(id: AreaId, target: SelectionTarget) -> Self {
        Self { id, target }
    }
    pub fn id(&self) -> AreaId {
        self.id
    }
    pub fn target(&self) -> SelectionTarget {
        self.target
    }
    pub fn range(&self) -> GridRange {
        self.target.range
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionSnapshot {
    sheet_ref: SheetRef,
    revision: u64,
    areas: Vec<SelectionArea>,
    active_area: AreaId,
    active_cell: CellCoord,
    mode: SelectionMode,
    last_area_id: u64,
}

impl SelectionSnapshot {
    /// Adapt an engine selection for painting. A single cell uses the
    /// outline-only style.
    pub fn for_single_area(
        sheet_ref: SheetRef,
        revision: u64,
        range: GridRange,
        active_cell: CellCoord,
    ) -> Result<Self, SelectionError> {
        if range.first == range.last && range.first == active_cell {
            return Self::for_active_cell(sheet_ref, revision, active_cell);
        }
        let target = SelectionTarget::new(
            SelectionKind::of_range(range),
            active_cell,
            active_cell,
            range,
        )?;
        let id = AreaId(1);
        Self::new(
            sheet_ref,
            revision,
            vec![SelectionArea::new(id, target)],
            id,
            active_cell,
            SelectionMode::Normal,
        )
    }

    pub fn new(
        sheet_ref: SheetRef,
        revision: u64,
        areas: Vec<SelectionArea>,
        active_area: AreaId,
        active_cell: CellCoord,
        mode: SelectionMode,
    ) -> Result<Self, SelectionError> {
        if areas.is_empty() {
            return Err(SelectionError::Empty);
        }
        if areas.len() > SELECTION_LIMIT {
            return Err(SelectionError::AreaLimit);
        }
        for (index, area) in areas.iter().enumerate() {
            if areas[..index].iter().any(|other| other.id == area.id) {
                return Err(SelectionError::InvalidArea);
            }
        }
        let active = areas
            .iter()
            .find(|area| area.id == active_area)
            .ok_or(SelectionError::InvalidActiveArea)?;
        if !active.range().contains(active_cell) {
            return Err(SelectionError::InvalidActiveCell);
        }
        // An active-only view has no selection coverage. A second area would
        // give that view conflicting paint rules.
        if areas
            .iter()
            .any(|area| area.target.kind == SelectionKind::ActiveCell)
        {
            if areas.len() != 1 {
                return Err(SelectionError::InvalidArea);
            }
            if active.range().first != active_cell {
                return Err(SelectionError::InvalidActiveCell);
            }
        }
        bounded_union(areas.iter().map(SelectionArea::range))?;
        let last_area_id = areas.iter().map(|area| area.id.0).max().unwrap_or(0);
        Ok(Self {
            last_area_id,
            sheet_ref,
            revision,
            areas,
            active_area,
            active_cell,
            mode,
        })
    }
    /// Build a checked active-only view without selection fill or header tint.
    pub fn for_active_cell(
        sheet_ref: SheetRef,
        revision: u64,
        cell: CellCoord,
    ) -> Result<Self, SelectionError> {
        let target = SelectionTarget::new(
            SelectionKind::ActiveCell,
            cell,
            cell,
            GridRange {
                first: cell,
                last: cell,
            },
        )?;
        let id = AreaId(1);
        Self::new(
            sheet_ref,
            revision,
            vec![SelectionArea::new(id, target)],
            id,
            cell,
            SelectionMode::Normal,
        )
    }

    pub fn sheet_ref(&self) -> SheetRef {
        self.sheet_ref
    }
    /// Bind the current index of the same worksheet.
    pub fn with_sheet_ref(mut self, sheet_ref: SheetRef) -> Self {
        self.sheet_ref = sheet_ref;
        self
    }
    pub fn workbook_id(&self) -> u64 {
        self.sheet_ref.workbook_id()
    }
    pub fn sheet(&self) -> SheetIndex {
        self.sheet_ref.sheet()
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn areas(&self) -> &[SelectionArea] {
        &self.areas
    }
    /// Return the source for an autofill gesture when one cell area is selected.
    pub fn autofill_range(&self) -> Option<GridRange> {
        let [area] = self.areas() else { return None };
        let range = area.range();
        (matches!(
            area.target.kind,
            SelectionKind::Cells | SelectionKind::ActiveCell
        ) && range.last.row < LAST_ROW
            && range.last.col < LAST_COLUMN)
            .then_some(range)
    }

    pub fn active_area(&self) -> AreaId {
        self.active_area
    }
    pub fn active_target(&self) -> SelectionTarget {
        self.areas
            .iter()
            .find(|area| area.id == self.active_area)
            .expect("the constructor requires an active area")
            .target
    }
    pub fn active_cell(&self) -> CellCoord {
        self.active_cell
    }
    /// Set the active cell within the active target. Keep its anchor and focus.
    pub fn with_active_cell(mut self, active_cell: CellCoord) -> Result<Self, SelectionError> {
        if !self.active_target().range.contains(active_cell) {
            return Err(SelectionError::InvalidActiveCell);
        }
        self.active_cell = active_cell;
        Ok(self)
    }
    pub fn mode(&self) -> SelectionMode {
        self.mode
    }

    /// Assign the revision only after host validation accepts the candidate.
    pub fn with_next_revision(mut self) -> Result<Self, SelectionError> {
        self.revision = self
            .revision
            .checked_add(1)
            .ok_or(SelectionError::RevisionExhausted)?;
        Ok(self)
    }

    /// Return a candidate with the existing revision. The input stays unchanged.
    /// The host checks merge closure and assigns a revision before publication.
    pub fn propose(
        &self,
        operation: SelectionOperation,
        target: SelectionTarget,
    ) -> Result<Self, SelectionError> {
        let mut areas = self.areas.clone();
        let mut active_area = self.active_area;
        let mut active_cell = self.active_cell;
        let mut mode = self.mode;
        let mut next_id = self.last_area_id;
        let mut allocate = || {
            next_id = next_id
                .checked_add(1)
                .ok_or(SelectionError::IdentityExhausted)?;
            Ok(AreaId(next_id))
        };
        match operation {
            SelectionOperation::Replace | SelectionOperation::Add => {
                if operation == SelectionOperation::Replace {
                    areas.clear();
                }
                let id = allocate()?;
                areas.push(SelectionArea::new(id, target));
                active_area = id;
                active_cell = target.focus;
            }
            SelectionOperation::ReplaceActive | SelectionOperation::ExtendActive => {
                let area = areas
                    .iter_mut()
                    .find(|area| area.id == active_area)
                    .ok_or(SelectionError::InvalidActiveArea)?;
                if operation == SelectionOperation::ExtendActive
                    && area.target.anchor != target.anchor
                {
                    return Err(SelectionError::InvalidArea);
                }
                area.target = target;
                active_cell = target.focus;
            }
            SelectionOperation::Subtract => {
                let mut pieces = Vec::new();
                for area in &areas {
                    let mut ranges = area.range().subtract(target.range);
                    // Keep the old identity with the piece nearest its moving focus.
                    // Additional pieces receive fresh identities in deterministic order.
                    ranges.sort_by_key(|range| nearest_key(*range, area.target.focus));
                    for (index, range) in ranges.into_iter().enumerate() {
                        let id = if index == 0 { area.id } else { allocate()? };
                        let anchor = clamp_cell(area.target.anchor, range);
                        let focus = clamp_cell(area.target.focus, range);
                        let kind = SelectionKind::of_range(range);
                        pieces.push(SelectionArea::new(
                            id,
                            SelectionTarget::new(kind, anchor, focus, range)?,
                        ));
                        if pieces.len() > SELECTION_LIMIT {
                            return Err(SelectionError::AreaLimit);
                        }
                    }
                }
                pieces.sort_by_key(|piece| {
                    areas
                        .iter()
                        .position(|area| area.id == piece.id)
                        .unwrap_or(areas.len())
                });
                if pieces.is_empty() {
                    let id = allocate()?;
                    pieces.push(SelectionArea::new(id, target));
                    active_area = id;
                    active_cell = target.focus;
                } else {
                    let old_focus = areas
                        .iter()
                        .find(|area| area.id == active_area)
                        .ok_or(SelectionError::InvalidActiveArea)?
                        .target
                        .focus;
                    let chosen = pieces
                        .iter()
                        .filter(|area| area.range().contains(old_focus))
                        .min_by_key(|area| {
                            (
                                area.id != active_area,
                                area.range().first.row,
                                area.range().first.col,
                            )
                        })
                        .or_else(|| {
                            pieces
                                .iter()
                                .min_by_key(|area| nearest_key(area.range(), old_focus))
                        })
                        .ok_or(SelectionError::Empty)?;
                    active_area = chosen.id;
                    active_cell = clamp_cell(old_focus, chosen.range());
                }
                areas = pieces;
            }
            SelectionOperation::Activate(id) => {
                let area = areas
                    .iter()
                    .find(|area| area.id == id)
                    .ok_or(SelectionError::InvalidActiveArea)?;
                active_area = id;
                active_cell = area.target.focus;
            }
            SelectionOperation::SetMode(value) => mode = value,
        }
        let mut candidate = Self::new(
            self.sheet_ref,
            self.revision,
            areas,
            active_area,
            active_cell,
            mode,
        )?;
        candidate.last_area_id = next_id;
        Ok(candidate)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionOperation {
    Replace,
    Add,
    ReplaceActive,
    ExtendActive,
    Subtract,
    Activate(AreaId),
    SetMode(SelectionMode),
}

fn valid_cell(cell: CellCoord) -> bool {
    (1..=LAST_ROW).contains(&cell.row) && (1..=LAST_COLUMN).contains(&cell.col)
}

fn clamp_cell(cell: CellCoord, range: GridRange) -> CellCoord {
    CellCoord {
        row: cell.row.clamp(range.first.row, range.last.row),
        col: cell.col.clamp(range.first.col, range.last.col),
    }
}
fn nearest_key(range: GridRange, cell: CellCoord) -> (i64, i32, i32) {
    let nearest = clamp_cell(cell, range);
    (
        (i64::from(nearest.row) - i64::from(cell.row)).abs()
            + (i64::from(nearest.col) - i64::from(cell.col)).abs(),
        nearest.row,
        nearest.col,
    )
}

fn bounded_union(
    ranges: impl IntoIterator<Item = GridRange>,
) -> Result<Vec<GridRange>, SelectionError> {
    union_impl(ranges, SELECTION_LIMIT)
}

fn union_impl(
    ranges: impl IntoIterator<Item = GridRange>,
    limit: usize,
) -> Result<Vec<GridRange>, SelectionError> {
    let mut result = Vec::new();
    for range in ranges {
        let mut pending = vec![range.normalized()];
        for covered in &result {
            let mut next = Vec::new();
            for candidate in pending {
                next.extend(candidate.subtract(*covered));
                if next.len() > limit {
                    return Err(SelectionError::PieceLimit);
                }
            }
            pending = next;
        }
        if result.len().saturating_add(pending.len()) > limit {
            return Err(SelectionError::PieceLimit);
        }
        result.extend(pending);
    }
    Ok(result)
}
