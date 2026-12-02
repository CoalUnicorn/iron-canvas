use iron_canvas::{
    CanvasSession, FrameChange, FrameScene, HostIntent, RenderBackend, RenderError, RenderRequest,
    RevisionToken, SheetIndex, SheetRef,
};
use iron_canvas_core::{
    CanvasTheme, CellCoord, PixelRect, Point,
    painter::{FontMetrics, TextMetrics},
    scene::{GridScene, Primitive},
    scene_geometry::{GridRange, GridResize},
};
use iron_canvas_export::SvgSceneBackend;
use iron_canvas_ironcalc::{WorksheetViewport, autofit::AutoFitError};
use ironcalc_base::UserModel;
use std::rc::{Rc, Weak};

/// Count width measurements and keep the SVG backend behavior.
struct CountingMetricsBackend {
    svg: SvgSceneBackend,
    measurements: std::cell::Cell<usize>,
}
impl TextMetrics for CountingMetricsBackend {
    fn font_metrics(&self, font_css: &str) -> Option<FontMetrics> {
        self.svg.metrics().font_metrics(font_css)
    }
    fn measure_text_width(&self, text: &str, font_css: &str) -> f64 {
        self.measurements.set(self.measurements.get() + 1);
        self.svg.metrics().measure_text_width(text, font_css)
    }
}
impl RenderBackend for CountingMetricsBackend {
    type StagedFrame = String;
    type Error = <SvgSceneBackend as RenderBackend>::Error;
    fn metrics(&self) -> &dyn TextMetrics {
        self
    }
    fn stage_frame(&mut self, scene: &GridScene) -> Result<String, Self::Error> {
        self.svg.stage_frame(scene)
    }
    fn commit_frame(&mut self, staged: String) -> Result<(), Self::Error> {
        self.svg.commit_frame(staged)
    }
}

struct FailingBackend {
    svg: SvgSceneBackend,
    fail_stage: bool,
    fail_commit: bool,
    stages: usize,
    grid_passes: Vec<Weak<[Primitive]>>,
    overlay_passes: Vec<Weak<[Primitive]>>,
}
impl RenderBackend for FailingBackend {
    type StagedFrame = String;
    type Error = &'static str;
    fn metrics(&self) -> &dyn TextMetrics {
        self.svg.metrics()
    }
    fn stage_frame(&mut self, scene: &GridScene) -> Result<String, Self::Error> {
        Ok(self.svg.stage_frame(scene).unwrap())
    }
    fn stage_layers(
        &mut self,
        frame: &FrameScene<'_>,
        _: FrameChange,
    ) -> Result<String, Self::Error> {
        self.stages += 1;
        // Weak references detect command ownership without keeping the
        // commands alive. Grid commands stay with the retained grid layer;
        // overlay commands end with the attempt.
        self.grid_passes = frame.grid.passes.iter().map(Rc::downgrade).collect();
        self.overlay_passes = frame.overlay.passes.iter().map(Rc::downgrade).collect();
        if self.fail_stage {
            return Err("stage");
        }
        Ok(self.svg.stage_frame(&frame.combined()).unwrap())
    }
    fn commit_frame(&mut self, staged: String) -> Result<(), Self::Error> {
        if self.fail_commit {
            return Err("commit");
        }
        self.svg.commit_frame(staged).unwrap();
        Ok(())
    }
}
fn request() -> RenderRequest {
    RenderRequest {
        sheet: SheetIndex::new(0),
        revision: RevisionToken {
            workbook_id: 1,
            revision: 1,
        },
        viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 200, 80),
        theme: CanvasTheme::light(),
        overlays: Default::default(),
    }
}

