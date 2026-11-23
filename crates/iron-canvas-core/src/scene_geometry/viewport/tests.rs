use super::super::sample_bands;
use super::*;

fn range(first_row: i32, first_col: i32, last_row: i32, last_col: i32) -> GridRange {
    GridRange {
        first: CellCoord {
            row: first_row,
            col: first_col,
        },
        last: CellCoord {
            row: last_row,
            col: last_col,
        },
    }
}

#[test]
fn autofill_handle_rect_wraps_the_range_corner() {
    let axis = || sample_bands(1, 5, 0, 0, 100, 0, |_| Ok::<_, ()>(20.0)).unwrap();
    let geometry = GridGeometry::new(
        PixelRect {
            top_left: Point::default(),
            width: 100,
            height: 100,
        },
        Point::default(),
        axis(),
        axis(),
    );
    let range = range(1, 1, 2, 2);
    assert_eq!(
        geometry.autofill_handle_rect(range, 6),
        Some(PixelRect {
            top_left: Point { x: 34, y: 34 },
            width: 6,
            height: 6,
        })
    );
}

#[test]
fn cell_bounds_skip_an_empty_frozen_band() {
    // Frozen rows 1-2 are hidden, so their band has no cells.
    let rows = sample_bands(1, 10, 2, 24, 50, 0, |i| {
        Ok::<_, ()>(if i <= 2 { 0.0 } else { 20.0 })
    })
    .unwrap();
    let columns = sample_bands(1, 10, 0, 48, 100, 0, |_| Ok::<_, ()>(30.0)).unwrap();
    let geometry = GridGeometry::new(
        PixelRect {
            top_left: Point::default(),
            width: 148,
            height: 74,
        },
        Point { x: 48, y: 24 },
        rows,
        columns,
    );
    assert_eq!(geometry.cell_bounds(), Some(range(3, 1, 5, 4)));
}

#[test]
fn cell_bounds_are_absent_without_a_visible_pane() {
    let geometry = GridGeometry::new(
        PixelRect {
            top_left: Point::default(),
            width: 100,
            height: 100,
        },
        Point::default(),
        Vec::new(),
        Vec::new(),
    );
    assert_eq!(geometry.cell_bounds(), None);
}

#[test]
fn fragments_do_not_invent_edges_at_freeze_or_viewport_clips() {
    let rows = sample_bands(5, 100, 1, 24, 90, 0, |_| Ok::<_, ()>(20.0)).unwrap();
    let columns = sample_bands(5, 100, 1, 48, 90, 0, |_| Ok::<_, ()>(20.0)).unwrap();
    let geometry = GridGeometry::new(
        PixelRect {
            top_left: Point { x: 0, y: 0 },
            width: 138,
            height: 114,
        },
        Point { x: 48, y: 24 },
        rows,
        columns,
    );
    let fragments = geometry.fragments(GridRange {
        first: CellCoord { row: 1, col: 1 },
        last: CellCoord { row: 9, col: 9 },
    });
    assert_eq!(fragments.len(), 4);
    assert_eq!(
        fragments[0].edges,
        Side::ALL.map(|side| matches!(side, Side::Left | Side::Top))
    );
    assert_eq!(fragments[3].edges, [false; 4]);
    assert_eq!(
        geometry.hit_test(Point { x: 137, y: 113 }),
        Some(GridHit::Cell(CellCoord { row: 8, col: 8 }))
    );
    assert_eq!(geometry.hit_test(Point { x: 138, y: 113 }), None);
}

#[test]
fn fragments_keep_edges_when_range_ends_in_hidden_row_and_column() {
    let sample_axis = || {
        sample_bands(1, 3, 0, 0, 100, 0, |index| {
            Ok::<_, ()>(if index == 3 { 0.0 } else { 20.0 })
        })
        .unwrap()
    };
    let geometry = GridGeometry::new(
        PixelRect {
            top_left: Point::default(),
            width: 100,
            height: 100,
        },
        Point::default(),
        sample_axis(),
        sample_axis(),
    );

    let fragments = geometry.fragments(GridRange {
        first: CellCoord { row: 1, col: 1 },
        last: CellCoord { row: 3, col: 3 },
    });

    assert_eq!(fragments.len(), 1);
    assert_eq!(fragments[0].rect.width, 40);
    assert_eq!(fragments[0].rect.height, 40);
    assert_eq!(fragments[0].edges, [true; 4]);
}

#[test]
fn hidden_boundary_cells_keep_edges_and_handle_at_exact_viewport_extent() {
    for frozen in [0, 4] {
        let sample = || {
            sample_bands(1, 4, frozen, 0, 40, 0, |index| {
                Ok::<_, ()>(if index >= 3 { 0.0 } else { 20.0 })
            })
            .unwrap()
        };
        let geometry = GridGeometry::new(
            PixelRect {
                top_left: Point::default(),
                width: 40,
                height: 40,
            },
            Point::default(),
            sample(),
            sample(),
        );
        let range = GridRange {
            first: CellCoord { row: 1, col: 1 },
            last: CellCoord { row: 4, col: 4 },
        };
        assert_eq!(geometry.fragments(range)[0].edges, [true; 4]);
        assert_eq!(
            geometry.autofill_handle(range),
            Some(Point { x: 40, y: 40 })
        );
    }
}

