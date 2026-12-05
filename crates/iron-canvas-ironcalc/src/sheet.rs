//! Worksheet identity. A sheet index is a position. A sheet ID is stable.
//!
//! IronCalc stores worksheets in a vector. The vector position is an index.
//! It changes when a sheet moves. The `sheet_id` field is a stable identity.
//! It survives a reorder.
//!
//! The two values are both `u32` in the engine. They are not
//! interchangeable: a query with the wrong one reads the wrong worksheet.
//! Both types keep the field private, so a call site must name the meaning.
//!
//! Convert to the engine `u32` only at an engine call, with [`SheetIndex::get`]
//! or [`SheetId::get`].

use ironcalc_base::types::Workbook;
use std::fmt;

/// Zero-based position of a worksheet in the workbook vector.
///
/// The position changes when a sheet moves. Use [`SheetId`] for identity that
/// must survive a reorder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SheetIndex(u32);

impl SheetIndex {
    /// Build an index from the engine value.
    ///
    /// The range check against the workbook happens when the engine reads the
    /// sheet. No constructor can know the sheet count.
    pub const fn new(index: u32) -> Self {
        Self(index)
    }

    /// Return the engine value. Call this only at an engine boundary.
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl fmt::Display for SheetIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Stable identity of a worksheet. The engine keeps it across a reorder.
///
/// A sheet ID is never a vector position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SheetId(u32);

impl SheetId {
    /// Build an ID from the engine value.
    pub const fn new(id: u32) -> Self {
        Self(id)
    }

    /// Return the engine value. Call this only at an engine boundary.
    pub const fn get(self) -> u32 {
        self.0
    }

    /// Find the current index of this sheet in its workbook.
    pub fn index_in(self, workbook: &Workbook) -> Option<SheetIndex> {
        workbook
            .worksheets
            .iter()
            .position(|worksheet| worksheet.sheet_id == self.get())
            .and_then(|index| u32::try_from(index).ok())
            .map(SheetIndex::new)
    }
}

impl fmt::Display for SheetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