#[test]
fn external_presentation_publishes_only_the_current_candidate() {
    let mut workbook = UserModel::new_empty("test", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "before").unwrap();
    let mut session = CanvasSession::new(FailingBackend {
        svg: SvgSceneBackend::new(),
        fail_stage: false,
        fail_commit: false,
        stages: 0,
        grid_passes: Vec::new(),
        overlay_passes: Vec::new(),
    });
    let mut request = request();
    session.render(&workbook, &request).unwrap();
    let old = session.committed_frame().cloned();

    workbook.set_user_input(0, 1, 1, "after").unwrap();
    request.revision.revision += 1;
    let failed = session.prepare_frame(&workbook, &request).unwrap();
    let stale = session.prepare_frame(&workbook, &request).unwrap();
    let candidate = session.prepare_frame(&workbook, &request).unwrap();
    assert_eq!(session.committed_frame(), old.as_ref());
    assert!(matches!(
        session.present_external_frame(failed, |_| Err("presentation failed")),
        Err(RenderError::Backend("presentation failed"))
    ));
    assert_eq!(session.committed_frame(), old.as_ref());
    session
        .present_external_frame(candidate, |_| Ok(()))
        .unwrap();
    assert!(matches!(
        session.present_external_frame(stale, |_| panic!("stale candidate presented")),
        Err(RenderError::StaleCandidate)
    ));
    assert_eq!(
        session.committed_frame().unwrap().revision,
        request.revision
    );

    session.invalidate_output();
    let fallback = session.prepare_frame(&workbook, &request).unwrap();
    assert!(fallback.layers().is_some());
    assert!(session.render_prepared(fallback).unwrap().grid_reused);
    assert!(session.backend().svg.document().unwrap().contains("after"));
}

#[test]
fn font_invalidation_rejects_a_candidate_before_presentation() {
    let workbook = UserModel::new_empty("test", "en", "UTC", "en").unwrap();
    let mut session = CanvasSession::new(SvgSceneBackend::new());
    let candidate = session.prepare_frame(&workbook, &request()).unwrap();
    session.invalidate_grid();
    assert!(matches!(
        session.present_external_frame(candidate, |_| panic!("invalidated candidate presented")),
        Err(RenderError::StaleCandidate)
    ));
    assert!(session.committed_frame().is_none());
}

#[test]
fn sheet_reorder_at_the_same_index_prepares_a_new_grid() {
    let mut workbook = UserModel::new_empty("test", "en", "UTC", "en").unwrap();
    workbook.new_sheet().unwrap();
    workbook.set_user_input(0, 1, 1, "first sheet").unwrap();
    workbook.set_user_input(1, 1, 1, "second sheet").unwrap();
    let mut session = CanvasSession::new(SvgSceneBackend::new());
    let request = request();
    session.render(&workbook, &request).unwrap();
    let first_sheet = session.committed_frame().unwrap().sheet_id;

    workbook.move_sheet(0, 1).unwrap();
    let candidate = session.prepare_frame(&workbook, &request).unwrap();
    assert_ne!(candidate.frame().sheet_id, first_sheet);
    assert_eq!(candidate.layers().unwrap().1, FrameChange::Full);
    session.render_prepared(candidate).unwrap();
    assert!(
        session
            .backend()
            .document()
            .unwrap()
            .contains("second sheet")
    );
}
#[test]
fn errors_preserve_visible_svg_and_queries_and_release_overlay_commands() {
    let mut workbook = UserModel::new_empty("test", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "before").unwrap();
    let mut session = CanvasSession::new(FailingBackend {
        svg: SvgSceneBackend::new(),
        fail_stage: false,
        fail_commit: false,
        stages: 0,
        grid_passes: Vec::new(),
        overlay_passes: Vec::new(),
    });
    let mut request = request();
    request.overlays.selection_snapshot = Some(
        iron_canvas::SelectionSnapshot::for_active_cell(
            SheetRef::new(1, SheetIndex::new(0)),
            0,
            CellCoord { row: 1, col: 1 },
        )
        .unwrap(),
    );
    session.render(&workbook, &request).unwrap();
    // Overlay commands end with the attempt. The retained grid layer keeps its
    // commands so an overlay change can reuse its pixels.
    assert!(
        session
            .backend()
            .overlay_passes
            .iter()
            .all(|pass| pass.upgrade().is_none())
    );
    assert!(
        session
            .backend()
            .grid_passes
            .iter()
            .any(|pass| pass.upgrade().is_some())
    );
    let committed = session.committed_frame().cloned();
    let visible = session.backend().svg.document().unwrap().to_owned();
    workbook.set_user_input(0, 1, 1, "after").unwrap();
    request.revision.revision += 1;
    for (stage, commit) in [(true, false), (false, true)] {
        session.backend_mut().fail_stage = stage;
        session.backend_mut().fail_commit = commit;
        assert!(matches!(
            session.render(&workbook, &request),
            Err(RenderError::Backend(_))
        ));
        assert!(
            session
                .backend()
                .overlay_passes
                .iter()
                .all(|pass| pass.upgrade().is_none())
        );
        assert_eq!(session.committed_frame(), committed.as_ref());
        assert_eq!(session.backend().svg.document(), Some(visible.as_str()));
    }
    session.backend_mut().fail_commit = false;
    // Clear selection ownership so this attempt reaches sheet preparation.
    request.overlays = Default::default();
    request.sheet = SheetIndex::new(u32::MAX);
    request.viewport.width = 0;
    let stages = session.backend().stages;
    assert!(matches!(
        session.render(&workbook, &request),
        Err(RenderError::Preparation(_))
    ));
    assert_eq!(session.backend().stages, stages);
    assert_eq!(session.committed_frame(), committed.as_ref());
    assert_eq!(session.backend().svg.document(), Some(visible.as_str()));
    request.sheet = SheetIndex::new(0);
    request.viewport.width = 200;
    assert_eq!(session.render(&workbook, &request).unwrap().sequence, 2);
    assert!(session.backend().svg.document().unwrap().contains("after"));
    assert_ne!(session.committed_frame(), committed.as_ref());
}

