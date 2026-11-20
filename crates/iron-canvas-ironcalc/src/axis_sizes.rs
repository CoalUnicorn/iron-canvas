//! Bulk row and column size reads over IronCalc worksheet records.
//!
//! The engine returns one size at a time. This module resolves stored records
//! into ordered runs with the same rules as the individual getters.
//! Rules checked against IronCalc revision `b063c523`.
//!
//! Each call reads the current model and completes in one operation. A sweep
//! visits record boundaries. It does not visit each row or column in a range.
//! For n records, the sweep uses O(n log n) time and O(n) temporary space.

use std::collections::BTreeSet;

pub use iron_canvas_core::Axis;
pub use iron_canvas_core::scroll::AxisRun;
use iron_canvas_core::{
    ScrollAxisWindow,
    scroll::{ExtentRun, RunAxis, RunAxisError},
};
use ironcalc_base::{
    COLUMN_WIDTH_FACTOR, DEFAULT_COLUMN_WIDTH, DEFAULT_ROW_HEIGHT, ROW_HEIGHT_FACTOR, UserModel,
    types::Worksheet,
};

use crate::{LAST_COLUMN, LAST_ROW};

/// Upper bound for stored input records and resolved output runs.
const CONSTRUCTION_LIMIT: usize = 1_048_576;

/// Convert an engine size to a nonnegative extent in logical pixels.
pub(crate) fn round_extent(size: f64) -> Option<i32> {
    let rounded = size.round();
    if !size.is_finite() || size < 0.0 || rounded > f64::from(i32::MAX) {
        return None;
    }
    Some(rounded as i32)
}

/// A resolved range with one size in unrounded logical pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct SizeRun {
    pub first: i32,
    pub last: i32,
    pub size: f64,
}

/// Resolved sizes for one axis. Indices outside the runs use `default_size`.
/// Runs are sorted, non-overlapping, and do not contain default sizes.
#[derive(Debug, Clone, PartialEq)]
pub struct AxisSizes {
    pub default_size: f64,
    pub runs: Vec<SizeRun>,
}

impl AxisSizes {
    /// Return the resolved size for one index.
    pub fn size_at(&self, index: i32) -> f64 {
        self.runs
            .iter()
            .find(|run| run.first <= index && index <= run.last)
            .map_or(self.default_size, |run| run.size)
    }

    /// Round and join sizes into contiguous runs with checked prefix sums.
    /// Keep the engine error context for invalid records and sizes.
    pub fn to_run_axis(&self, last_index: i32) -> Result<RunAxis, AxisSizeError> {
        let default_extent = Self::rounded_extent(self.default_size, 0)?;
        let mut runs = Vec::with_capacity(self.runs.len());
        for (record, run) in self.runs.iter().enumerate() {
            runs.push(ExtentRun {
                first: run.first,
                last: run.last,
                extent: Self::rounded_extent(run.size, record)?,
            });
        }
        // Core checks run order, bounds, and prefix sums. Report the resolved
        // run that failed the check.
        RunAxis::from_runs(default_extent, last_index, &runs).map_err(|error| match error {
            RunAxisError::InvalidRun { run } => {
                let record = &self.runs[run];
                AxisSizeError::InvalidRecord {
                    record: run,
                    first: record.first,
                    last: record.last,
                }
            }
            RunAxisError::InvalidDefaultExtent => AxisSizeError::InvalidSize {
                record: 0,
                size: self.default_size,
            },
            RunAxisError::InvalidLimit | RunAxisError::Overflow | RunAxisError::Limit => {
                AxisSizeError::Limit
            }
        })
    }

    /// Resolve one axis from the current model with the individual getter rules.
    pub fn from_model(
        workbook: &UserModel<'_>,
        sheet: crate::SheetIndex,
        axis: Axis,
    ) -> Result<Self, AxisSizeError> {
        Self::read(Self::worksheet(workbook, sheet)?, axis)
    }

