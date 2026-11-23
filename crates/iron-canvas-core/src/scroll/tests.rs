use super::*;

/// Rounded extents for indices `1..=len`. Zero values represent hidden cells.
struct TestAxis(Vec<i32>);

impl AxisExtents for TestAxis {
    fn default_extent(&self) -> i32 {
        0
    }
    fn extent(&self, index: i32) -> i32 {
        usize::try_from(index - 1)
            .ok()
            .and_then(|index| self.0.get(index))
            .copied()
            .unwrap_or(0)
    }
    fn extent_before(&self, index: i32) -> i64 {
        let end = usize::try_from(index - 1).unwrap_or(0).min(self.0.len());
        self.0[..end].iter().map(|&extent| i64::from(extent)).sum()
    }
    fn total_extent(&self) -> i64 {
        self.0.iter().map(|&extent| i64::from(extent)).sum()
    }
    fn locate(&self, distance: i64, window: ScrollAxisWindow) -> Option<(i32, i32)> {
        if window.is_empty() || distance < 0 {
            return None;
        }
        let mut remaining = distance;
        for index in window.first..=window.last {
            let extent = i64::from(self.extent(index));
            if remaining < extent {
                return Some((index, remaining as i32));
            }
            remaining -= extent;
        }
        None
    }
}

fn window(first: i32, last: i32) -> ScrollAxisWindow {
    ScrollAxisWindow::new(first, last)
}

#[test]
fn crossing_a_boundary_forward_and_back_keeps_the_example_position() {
    let axis = TestAxis(vec![20, 30]);
    assert_eq!(
        window(1, 2).moved(1, 7, 15, &axis, 10),
        AxisScroll {
            first: 2,
            offset: 2
        }
    );
    assert_eq!(
        window(1, 2).moved(2, 2, -3, &axis, 10),
        AxisScroll {
            first: 1,
            offset: 19
        }
    );
}

#[test]
fn zero_sized_cells_are_skipped_in_both_directions() {
    let axis = TestAxis(vec![0, 0, 20, 0, 30]);
    assert_eq!(
        window(1, 5).normalize(1, 0, &axis),
        AxisScroll {
            first: 3,
            offset: 0
        }
    );
    assert_eq!(
        window(1, 5).normalize(5, 0, &axis),
        AxisScroll {
            first: 5,
            offset: 0
        }
    );
    assert_eq!(
        window(1, 5).moved(3, 0, -5, &axis, 10),
        AxisScroll {
            first: 3,
            offset: 0
        }
    );
    assert_eq!(
        window(1, 5).moved(3, 0, 25, &axis, 10),
        AxisScroll {
            first: 5,
            offset: 5
        }
    );
}

#[test]
fn empty_axes_keep_a_legal_first_index_and_zero_offset() {
    let axis = TestAxis(vec![0, 0, 0]);
    assert_eq!(
        window(1, 3).normalize(2, 9, &axis),
        AxisScroll {
            first: 1,
            offset: 0
        }
    );
    assert_eq!(
        window(1, 3).moved(2, 9, 100, &axis, 50),
        AxisScroll {
            first: 1,
            offset: 0
        }
    );
    // Every index is frozen: the window is empty and uses the last legal index.
    assert_eq!(
        ScrollAxisWindow::after_frozen(3, 3).normalize(9, 9, &axis),
        AxisScroll {
            first: 3,
            offset: 0
        }
    );
    assert_eq!(
        ScrollAxisWindow::after_frozen(3, 3).moved(1, 0, 100, &axis, 50),
        AxisScroll {
            first: 3,
            offset: 0
        }
    );
}

#[test]
fn distance_lookup_without_a_cell_returns_the_window_start() {
    let axis = RunAxis::from_runs(0, 3, &[]).unwrap();
    for window in [window(2, 3), ScrollAxisWindow::after_frozen(3, 3)] {
        assert_eq!(
            window.position_at_distance(9, &axis),
            AxisScroll {
                first: window.first,
                offset: 0,
            }
        );
    }
}