#[test]
fn revision_theme_and_workbook_replacement_recompile_visible_content() {
    let mut workbook = UserModel::new_empty("first", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "=Z100").unwrap();
    workbook.set_user_input(0, 100, 26, "17").unwrap();
    let mut session = CanvasSession::new(SvgSceneBackend::new());
    let mut request = request();
    session.render(&workbook, &request).unwrap();
    assert!(session.backend().document().unwrap().contains(">17</text>"));
    workbook.set_user_input(0, 100, 26, "23").unwrap();
    request.revision.revision += 1;
    request.theme.default_text_color = "#654321".into();
    session.render(&workbook, &request).unwrap();
    assert!(session.backend().document().unwrap().contains(">23</text>"));
    assert!(session.backend().document().unwrap().contains("#654321"));
    let mut replacement = UserModel::new_empty("replacement", "en", "UTC", "en").unwrap();
    replacement.set_user_input(0, 1, 1, "new workbook").unwrap();
    request.revision = RevisionToken {
        workbook_id: 2,
        revision: 0,
    };
    session.render(&replacement, &request).unwrap();
    assert!(
        session
            .backend()
            .document()
            .unwrap()
            .contains("new workbook")
    );
    assert_eq!(
        session.committed_frame().unwrap().revision,
        request.revision
    );
}

#[test]
fn unchanged_requests_reuse_the_retained_grid_layer() {
    let mut workbook = UserModel::new_empty("fresh", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "first").unwrap();
    workbook.set_user_input(0, 2, 2, "second").unwrap();
    let mut session = CanvasSession::new(FailingBackend {
        svg: SvgSceneBackend::new(),
        fail_stage: false,
        fail_commit: false,
        stages: 0,
        grid_passes: Vec::new(),
        overlay_passes: Vec::new(),
    });
    let request = request();
    let warm = session.render(&workbook, &request).unwrap();
    assert!(warm.extended_style_reads > 0, "{warm:?}");
    let warmed = session.backend().svg.document().unwrap().to_owned();
    let fresh = session.render(&workbook, &request).unwrap();
    assert!(fresh.grid_reused);
    assert_eq!(fresh.extended_style_reads, 0);
    assert_eq!(fresh.sequence, warm.sequence + 1);
    // An identical request stages nothing.
    assert_eq!(session.backend().stages, 1);
    assert_eq!(session.backend().svg.document().unwrap(), warmed);
}