#[test]
fn autofill_handle_uses_visible_corner_when_range_ends_in_hidden_row_and_column() {
    let sample_axis = || {
        sample_bands(1, 3, 0, 0, 100, 0, |index| {
            Ok::<_, ()>(if index == 3 { 0.0 } else { 20.0 })
        })
        .unwrap()
    };
    let geometry = GridGeometry::new(
        PixelRect {
            top_left: Point::default(),
            width: 100,
            height: 100,
        },
        Point::default(),
        sample_axis(),
        sample_axis(),
    );

    assert_eq!(
        geometry.autofill_handle(GridRange {
            first: CellCoord { row: 1, col: 1 },
            last: CellCoord { row: 3, col: 3 },
        }),
        Some(Point { x: 40, y: 40 })
    );
}

#[test]
fn autofill_handle_is_absent_for_a_fully_hidden_range() {
    let sample_axis = || {
        sample_bands(1, 3, 0, 0, 100, 0, |index| {
            Ok::<_, ()>(if index == 3 { 0.0 } else { 20.0 })
        })
        .unwrap()
    };
    let geometry = GridGeometry::new(
        PixelRect {
            top_left: Point::default(),
            width: 100,
            height: 100,
        },
        Point::default(),
        sample_axis(),
        sample_axis(),
    );

    assert_eq!(
        geometry.autofill_handle(GridRange {
            first: CellCoord { row: 3, col: 3 },
            last: CellCoord { row: 3, col: 3 },
        }),
        None
    );
}

#[test]
fn queries_resolve_frozen_scroll_cells_and_the_scroll_pane() {
    let rows = sample_bands(5, 100, 1, 24, 80, 0, |_| Ok::<_, ()>(20.0)).unwrap();
    let columns = sample_bands(5, 100, 1, 48, 80, 0, |_| Ok::<_, ()>(20.0)).unwrap();
    // Frozen row 1 / col 1 at the origin, then scrolling cells from id 5.
    assert!(rows[0].frozen);
    assert!(!rows[1].frozen);
    let geometry = GridGeometry::new(
        PixelRect {
            top_left: Point { x: 0, y: 0 },
            width: 128,
            height: 104,
        },
        Point { x: 48, y: 24 },
        rows,
        columns,
    );
    let rect = |x, y| PixelRect {
        top_left: Point { x, y },
        width: 20,
        height: 20,
    };
    assert_eq!(geometry.cell_rect(1, 1), Some(rect(48, 24)));
    assert_eq!(geometry.cell_rect(1, 5), Some(rect(68, 24)));
    assert_eq!(geometry.cell_rect(5, 1), Some(rect(48, 44)));
    // Beyond the sampled extent and the address gap return `None`.
    assert_eq!(geometry.cell_rect(1, 50), None);
    assert_eq!(geometry.cell_rect(100, 100), None);
    assert_eq!(
        geometry.scroll_pane_rect(),
        PixelRect {
            top_left: Point { x: 68, y: 44 },
            width: 60,
            height: 60,
        }
    );
    assert_eq!(
        geometry.autofill_handle(GridRange {
            first: CellCoord { row: 5, col: 5 },
            last: CellCoord { row: 6, col: 6 },
        }),
        Some(Point { x: 108, y: 84 })
    );
    let forward = GridRange {
        first: CellCoord { row: 5, col: 5 },
        last: CellCoord { row: 6, col: 6 },
    };
    let backward = GridRange {
        first: forward.last,
        last: forward.first,
    };
    assert_eq!(geometry.fragments(backward), geometry.fragments(forward));
    assert_eq!(
        geometry.autofill_handle(backward),
        geometry.autofill_handle(forward)
    );
    assert_eq!(
        geometry.autofill_handle(GridRange {
            first: CellCoord { row: 1, col: 1 },
            last: CellCoord { row: 1, col: 50 },
        }),
        None
    );
    // Header edges resolve only inside their strip and hot zone.
    assert_eq!(
        geometry.resize_target(Point { x: 68, y: 10 }, 2),
        Some(GridResize::Column(1))
    );
    assert_eq!(geometry.resize_target(Point { x: 70, y: 10 }, 1), None);
    assert_eq!(
        geometry.resize_target(Point { x: 10, y: 44 }, 2),
        Some(GridResize::Row(1))
    );
    // The cell area is not a resize zone, and points outside bounds miss.
    assert_eq!(geometry.resize_target(Point { x: 68, y: 44 }, 2), None);
    assert_eq!(geometry.resize_target(Point { x: 200, y: 10 }, 2), None);
}