    /// Borrow the worksheet that the engine names, or report the missing sheet.
    fn worksheet<'a>(
        workbook: &'a UserModel<'_>,
        sheet: crate::SheetIndex,
    ) -> Result<&'a Worksheet, AxisSizeError> {
        workbook
            .get_model()
            .workbook
            .worksheet(sheet.get())
            .map_err(|_| AxisSizeError::Sheet { sheet })
    }

    fn rounded_extent(size: f64, record: usize) -> Result<i32, AxisSizeError> {
        round_extent(size).ok_or(AxisSizeError::InvalidSize { record, size })
    }

    fn read(sheet: &Worksheet, axis: Axis) -> Result<Self, AxisSizeError> {
        let (count, default_size, last_index) = match axis {
            Axis::Row => (sheet.rows.len(), DEFAULT_ROW_HEIGHT, LAST_ROW),
            Axis::Column => (sheet.cols.len(), DEFAULT_COLUMN_WIDTH, LAST_COLUMN),
        };
        if count > CONSTRUCTION_LIMIT {
            return Err(AxisSizeError::Limit);
        }
        let mut records = Vec::with_capacity(count);
        match axis {
            Axis::Row => {
                for row in &sheet.rows {
                    records.push(SizeRun {
                        first: row.r,
                        last: row.r,
                        size: if row.hidden {
                            0.0
                        } else {
                            row.height * ROW_HEIGHT_FACTOR
                        },
                    });
                }
            }
            Axis::Column => {
                // An imported column record can have an empty range. The
                // engine getter skips it because no column meets both bounds.
                for column in sheet.cols.iter().filter(|column| column.min <= column.max) {
                    records.push(SizeRun {
                        first: column.min,
                        last: column.max,
                        size: if column.hidden {
                            0.0
                        } else if column.custom_width {
                            column.width * COLUMN_WIDTH_FACTOR
                        } else {
                            DEFAULT_COLUMN_WIDTH
                        },
                    });
                }
            }
        }
        Self::resolve(default_size, last_index, &records)
    }

    fn resolve(
        default_size: f64,
        last_index: i32,
        records: &[SizeRun],
    ) -> Result<Self, AxisSizeError> {
        if records.len() > CONSTRUCTION_LIMIT {
            return Err(AxisSizeError::Limit);
        }
        Self::rounded_extent(default_size, 0)?;
        let capacity = records.len().checked_mul(2).ok_or(AxisSizeError::Limit)?;
        let mut boundaries = Vec::with_capacity(capacity);
        for (record, run) in records.iter().enumerate() {
            if !(1..=last_index).contains(&run.first)
                || !(run.first..=last_index).contains(&run.last)
            {
                return Err(AxisSizeError::InvalidRecord {
                    record,
                    first: run.first,
                    last: run.last,
                });
            }
            // Validate every record. An earlier record can hide its size, but it
            // cannot make an invalid stored record acceptable to this operation.
            Self::rounded_extent(run.size, record)?;
            boundaries.push(Boundary {
                index: run.first,
                record,
                enters: true,
            });
            boundaries.push(Boundary {
                index: run.last.checked_add(1).ok_or(AxisSizeError::Limit)?,
                record,
                enters: false,
            });
        }
        boundaries.sort_unstable_by_key(|boundary| boundary.index);

        // The lowest source index wins while its range is active. Keep default
        // records active too: they hide later custom sizes in the engine getters.
        let mut active = BTreeSet::<usize>::new();
        let mut runs: Vec<SizeRun> = Vec::new();
        let mut first = 1;
        let mut next = 0;
        while next < boundaries.len() {
            let index = boundaries[next].index;
            if first < index
                && let Some(&record) = active.first()
            {
                let size = records[record].size;
                if size != default_size {
                    let last = index.checked_sub(1).ok_or(AxisSizeError::Limit)?;
                    if let Some(run) = runs.last_mut()
                        && run.last.checked_add(1) == Some(first)
                        && run.size == size
                    {
                        run.last = last;
                    } else {
                        if runs.len() >= CONSTRUCTION_LIMIT {
                            return Err(AxisSizeError::Limit);
                        }
                        runs.push(SizeRun { first, last, size });
                    }
                }
            }

            // Apply all changes at this boundary before the next interval. Their
            // order at one boundary does not change the active source records.
            while next < boundaries.len() && boundaries[next].index == index {
                let boundary = &boundaries[next];
                if boundary.enters {
                    active.insert(boundary.record);
                } else {
                    active.remove(&boundary.record);
                }
                next += 1;
            }
            first = index;
        }
        Ok(Self { default_size, runs })
    }
}