#[test]
fn header_changes_publish_with_the_grid() {
    let workbook = UserModel::new_empty("headers", "en", "UTC", "en").unwrap();
    let mut session = CanvasSession::new(FailingBackend {
        svg: SvgSceneBackend::new(),
        fail_stage: false,
        fail_commit: false,
        stages: 0,
        grid_passes: Vec::new(),
        overlay_passes: Vec::new(),
    });
    let mut request = request();
    session.render(&workbook, &request).unwrap();
    let visible_rect = session.cell_rect(1, 1).unwrap();
    let visible_svg = session.backend().svg.document().unwrap().to_owned();
    let stale = session.prepare_frame(&workbook, &request).unwrap();

    session.set_show_headers(false);
    assert!(matches!(
        session.render_prepared(stale),
        Err(RenderError::StaleCandidate)
    ));
    session.backend_mut().fail_commit = true;
    assert!(matches!(
        session.render(&workbook, &request),
        Err(RenderError::Backend("commit"))
    ));
    assert_eq!(session.cell_rect(1, 1), Some(visible_rect));
    assert_eq!(session.backend().svg.document().unwrap(), visible_svg);

    session.backend_mut().fail_commit = false;
    let hidden = session.prepare_frame(&workbook, &request).unwrap();
    assert!(matches!(hidden.layers(), Some((_, FrameChange::Full))));
    session.render_prepared(hidden).unwrap();
    assert_eq!(
        session.cell_rect(1, 1).unwrap().top_left,
        Point { x: 0, y: 0 }
    );

    request.overlays.clipboard = Some(GridRange {
        first: CellCoord { row: 1, col: 2 },
        last: CellCoord { row: 2, col: 2 },
    });
    let overlay = session.prepare_frame(&workbook, &request).unwrap();
    assert!(matches!(
        overlay.layers(),
        Some((_, FrameChange::OverlayOnly))
    ));
    session.render_prepared(overlay).unwrap();

    session.set_show_headers(true);
    request.overlays.clipboard = None;
    let restored = session.prepare_frame(&workbook, &request).unwrap();
    assert!(matches!(restored.layers(), Some((_, FrameChange::Full))));
    session.render_prepared(restored).unwrap();
    assert_eq!(session.cell_rect(1, 1), Some(visible_rect));
    assert_eq!(session.backend().svg.document().unwrap(), visible_svg);
}

#[test]
fn revision_changes_and_invalidation_prepare_new_content() {
    let mut workbook = UserModel::new_empty("invalidate", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "old").unwrap();
    let mut request = request();
    let mut session = CanvasSession::new(SvgSceneBackend::new());
    let warm = session.render(&workbook, &request).unwrap();
    assert!(warm.extended_style_reads > 0);
    assert!(session.backend().document().unwrap().contains("old"));

    // An edit without a revision change keeps the retained grid layer.
    workbook.set_user_input(0, 1, 1, "new").unwrap();
    let reused = session.render(&workbook, &request).unwrap();
    assert!(reused.grid_reused);
    assert_eq!(reused.extended_style_reads, 0);
    assert!(
        session
            .backend()
            .document()
            .unwrap()
            .contains(">old</text>")
    );

    // A revision change prepares the current content.
    request.revision.revision += 1;
    let refreshed = session.render(&workbook, &request).unwrap();
    assert!(!refreshed.grid_reused);
    assert!(refreshed.extended_style_reads > 0);
    assert!(
        session
            .backend()
            .document()
            .unwrap()
            .contains(">new</text>")
    );
    assert!(
        !session
            .backend()
            .document()
            .unwrap()
            .contains(">old</text>")
    );

    // Invalidation prepares again without a revision change.
    workbook.set_user_input(0, 1, 1, "forced").unwrap();
    session.invalidate_grid();
    let forced = session.render(&workbook, &request).unwrap();
    assert!(!forced.grid_reused);
    assert!(forced.extended_style_reads > 0);
    assert!(
        session
            .backend()
            .document()
            .unwrap()
            .contains(">forced</text>")
    );
}