#[test]
fn fragments_mark_clipped_lead_edges_as_false() {
    let rows = sample_bands(5, 100, 0, 24, 20, 7, |_| Ok::<_, ()>(11.0)).unwrap();
    let columns = sample_bands(5, 100, 0, 40, 20, 9, |_| Ok::<_, ()>(13.0)).unwrap();
    let geometry = GridGeometry::new(
        PixelRect {
            top_left: Point::default(),
            width: 80,
            height: 60,
        },
        Point { x: 40, y: 24 },
        rows,
        columns,
    );
    let cell = CellCoord { row: 5, col: 5 };
    assert_eq!(
        geometry.cell_rect(5, 5),
        Some(PixelRect {
            top_left: Point { x: 31, y: 17 },
            width: 13,
            height: 11,
        })
    );
    let fragment = geometry
        .fragments(GridRange {
            first: cell,
            last: cell,
        })
        .into_iter()
        .next()
        .unwrap();
    assert_eq!((fragment.rect.left(), fragment.rect.top()), (40, 24));
    assert_eq!(
        fragment.edges,
        Side::ALL.map(|side| matches!(side, Side::Right | Side::Bottom))
    );
    assert_eq!(
        geometry.hit_test(Point { x: 41, y: 25 }),
        Some(GridHit::Cell(cell))
    );
}

#[test]
fn offsets_keep_four_panes_and_hit_each_combination() {
    let rows = sample_bands(5, 100, 2, 24, 80, 5, |index| {
        Ok::<_, ()>(if index <= 2 { 20.0 } else { 22.0 })
    })
    .unwrap();
    let columns = sample_bands(4, 100, 1, 40, 90, 7, |index| {
        Ok::<_, ()>(if index == 1 { 30.0 } else { 25.0 })
    })
    .unwrap();
    let geometry = GridGeometry::new(
        PixelRect {
            top_left: Point::default(),
            width: 130,
            height: 104,
        },
        Point { x: 40, y: 24 },
        rows,
        columns,
    );
    assert_eq!(geometry.panes.len(), 4);
    for (point, cell) in [
        (Point { x: 41, y: 25 }, CellCoord { row: 1, col: 1 }),
        (Point { x: 71, y: 25 }, CellCoord { row: 1, col: 4 }),
        (Point { x: 41, y: 65 }, CellCoord { row: 5, col: 1 }),
        (Point { x: 71, y: 65 }, CellCoord { row: 5, col: 4 }),
    ] {
        assert_eq!(geometry.hit_test(point), Some(GridHit::Cell(cell)));
    }
    let fragments = geometry.fragments(GridRange {
        first: CellCoord { row: 1, col: 1 },
        last: CellCoord { row: 6, col: 6 },
    });
    assert_eq!(fragments.len(), 4);
    assert!(fragments[0].edges[Side::Left.index()]);
    assert!(fragments[0].edges[Side::Top.index()]);
    assert!(!fragments[3].edges[Side::Left.index()]);
    assert!(!fragments[3].edges[Side::Top.index()]);
}

#[test]
fn a_resize_edge_behind_the_frozen_pane_cannot_win() {
    let columns = sample_bands(5, 100, 1, 20, 60, 10, |index| {
        Ok::<_, ()>(if index == 1 { 20.0 } else { 11.0 })
    })
    .unwrap();
    let rows = sample_bands(1, 100, 0, 24, 100, 0, |_| Ok::<_, ()>(20.0)).unwrap();
    let geometry = GridGeometry::new(
        PixelRect {
            top_left: Point::default(),
            width: 80,
            height: 124,
        },
        Point { x: 20, y: 24 },
        rows,
        columns,
    );
    // The frozen column ends at 40, but the pointer at 41 belongs to the
    // scrolling band. Its first cell ends at 41.
    assert_eq!(
        geometry.resize_target(Point { x: 41, y: 10 }, 1),
        Some(GridResize::Column(5))
    );
    assert_eq!(
        geometry.resize_target(Point { x: 40, y: 10 }, 1),
        Some(GridResize::Column(1))
    );
}

#[test]
fn frozen_band_that_fills_the_viewport_leaves_no_scroll_pane() {
    let rows = sample_bands(90, 100, 5, 24, 25, 0, |_| Ok::<_, ()>(20.0)).unwrap();
    let columns = sample_bands(90, 100, 5, 48, 25, 0, |_| Ok::<_, ()>(20.0)).unwrap();
    assert!(rows.iter().all(|b| b.frozen));
    let geometry = GridGeometry::new(
        PixelRect {
            top_left: Point { x: 0, y: 0 },
            width: 73,
            height: 49,
        },
        Point { x: 48, y: 24 },
        rows,
        columns,
    );
    assert_eq!(
        geometry.scroll_pane_rect(),
        PixelRect {
            top_left: Point { x: 73, y: 49 },
            width: 0,
            height: 0,
        }
    );
}