/// Failure to read or construct axis sizes.
#[derive(Debug, Clone, PartialEq)]
pub enum AxisSizeError {
    Sheet {
        sheet: crate::SheetIndex,
    },
    InvalidRecord {
        record: usize,
        first: i32,
        last: i32,
    },
    InvalidSize {
        record: usize,
        size: f64,
    },
    Limit,
}

impl std::fmt::Display for AxisSizeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sheet { sheet } => write!(f, "worksheet {sheet} is not available"),
            Self::InvalidRecord {
                record,
                first,
                last,
            } => write!(f, "axis record {record} has invalid range {first}..={last}"),
            Self::InvalidSize { record, size } => {
                write!(f, "axis record {record} has invalid size {size}")
            }
            Self::Limit => f.write_str("axis size construction limit reached"),
        }
    }
}

impl std::error::Error for AxisSizeError {}

struct Boundary {
    index: i32,
    record: usize,
    enters: bool,
}

/// Rounded runs for both worksheet axes in the current operation.
#[derive(Debug, Clone, PartialEq)]
pub struct WorksheetAxes {
    pub rows: RunAxis,
    pub cols: RunAxis,
}

impl WorksheetAxes {
    /// Read both axes from the current model.
    pub fn from_model(
        workbook: &UserModel<'_>,
        sheet: crate::SheetIndex,
    ) -> Result<Self, AxisSizeError> {
        let rows = AxisSizes::from_model(workbook, sheet, Axis::Row)?;
        let cols = AxisSizes::from_model(workbook, sheet, Axis::Column)?;
        Self::from_sizes(&rows, &cols)
    }

    pub fn from_sizes(rows: &AxisSizes, cols: &AxisSizes) -> Result<Self, AxisSizeError> {
        Ok(Self {
            rows: rows.to_run_axis(LAST_ROW)?,
            cols: cols.to_run_axis(LAST_COLUMN)?,
        })
    }

    /// Scrolling extent for the row axis.
    pub fn scrolling_rows(&self, frozen_rows: i32) -> i64 {
        ScrollAxisWindow::after_frozen(frozen_rows, LAST_ROW).scrolling_extent(&self.rows)
    }