#[test]
fn dimension_changes_require_a_revision_change_or_invalidation() {
    let mut workbook = UserModel::new_empty("axes", "en", "UTC", "en").unwrap();
    workbook.set_rows_height(0, 1, 40, 30.0).unwrap();
    workbook.set_columns_width(0, 1, 10, 50.0).unwrap();
    let mut request = request();
    let mut session = CanvasSession::new(SvgSceneBackend::new());
    session.render(&workbook, &request).unwrap();
    let first = session.cell_rect(1, 1).unwrap();
    assert_eq!((first.width, first.height), (50, 30));
    assert!(session.cell_rect(2, 2).is_some());

    // An unchanged request keeps the committed geometry.
    workbook.set_rows_height(0, 1, 1, 42.0).unwrap();
    workbook.set_columns_width(0, 1, 1, 70.0).unwrap();
    workbook.set_rows_hidden(0, 2, 2, true).unwrap();
    workbook.set_columns_hidden(0, 2, 2, true).unwrap();
    let reused = session.render(&workbook, &request).unwrap();
    assert!(reused.grid_reused);
    let unchanged = session.cell_rect(1, 1).unwrap();
    assert_eq!((unchanged.width, unchanged.height), (50, 30));
    assert!(session.cell_rect(2, 2).is_some());

    // A revision change reads current dimensions, including hidden rows and columns.
    request.revision.revision += 1;
    session.render(&workbook, &request).unwrap();
    let changed = session.cell_rect(1, 1).unwrap();
    assert_eq!((changed.width, changed.height), (70, 42));
    assert_eq!(changed.top_left, first.top_left);
    assert!(session.cell_rect(2, 1).is_none());
    assert!(session.cell_rect(1, 2).is_none());
    let next = session.cell_rect(3, 3).unwrap();
    assert_eq!(
        next.top_left,
        Point {
            x: changed.right(),
            y: changed.bottom(),
        }
    );

    // Invalidation also reads them without a revision change.
    workbook.set_rows_height(0, 1, 1, 44.0).unwrap();
    session.invalidate_grid();
    session.render(&workbook, &request).unwrap();
    assert_eq!(session.cell_rect(1, 1).unwrap().height, 44);
}