#[test]
fn scroll_window_stops_at_its_last_index() {
    let axis = RunAxis::from_runs(10, 10, &[]).unwrap();
    let window = window(3, 5);
    assert_eq!(window.scrolling_extent(&axis), 30);
    assert_eq!(axis.locate(30, window), Some((5, 9)));
    assert_eq!(
        window.clamp_end(5, 9, &axis, 20),
        AxisScroll {
            first: 4,
            offset: 0
        }
    );
}

#[test]
fn scroll_window_includes_the_largest_index() {
    let last = i32::MAX;
    let window = window(last, last);
    let default_axis = RunAxis::from_runs(10, last, &[]).unwrap();
    assert_eq!(window.scrolling_extent(&default_axis), 10);
    assert_eq!(default_axis.locate(9, window), Some((last, 9)));

    let run = ExtentRun {
        first: last,
        last,
        extent: 20,
    };
    let axis = RunAxis::from_runs(10, last, &[run]).unwrap();
    assert_eq!(window.scrolling_extent(&axis), 20);
    assert_eq!(axis.locate(19, window), Some((last, 19)));
    assert_eq!(
        RunAxis::from_runs(10, last, &[run, run]),
        Err(RunAxisError::InvalidRun { run: 1 })
    );

    let frozen = ScrollAxisWindow::after_frozen(last, last);
    assert!(frozen.is_empty());
    assert_eq!(frozen.scrolling_extent(&axis), 0);
    assert_eq!(
        frozen.position_at_distance(0, &axis),
        AxisScroll {
            first: last,
            offset: 0
        }
    );
    assert_eq!(
        frozen.normalize(last, 9, &axis),
        AxisScroll {
            first: last,
            offset: 0
        }
    );
}

#[test]
fn end_limit_keeps_the_last_cell_at_the_pane_edge() {
    let axis = TestAxis(vec![10; 10]);
    assert_eq!(
        window(1, 10).moved(1, 0, 1_000, &axis, 25),
        AxisScroll {
            first: 8,
            offset: 5
        }
    );
    assert_eq!(
        window(1, 10).clamp_end(10, 0, &axis, 25),
        AxisScroll {
            first: 8,
            offset: 5
        }
    );
    // A pane larger than the content keeps the first scrolling cell.
    assert_eq!(
        window(1, 10).moved(1, 0, 1_000, &axis, 200),
        AxisScroll {
            first: 1,
            offset: 0
        }
    );
    // A covering frozen band preserves the position.
    assert_eq!(
        window(1, 10).moved(4, 3, 1_000, &axis, 0),
        AxisScroll {
            first: 4,
            offset: 3
        }
    );
}

#[test]
fn frozen_window_starts_after_the_frozen_band() {
    let axis = TestAxis(vec![10; 10]);
    assert_eq!(
        ScrollAxisWindow::after_frozen(2, 10).moved(3, 0, -100, &axis, 25),
        AxisScroll {
            first: 3,
            offset: 0
        }
    );
    assert_eq!(
        ScrollAxisWindow::after_frozen(2, 10).clamp_end(10, 0, &axis, 25),
        AxisScroll {
            first: 8,
            offset: 5
        }
    );
    assert_eq!(
        ScrollAxisWindow::after_frozen(2, 10).scrolling_extent(&axis),
        80
    );
}

#[test]
fn large_offsets_clamp_without_overflow() {
    let axis = TestAxis(vec![i32::MAX, 10]);
    let result = window(1, 2).moved(1, i32::MAX - 1, i32::MAX, &axis, 10);
    assert!(result.first >= 1 && result.first <= 2);
    assert!(result.offset >= 0);
    assert_eq!(
        window(1, 2).moved(2, 0, i32::MIN, &axis, 10),
        AxisScroll {
            first: 1,
            offset: 0
        }
    );
}