    /// Scrolling extent for the column axis.
    pub fn scrolling_columns(&self, frozen_columns: i32) -> i64 {
        ScrollAxisWindow::after_frozen(frozen_columns, LAST_COLUMN).scrolling_extent(&self.cols)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SheetIndex;
    use iron_canvas_core::AxisExtents;
    use iron_canvas_core::scroll::{ScrollExtents, ScrollPosition};

    fn row_run(first: i32, last: i32, size: f64) -> SizeRun {
        SizeRun { first, last, size }
    }

    fn sizes(default_size: f64, runs: Vec<SizeRun>) -> AxisSizes {
        AxisSizes { default_size, runs }
    }

    fn get_row_sizes(model: &UserModel<'_>, sheet: SheetIndex) -> Result<AxisSizes, AxisSizeError> {
        AxisSizes::from_model(model, sheet, Axis::Row)
    }

    fn get_column_sizes(
        model: &UserModel<'_>,
        sheet: SheetIndex,
    ) -> Result<AxisSizes, AxisSizeError> {
        AxisSizes::from_model(model, sheet, Axis::Column)
    }

    fn resolve(default_size: f64, records: &[(i32, i32, f64)]) -> Vec<SizeRun> {
        let records: Vec<_> = records
            .iter()
            .map(|&(first, last, size)| row_run(first, last, size))
            .collect();
        AxisSizes::resolve(default_size, LAST_ROW, &records)
            .unwrap()
            .runs
    }

    #[test]
    fn bulk_rows_and_columns_match_individual_getters() {
        let mut model = UserModel::new_empty("sizes", "en", "UTC", "en").unwrap();
        assert_eq!(
            get_row_sizes(&model, SheetIndex::new(0)).unwrap(),
            sizes(DEFAULT_ROW_HEIGHT, Vec::new())
        );
        assert_eq!(
            get_column_sizes(&model, SheetIndex::new(0)).unwrap(),
            sizes(DEFAULT_COLUMN_WIDTH, Vec::new())
        );
        model.set_rows_height(0, 2, 4, 32.0).unwrap();
        model.set_rows_height(0, 7, 7, 12.5).unwrap();
        model.set_rows_hidden(0, 3, 3, true).unwrap();
        model.set_columns_width(0, 2, 5, 12.0).unwrap();
        model.set_columns_width(0, 9, 9, 7.5).unwrap();
        model.set_columns_hidden(0, 4, 4, true).unwrap();

        let rows = get_row_sizes(&model, SheetIndex::new(0)).unwrap();
        for index in 1..=20 {
            assert_eq!(
                rows.size_at(index),
                model.get_row_height(0, index).unwrap(),
                "row {index}"
            );
        }
        let columns = get_column_sizes(&model, SheetIndex::new(0)).unwrap();
        for index in 1..=20 {
            assert_eq!(
                columns.size_at(index),
                model.get_column_width(0, index).unwrap(),
                "column {index}"
            );
        }
        assert_eq!(rows.default_size, DEFAULT_ROW_HEIGHT);
        assert_eq!(columns.default_size, DEFAULT_COLUMN_WIDTH);
        assert_eq!(rows.size_at(3), 0.0);
        assert_eq!(columns.size_at(4), 0.0);
    }

    #[test]
    fn model_changes_and_history_refresh_the_bulk_result() {
        let mut model = UserModel::new_empty("changes", "en", "UTC", "en").unwrap();
        model.set_columns_width(0, 2, 2, 20.0).unwrap();
        assert_eq!(
            get_column_sizes(&model, SheetIndex::new(0)).unwrap().runs,
            [row_run(2, 2, 20.0)]
        );
        model.set_columns_width(0, 2, 2, 30.0).unwrap();
        assert_eq!(
            get_column_sizes(&model, SheetIndex::new(0)).unwrap().runs,
            [row_run(2, 2, 30.0)]
        );
        model.undo().unwrap();
        assert_eq!(
            get_column_sizes(&model, SheetIndex::new(0)).unwrap().runs,
            [row_run(2, 2, 20.0)]
        );
        model.redo().unwrap();
        assert_eq!(
            get_column_sizes(&model, SheetIndex::new(0)).unwrap().runs,
            [row_run(2, 2, 30.0)]
        );
    }

    #[test]
    fn engine_axis_sums_are_checked() {
        // Core covers prefix-sum overflow on `RunAxis`. Engine sizes cannot
        // exceed the i64 sum over at most one million rows.
        let axis = sizes(DEFAULT_ROW_HEIGHT, vec![]).to_run_axis(3).unwrap();
        assert_eq!(axis.total_extent(), 75);
    }

    #[test]
    fn precedence_keeps_the_first_record_and_masks_later_ones() {
        let runs = resolve(90.0, &[(3, 7, 20.0), (5, 9, 50.0), (1, 4, 10.0)]);
        assert_eq!(
            runs,
            [
                row_run(1, 2, 10.0),
                row_run(3, 7, 20.0),
                row_run(8, 9, 50.0)
            ]
        );
    }

    #[test]
    fn duplicate_indices_use_the_first_record() {
        let runs = resolve(
            DEFAULT_ROW_HEIGHT,
            &[(2, 2, 30.0), (2, 2, 60.0), (4, 4, 40.0)],
        );
        assert_eq!(runs, [row_run(2, 2, 30.0), row_run(4, 4, 40.0)]);
    }

    #[test]
    fn an_earlier_default_column_masks_a_later_custom_record() {
        let runs = resolve(
            DEFAULT_COLUMN_WIDTH,
            &[(2, 4, DEFAULT_COLUMN_WIDTH), (3, 3, 180.0)],
        );
        assert!(runs.is_empty());
    }

    #[test]
    fn overlapping_reverse_and_sparse_records_keep_getter_order() {
        // The first record supplies the size in each overlap.
        let overlapping = resolve(
            DEFAULT_ROW_HEIGHT,
            &[(8, 9, 20.0), (6, 10, 30.0), (1, 7, 10.0)],
        );
        assert_eq!(
            overlapping,
            [
                row_run(1, 5, 10.0),
                row_run(6, 7, 30.0),
                row_run(8, 9, 20.0),
                row_run(10, 10, 30.0)
            ]
        );
        // Reverse order emits in ascending index order.
        let reverse = resolve(
            DEFAULT_ROW_HEIGHT,
            &[(5, 5, 50.0), (3, 3, 30.0), (1, 1, 10.0)],
        );
        assert_eq!(
            reverse,
            [
                row_run(1, 1, 10.0),
                row_run(3, 3, 30.0),
                row_run(5, 5, 50.0)
            ]
        );
        // Sparse records keep large default gaps.
        let sparse = resolve(
            DEFAULT_COLUMN_WIDTH,
            &[(1, 1, 40.0), (100, 100, 50.0), (1_000, 1_000, 60.0)],
        );
        assert_eq!(
            sparse,
            [
                row_run(1, 1, 40.0),
                row_run(100, 100, 50.0),
                row_run(1_000, 1_000, 60.0)
            ]
        );
    }

    #[test]
    fn resolved_runs_match_brute_force_precedence() {
        const LIMIT: i32 = 80;
        let sizes = [0.0, 10.0, DEFAULT_ROW_HEIGHT, 40.0, 60.0];
        for seed in 1..=20_u64 {
            let mut state = seed;
            let mut records = Vec::with_capacity(200);
            for _ in 0..200 {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let first = 1 + (state % LIMIT as u64) as i32;
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let last = (first + (state % 12) as i32).min(LIMIT);
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                records.push((first, last, sizes[(state % 5) as usize]));
            }
            // First matching record wins for each index; default runs vanish.
            let mut expected: Vec<SizeRun> = Vec::new();
            for index in 1..=LIMIT {
                let size = records
                    .iter()
                    .find(|(first, last, _)| *first <= index && index <= *last)
                    .map_or(DEFAULT_ROW_HEIGHT, |record| record.2);
                if size == DEFAULT_ROW_HEIGHT {
                    continue;
                }
                if let Some(run) = expected.last_mut()
                    && run.last + 1 == index
                    && run.size == size
                {
                    run.last = index;
                } else {
                    expected.push(SizeRun {
                        first: index,
                        last: index,
                        size,
                    });
                }
            }
            assert_eq!(
                resolve(DEFAULT_ROW_HEIGHT, &records),
                expected,
                "seed {seed}"
            );
        }
    }

    #[test]
    fn default_runs_are_omitted_only_after_resolution() {
        let runs = resolve(
            DEFAULT_ROW_HEIGHT,
            &[(1, 1, 20.0), (2, 2, DEFAULT_ROW_HEIGHT), (3, 3, 20.0)],
        );
        assert_eq!(runs, [row_run(1, 1, 20.0), row_run(3, 3, 20.0)]);
    }

    #[test]
    fn invalid_sheets_sizes_and_runs_are_errors() {
        let model = UserModel::new_empty("invalid", "en", "UTC", "en").unwrap();
        assert_eq!(
            get_row_sizes(&model, SheetIndex::new(9)),
            Err(AxisSizeError::Sheet {
                sheet: SheetIndex::new(9)
            })
        );
        assert!(matches!(
            sizes(DEFAULT_ROW_HEIGHT, vec![row_run(3, 2, 10.0)]).to_run_axis(10),
            Err(AxisSizeError::InvalidRecord { .. })
        ));
        assert!(matches!(
            sizes(
                DEFAULT_ROW_HEIGHT,
                vec![row_run(1, 3, 10.0), row_run(3, 4, 20.0)]
            )
            .to_run_axis(10),
            Err(AxisSizeError::InvalidRecord { .. })
        ));
        assert!(matches!(
            sizes(DEFAULT_ROW_HEIGHT, vec![row_run(1, 1, f64::NAN)]).to_run_axis(10),
            Err(AxisSizeError::InvalidSize { .. })
        ));
        // Core rejects a run beyond the limit; the adapter restores the record.
        assert_eq!(
            sizes(DEFAULT_ROW_HEIGHT, vec![row_run(1, 11, 10.0)]).to_run_axis(10),
            Err(AxisSizeError::InvalidRecord {
                record: 0,
                first: 1,
                last: 11
            })
        );
    }

    #[test]
    fn axes_round_defaults_between_records_and_keep_prefix_sums() {
        let rows = sizes(
            DEFAULT_ROW_HEIGHT,
            vec![row_run(2, 3, 32.4), row_run(5, 5, 0.0)],
        );
        let axis = rows.to_run_axis(6).unwrap();
        assert_eq!(
            axis.runs(),
            [
                AxisRun {
                    first: 1,
                    last: 1,
                    extent: 25,
                    prefix: 0
                },
                AxisRun {
                    first: 2,
                    last: 3,
                    extent: 32,
                    prefix: 25
                },
                AxisRun {
                    first: 4,
                    last: 4,
                    extent: 25,
                    prefix: 89
                },
                AxisRun {
                    first: 5,
                    last: 5,
                    extent: 0,
                    prefix: 114
                },
                AxisRun {
                    first: 6,
                    last: 6,
                    extent: 25,
                    prefix: 114
                },
            ]
        );
        assert_eq!(axis.total_extent(), 139);
        assert_eq!(axis.extent_before(3), 57);
        assert_eq!(axis.extent_before(7), 139);
        assert_eq!(axis.extent(5), 0);
        assert_eq!(axis.extent(6), 25);
        // Equal adjacent extents combine into one run.
        let combined = sizes(DEFAULT_ROW_HEIGHT, vec![row_run(1, 2, 30.2)])
            .to_run_axis(3)
            .unwrap();
        assert_eq!(combined.runs()[0].last, 2);
        assert_eq!(combined.runs()[1].first, 3);
    }

    #[test]
    fn axes_skip_zero_runs_and_apply_end_limits() {
        let axis = sizes(
            DEFAULT_ROW_HEIGHT,
            vec![row_run(2, 4, 0.0), row_run(5, 6, 10.0), row_run(7, 7, 0.0)],
        )
        .to_run_axis(8)
        .unwrap();
        let window = ScrollAxisWindow::new(1, 8);
        assert_eq!(
            window.normalize(1, 0, &axis),
            iron_canvas_core::AxisScroll {
                first: 1,
                offset: 0
            }
        );
        assert_eq!(
            window.moved(1, 0, 25 + 10 + 1, &axis, 32),
            iron_canvas_core::AxisScroll {
                first: 6,
                offset: 1
            }
        );
        // E = 25 + 10*2 + 25, pane 32 -> max distance 38.
        assert_eq!(
            window.moved(1, 0, 1_000, &axis, 32),
            iron_canvas_core::AxisScroll {
                first: 6,
                offset: 3
            }
        );
        let position = ScrollPosition {
            first_cell: iron_canvas_core::CellCoord { row: 3, col: 1 },
            offset_x: 0,
            offset_y: 7,
        }
        .normalized(ScrollExtents::new(&axis, window, &axis, window));
        assert_eq!(position.first_cell.row, 5);
        assert_eq!(position.offset_y, 7);
    }

    #[test]
    fn worksheet_axes_observe_frozen_bands() {
        let rows = sizes(DEFAULT_ROW_HEIGHT, vec![row_run(1, 2, 40.4)]);
        let cols = sizes(DEFAULT_COLUMN_WIDTH, vec![row_run(1, 1, 100.0)]);
        let axes = WorksheetAxes::from_sizes(&rows, &cols).unwrap();
        assert_eq!(axes.scrolling_rows(2), axes.rows.total_extent() - 80);
        assert_eq!(axes.scrolling_columns(1), axes.cols.total_extent() - 100);
    }

    #[test]
    fn a_later_range_fills_gaps_between_earlier_records() {
        let mut records: Vec<_> = (2..=256)
            .step_by(2)
            .map(|index| (index, index, 40.0))
            .collect();
        records.push((1, 257, 20.0));
        let expected: Vec<_> = (1..=257)
            .map(|index| row_run(index, index, if index % 2 == 0 { 40.0 } else { 20.0 }))
            .collect();
        assert_eq!(resolve(DEFAULT_ROW_HEIGHT, &records), expected);
    }

    #[test]
    fn equal_sizes_join_at_record_boundaries() {
        assert_eq!(
            resolve(
                DEFAULT_ROW_HEIGHT,
                &[(3, 4, 40.0), (1, 2, 40.0), (4, 5, 40.0)]
            ),
            [row_run(1, 5, 40.0)]
        );
    }

    #[test]
    fn whole_axis_ranges_keep_terminal_sizes() {
        assert_eq!(
            resolve(DEFAULT_ROW_HEIGHT, &[(1, LAST_ROW, 0.0)]),
            [row_run(1, LAST_ROW, 0.0)]
        );
        assert_eq!(
            AxisSizes::resolve(
                DEFAULT_COLUMN_WIDTH,
                LAST_COLUMN,
                &[row_run(1, LAST_COLUMN, 180.0)]
            )
            .unwrap()
            .runs,
            [row_run(1, LAST_COLUMN, 180.0)]
        );
    }

    #[test]
    fn masked_records_still_require_valid_bounds_and_sizes() {
        for (first, last) in [(0, 1), (3, 2), (LAST_ROW, LAST_ROW + 1)] {
            assert_eq!(
                AxisSizes::resolve(
                    DEFAULT_ROW_HEIGHT,
                    LAST_ROW,
                    &[row_run(1, LAST_ROW, 20.0), row_run(first, last, 30.0)]
                ),
                Err(AxisSizeError::InvalidRecord {
                    record: 1,
                    first,
                    last
                })
            );
        }
        for size in [f64::NAN, f64::INFINITY, -1.0, f64::from(i32::MAX) + 1.0] {
            assert!(matches!(
                AxisSizes::resolve(
                    DEFAULT_ROW_HEIGHT,
                    LAST_ROW,
                    &[row_run(1, LAST_ROW, 20.0), row_run(1, 1, size)]
                ),
                Err(AxisSizeError::InvalidSize { record: 1, .. })
            ));
        }
    }

    #[test]
    fn record_count_is_bounded_before_resolution() {
        let records = vec![row_run(1, 1, 20.0); CONSTRUCTION_LIMIT + 1];
        assert_eq!(
            AxisSizes::resolve(DEFAULT_ROW_HEIGHT, LAST_ROW, &records),
            Err(AxisSizeError::Limit)
        );
    }

    #[test]
    fn worksheet_axes_read_current_model_sizes() {
        let mut model = UserModel::new_empty("axes", "en", "UTC", "en").unwrap();
        for row in 1..=40 {
            model
                .set_rows_height(0, row, row, f64::from(10 + row % 7))
                .unwrap();
        }
        for column in 1..=25 {
            model
                .set_columns_width(0, column, column, f64::from(5 + column % 5))
                .unwrap();
        }
        model.set_rows_hidden(0, 5, 9, true).unwrap();
        model.set_columns_hidden(0, 3, 3, true).unwrap();
        let axes = WorksheetAxes::from_model(&model, SheetIndex::new(0)).unwrap();
        for row in 1..=50 {
            assert_eq!(
                axes.rows.extent(row),
                model.get_row_height(0, row).unwrap().round() as i32
            );
        }
        for column in 1..=30 {
            assert_eq!(
                axes.cols.extent(column),
                model.get_column_width(0, column).unwrap().round() as i32
            );
        }
        model.set_rows_hidden(0, 5, 9, false).unwrap();
        model.set_columns_width(0, 3, 3, 12.5).unwrap();
        model.set_columns_hidden(0, 3, 3, false).unwrap();
        let changed = WorksheetAxes::from_model(&model, SheetIndex::new(0)).unwrap();
        assert_eq!(
            changed.rows.extent(5),
            model.get_row_height(0, 5).unwrap().round() as i32
        );
        assert_eq!(
            changed.cols.extent(3),
            model.get_column_width(0, 3).unwrap().round() as i32
        );
        assert_ne!(changed, axes);
    }

    #[test]
    fn stored_overlap_hidden_and_default_records_match_engine_getters() {
        use ironcalc_base::types::{Col, Row};
        let mut model = ironcalc_base::Model::new_empty("records", "en", "UTC", "en").unwrap();
        let sheet = model.workbook.worksheet_mut(0).unwrap();
        sheet.rows = vec![
            Row {
                r: 2,
                height: 20.0,
                custom_format: false,
                custom_height: false,
                s: 0,
                hidden: false,
            },
            Row {
                r: 2,
                height: 40.0,
                custom_format: false,
                custom_height: true,
                s: 0,
                hidden: false,
            },
            Row {
                r: 4,
                height: f64::NAN,
                custom_format: false,
                custom_height: true,
                s: 0,
                hidden: true,
            },
        ];
        sheet.cols = vec![
            Col {
                min: 3,
                max: 5,
                width: f64::NAN,
                custom_width: false,
                hidden: false,
                style: None,
            },
            Col {
                min: 2,
                max: 8,
                width: 20.0,
                custom_width: true,
                hidden: false,
                style: None,
            },
            Col {
                min: 10,
                max: 11,
                width: f64::NAN,
                custom_width: true,
                hidden: true,
                style: None,
            },
        ];
        let model = UserModel::from_model(model);
        let rows = get_row_sizes(&model, SheetIndex::new(0)).unwrap();
        let cols = get_column_sizes(&model, SheetIndex::new(0)).unwrap();
        for index in 1..=12 {
            assert_eq!(
                rows.size_at(index),
                model.get_row_height(0, index).unwrap(),
                "row {index}"
            );
            assert_eq!(
                cols.size_at(index),
                model.get_column_width(0, index).unwrap(),
                "column {index}"
            );
        }
        assert_eq!(rows.size_at(2), 31.25);
        assert_eq!(rows.size_at(4), 0.0);
        assert_eq!(cols.size_at(3), DEFAULT_COLUMN_WIDTH);
        assert_eq!(cols.size_at(6), 180.0);
        assert_eq!(cols.size_at(10), 0.0);
    }

    #[test]
    fn stored_empty_column_range_matches_the_individual_getter() {
        use ironcalc_base::types::Col;

        let mut model = ironcalc_base::Model::new_empty("records", "en", "UTC", "en").unwrap();
        model.workbook.worksheet_mut(0).unwrap().cols = vec![
            Col {
                min: 1,
                max: 1,
                width: 12.0,
                custom_width: true,
                hidden: false,
                style: None,
            },
            Col {
                min: 2,
                max: 1,
                width: 40.0,
                custom_width: true,
                hidden: false,
                style: None,
            },
            Col {
                min: 2,
                max: 3,
                width: 24.0,
                custom_width: true,
                hidden: false,
                style: None,
            },
        ];
        let model = UserModel::from_model(model);
        let axes = WorksheetAxes::from_model(&model, SheetIndex::new(0)).unwrap();
        for column in 1..=4 {
            let expected = model.get_column_width(0, column).unwrap().round() as i32;
            assert_eq!(axes.cols.extent(column), expected, "column {column}");
        }
    }
}