#[test]
fn committed_frame_exposes_cell_rects_scroll_pane_and_autofill_handle() {
    let mut workbook = UserModel::new_empty("test", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "x").unwrap();
    workbook.set_frozen_rows_count(0, 1).unwrap();
    workbook.set_frozen_columns_count(0, 1).unwrap();
    let mut request = request();
    request.viewport = WorksheetViewport::aligned(CellCoord { row: 4, col: 4 }, 400, 300);
    let mut session = CanvasSession::new(SvgSceneBackend::new());
    // No committed frame: every geometry query is empty.
    assert!(session.cell_rect(1, 1).is_none());
    assert!(session.scroll_pane_rect().is_none());
    assert!(session.committed_viewport().is_none());

    session.render(&workbook, &request).unwrap();
    assert_eq!(session.committed_viewport(), Some(request.viewport));

    let frozen = session.cell_rect(1, 1).expect("frozen cell");
    let scroll = session.cell_rect(4, 4).expect("scrolling cell");
    let pane = session.scroll_pane_rect().expect("committed scroll pane");
    // The frozen cell sits up-left of the scroll pane's near edge.
    assert!(frozen.right() <= pane.left());
    assert!(frozen.bottom() <= pane.top());
    // The first scrolling cell aligns with the pane's near edge.
    assert_eq!((scroll.left(), scroll.top()), (pane.left(), pane.top()));

    let range = GridRange {
        first: CellCoord { row: 4, col: 4 },
        last: CellCoord { row: 5, col: 5 },
    };
    let last = session.cell_rect(5, 5).expect("range last cell");
    assert_eq!(
        session.autofill_handle(range),
        Some(Point {
            x: last.right(),
            y: last.bottom(),
        })
    );
    // A cell beyond the sampled panes yields no handle.
    assert_eq!(
        session.autofill_handle(GridRange {
            first: CellCoord { row: 1, col: 1 },
            last: CellCoord { row: 1, col: 9999 },
        }),
        None
    );
    let corner = session.autofill_handle(range).expect("handle corner");
    assert_eq!(
        session.autofill_handle_rect(range),
        Some(PixelRect {
            top_left: Point {
                x: corner.x - iron_canvas::AUTOFILL_HANDLE_PX,
                y: corner.y - iron_canvas::AUTOFILL_HANDLE_PX,
            },
            width: iron_canvas::AUTOFILL_HANDLE_PX,
            height: iron_canvas::AUTOFILL_HANDLE_PX,
        })
    );
    // A column-header edge at the frozen column's trailing edge resizes it.
    assert_eq!(
        session.resize_target(
            Point {
                x: frozen.right(),
                y: 1,
            },
            2
        ),
        Some(GridResize::Column(1))
    );
    assert_eq!(
        session.resize_intent(
            Point {
                x: frozen.right(),
                y: 1,
            },
            144,
        ),
        Some(HostIntent::ResizeColumn {
            sheet: SheetIndex::new(0),
            column: 1,
            pixels: 144,
        })
    );
    // The cell body is not a resize zone.
    assert_eq!(session.resize_target(scroll.top_left, 2), None);
    assert_eq!(session.resize_intent(scroll.top_left, 144), None);
    assert_eq!(
        session.resize_intent(
            Point {
                x: 1,
                y: frozen.bottom()
            },
            0
        ),
        Some(HostIntent::ResizeRow {
            sheet: SheetIndex::new(0),
            row: 1,
            pixels: 0
        })
    );
    assert_eq!(
        session.resize_intent(
            Point {
                x: 1,
                y: frozen.bottom()
            },
            -1
        ),
        None
    );

    // The committed scroll origin is the requested origin after freeze clamp.
    assert_eq!(session.scroll_origin(), Some(CellCoord { row: 4, col: 4 }));
    // A target already on screen does not scroll; a far one moves the origin.
    assert_eq!(session.scroll_to_show(&workbook, 5, 5), None);
    let (row, col) = session
        .scroll_to_show(&workbook, 60, 60)
        .expect("far target");
    assert!(row > 4 && col > 4);
    // A target inside a frozen band never moves the origin.
    assert_eq!(session.scroll_to_show(&workbook, 1, 1), None);

    // Auto-fit measures the committed sheet with the backend's text metrics.
    let width = session
        .fit_column_width(&workbook, 1, 1, 1)
        .expect("fit width");
    assert!(width.is_some_and(|w| w > 0.0));
    let height = session
        .fit_row_height(&workbook, 1, 1, 1)
        .expect("fit height");
    assert!(height.is_some_and(|h| h > 0.0));
    // An empty column has nothing to fit to.
    assert_eq!(
        session
            .fit_column_width(&workbook, 50, 1, 1)
            .expect("empty"),
        None
    );
}

#[test]
fn scroll_to_show_realigns_a_partly_hidden_first_cell() {
    let workbook = UserModel::new_empty("test", "en", "UTC", "en").unwrap();
    let mut session = CanvasSession::new(SvgSceneBackend::new());
    let mut request = request();
    for (offset_x, offset_y) in [(5, 0), (0, 5), (5, 5)] {
        request.viewport.scroll.offset_x = offset_x;
        request.viewport.scroll.offset_y = offset_y;
        session.render(&workbook, &request).unwrap();
        let pane = session.scroll_pane_rect().unwrap();
        let cell = session.cell_rect(1, 1).unwrap();
        assert_eq!(pane.left() - cell.left(), offset_x);
        assert_eq!(pane.top() - cell.top(), offset_y);
        let (row, col) = session.scroll_to_show(&workbook, 1, 1).unwrap();
        assert_eq!((row, col), (1, 1));

        let mut aligned = request.clone();
        aligned.viewport.scroll = iron_canvas_core::ScrollPosition::aligned(CellCoord { row, col });
        session.render(&workbook, &aligned).unwrap();
        assert_eq!(session.scroll_to_show(&workbook, 1, 1), None);
    }
}