#[test]
fn position_axes_move_independently() {
    let rows = TestAxis(vec![20, 30, 40]);
    let columns = TestAxis(vec![50, 60, 70]);
    let start = ScrollPosition::aligned(CellCoord { row: 1, col: 1 });
    let extents = ScrollExtents::new(&rows, window(1, 3), &columns, window(1, 3));
    let moved = start.moved(60, 35, extents, 120, 50);
    assert_eq!(moved.first_cell, CellCoord { row: 2, col: 2 });
    assert_eq!(moved.offset_y, 15);
    assert_eq!(moved.offset_x, 10);
    let normalized = moved.normalized(extents);
    assert_eq!(normalized, moved);
}

#[test]
fn run_axis_fills_gaps_and_keeps_prefix_sums() {
    let axis = RunAxis::from_runs(
        25,
        6,
        &[
            ExtentRun {
                first: 2,
                last: 3,
                extent: 32,
            },
            ExtentRun {
                first: 5,
                last: 5,
                extent: 0,
            },
        ],
    )
    .unwrap();

    assert_eq!(
        axis.runs(),
        [
            AxisRun {
                first: 1,
                last: 1,
                extent: 25,
                prefix: 0,
            },
            AxisRun {
                first: 2,
                last: 3,
                extent: 32,
                prefix: 25,
            },
            AxisRun {
                first: 4,
                last: 4,
                extent: 25,
                prefix: 89,
            },
            AxisRun {
                first: 5,
                last: 5,
                extent: 0,
                prefix: 114,
            },
            AxisRun {
                first: 6,
                last: 6,
                extent: 25,
                prefix: 114,
            },
        ]
    );
    assert_eq!(axis.total_extent(), 139);
    assert_eq!(axis.extent_before(3), 57);
    assert_eq!(axis.extent_before(7), 139);
    assert_eq!(axis.extent(5), 0);
    assert_eq!(axis.extent(6), 25);
}

#[test]
fn run_axis_matches_equivalent_explicit_extents() {
    let explicit = TestAxis(vec![25, 25, 50, 50, 25, 25]);
    let axis = RunAxis::from_runs(
        25,
        6,
        &[ExtentRun {
            first: 3,
            last: 4,
            extent: 50,
        }],
    )
    .unwrap();
    let windows = [
        window(1, 6),
        ScrollAxisWindow::after_frozen(2, 6),
        ScrollAxisWindow::after_frozen(6, 6),
    ];
    for window in windows {
        for first in 1..=6 {
            for offset in [0, 1, 24, 100] {
                assert_eq!(
                    window.normalize(first, offset, &explicit),
                    window.normalize(first, offset, &axis),
                    "{first} {offset} {window:?}"
                );
                assert_eq!(
                    window.moved(first, offset, 37, &explicit, 64),
                    window.moved(first, offset, 37, &axis, 64),
                    "{first} {offset} {window:?}"
                );
            }
        }
        assert_eq!(
            window.scrolling_extent(&explicit),
            window.scrolling_extent(&axis)
        );
    }
}

#[test]
fn run_axis_rejects_invalid_runs() {
    let run = |first, last, extent| ExtentRun {
        first,
        last,
        extent,
    };
    assert_eq!(
        RunAxis::from_runs(25, 10, &[run(3, 2, 10)]),
        Err(RunAxisError::InvalidRun { run: 0 })
    );
    assert_eq!(
        RunAxis::from_runs(25, 10, &[run(1, 2, 10), run(2, 3, 10)]),
        Err(RunAxisError::InvalidRun { run: 1 })
    );
    assert_eq!(
        RunAxis::from_runs(25, 10, &[run(1, 11, 10)]),
        Err(RunAxisError::InvalidRun { run: 0 })
    );
    assert_eq!(
        RunAxis::from_runs(25, 10, &[run(1, 2, -1)]),
        Err(RunAxisError::InvalidRun { run: 0 })
    );
    assert_eq!(
        RunAxis::from_runs(-1, 10, &[]),
        Err(RunAxisError::InvalidDefaultExtent)
    );
    assert_eq!(
        RunAxis::from_runs(25, 0, &[]),
        Err(RunAxisError::InvalidLimit)
    );
}