#[test]
fn scroll_to_show_keeps_a_cell_visible_at_the_trailing_edge() {
    let mut workbook = UserModel::new_empty("test", "en", "UTC", "en").unwrap();
    workbook.set_rows_height(0, 1, 3, 24.0).unwrap();
    let mut session = CanvasSession::new(SvgSceneBackend::new());
    let mut request = request();
    request.viewport.height = 65;
    session.render(&workbook, &request).unwrap();
    assert_eq!(session.scroll_to_show(&workbook, 2, 1), Some((2, 1)));

    request.viewport.scroll.offset_y = 8;
    session.render(&workbook, &request).unwrap();
    let pane = session.scroll_pane_rect().unwrap();
    let cell = session.cell_rect(2, 1).unwrap();
    assert!(cell.top() >= pane.top() && cell.bottom() <= pane.bottom());
    assert_eq!(session.scroll_to_show(&workbook, 2, 1), None);

    // Realigning the clipped column also clears the row offset.
    request.viewport.scroll.offset_x = 5;
    session.render(&workbook, &request).unwrap();
    assert_eq!(session.scroll_to_show(&workbook, 2, 1), Some((2, 1)));
}

#[test]
fn live_measurements_follow_the_committed_sheet_after_reorder() {
    let mut workbook = UserModel::new_empty("test", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "Measured text").unwrap();
    workbook.set_rows_height(0, 1, 60, 8.0).unwrap();
    workbook.new_sheet().unwrap();

    let mut session = CanvasSession::new(SvgSceneBackend::new());
    session.render(&workbook, &request()).unwrap();
    let width = session.fit_column_width(&workbook, 1, 1, 1).unwrap();
    let height = session.fit_row_height(&workbook, 1, 1, 1).unwrap();
    let origin = session.scroll_to_show(&workbook, 60, 1).unwrap();
    assert!(width.is_some());
    assert!(height.is_some());

    workbook.move_sheet(0, 1).unwrap();
    assert_eq!(session.fit_column_width(&workbook, 1, 1, 1), Ok(width));
    assert_eq!(session.fit_row_height(&workbook, 1, 1, 1), Ok(height));
    assert_eq!(session.scroll_to_show(&workbook, 60, 1), Some(origin));
}

#[test]
fn live_measurements_fail_after_deleting_the_committed_sheet() {
    let mut workbook = UserModel::new_empty("test", "en", "UTC", "en").unwrap();
    workbook.new_sheet().unwrap();
    workbook.set_user_input(1, 1, 1, "Other sheet").unwrap();

    let mut session = CanvasSession::new(SvgSceneBackend::new());
    session.render(&workbook, &request()).unwrap();
    workbook.delete_sheet(0).unwrap();

    assert_eq!(
        session.fit_column_width(&workbook, 1, 1, 1),
        Err(AutoFitError::Sheet)
    );
    assert_eq!(
        session.fit_row_height(&workbook, 1, 1, 1),
        Err(AutoFitError::Sheet)
    );
    assert_eq!(session.scroll_to_show(&workbook, 60, 1), None);
}

#[test]
fn row_header_width_is_measured_once_per_session() {
    let workbook = UserModel::new_empty("header", "en", "UTC", "en").unwrap();
    let mut session = CanvasSession::new(CountingMetricsBackend {
        svg: SvgSceneBackend::new(),
        measurements: std::cell::Cell::new(0),
    });
    let mut request = request();
    session.set_show_headers(false);
    session
        .scrollable_pane(
            &workbook,
            request.sheet,
            request.viewport.width,
            request.viewport.height,
        )
        .unwrap();
    session.render(&workbook, &request).unwrap();
    assert_eq!(session.backend().measurements.get(), 0);

    session.set_show_headers(true);
    session.render(&workbook, &request).unwrap();
    // A new viewport prepares again but reuses the measured label width.
    request.viewport = WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 220, 90);
    session.render(&workbook, &request).unwrap();
    assert_eq!(session.backend().measurements.get(), 1);
    session.set_show_headers(false);
    session.render(&workbook, &request).unwrap();
    session.set_show_headers(true);
    session.render(&workbook, &request).unwrap();
    assert_eq!(session.backend().measurements.get(), 1);
    // A font or display-scale change must measure the new width.
    session.invalidate_grid();
    session.render(&workbook, &request).unwrap();
    assert_eq!(session.backend().measurements.get(), 2);
}
