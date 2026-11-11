use iron_canvas::{
    CanvasSession, HostIntent, RenderBackend, RenderError, RenderRequest, RevisionToken,
};
use iron_canvas_core::{
    CanvasTheme, CellCoord, PixelRect, Point,
    painter::TextMetrics,
    scene::{GridScene, Primitive},
    scene_geometry::{GridRange, GridResize},
};
use iron_canvas_export::SvgSceneBackend;
use iron_canvas_ironcalc::WorksheetViewport;
use ironcalc_base::UserModel;
use std::rc::{Rc, Weak};

struct FailingBackend {
    svg: SvgSceneBackend,
    fail_stage: bool,
    fail_commit: bool,
    stages: usize,
    pass_handles: Vec<Weak<[Primitive]>>,
}
impl RenderBackend for FailingBackend {
    type StagedFrame = String;
    type Error = &'static str;
    fn metrics(&self) -> &dyn TextMetrics {
        self.svg.metrics()
    }
    fn stage_frame(&mut self, scene: &GridScene) -> Result<String, Self::Error> {
        self.stages += 1;
        self.pass_handles = scene.passes.iter().map(Rc::downgrade).collect();
        if self.fail_stage {
            return Err("stage");
        }
        Ok(self.svg.stage_frame(scene).unwrap())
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
        sheet: 0,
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
fn errors_preserve_visible_svg_and_queries_while_releasing_commands() {
    let mut workbook = UserModel::new_empty("test", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "before").unwrap();
    let mut session = CanvasSession::new(FailingBackend {
        svg: SvgSceneBackend::new(),
        fail_stage: false,
        fail_commit: false,
        stages: 0,
        pass_handles: Vec::new(),
    });
    let mut request = request();
    request.overlays.selection_snapshot = Some(
        iron_canvas::SelectionSnapshot::for_active_cell(1, 0, 0, CellCoord { row: 1, col: 1 })
            .unwrap(),
    );
    session.render(&workbook, &request).unwrap();
    // Weak references detect command ownership without keeping the commands alive.
    assert!(
        session
            .backend()
            .pass_handles
            .iter()
            .all(|pass| pass.upgrade().is_none())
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
                .pass_handles
                .iter()
                .all(|pass| pass.upgrade().is_none())
        );
        assert_eq!(session.committed_frame(), committed.as_ref());
        assert_eq!(session.backend().svg.document(), Some(visible.as_str()));
    }
    session.backend_mut().fail_commit = false;
    // Clear selection ownership so this attempt reaches sheet preparation.
    request.overlays = Default::default();
    request.sheet = u32::MAX;
    request.viewport.width = 0;
    let stages = session.backend().stages;
    assert!(matches!(
        session.render(&workbook, &request),
        Err(RenderError::Preparation(_))
    ));
    assert_eq!(session.backend().stages, stages);
    assert_eq!(session.committed_frame(), committed.as_ref());
    assert_eq!(session.backend().svg.document(), Some(visible.as_str()));
    request.sheet = 0;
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
fn repeated_requests_prepare_and_stage_complete_frames() {
    let mut workbook = UserModel::new_empty("fresh", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "first").unwrap();
    workbook.set_user_input(0, 2, 2, "second").unwrap();
    let mut session = CanvasSession::new(FailingBackend {
        svg: SvgSceneBackend::new(),
        fail_stage: false,
        fail_commit: false,
        stages: 0,
        pass_handles: Vec::new(),
    });
    let request = request();
    let warm = session.render(&workbook, &request).unwrap();
    assert!(warm.extended_style_reads > 0, "{warm:?}");
    let warmed = session.backend().svg.document().unwrap().to_owned();
    let fresh = session.render(&workbook, &request).unwrap();
    assert_eq!(fresh.extended_style_reads, warm.extended_style_reads);
    assert_eq!(fresh.sequence, warm.sequence + 1);
    assert_eq!(session.backend().stages, 2);
    assert_eq!(session.backend().svg.document().unwrap(), warmed);
}

#[test]
fn edits_without_revision_changes_reach_the_next_frame() {
    let mut workbook = UserModel::new_empty("invalidate", "en", "UTC", "en").unwrap();
    workbook.set_user_input(0, 1, 1, "old").unwrap();
    let request = request();
    let mut session = CanvasSession::new(SvgSceneBackend::new());
    let warm = session.render(&workbook, &request).unwrap();
    assert!(warm.extended_style_reads > 0);
    assert!(session.backend().document().unwrap().contains("old"));

    // A request reads the current model even when its revision stays equal.
    workbook.set_user_input(0, 1, 1, "new").unwrap();
    let refreshed = session.render(&workbook, &request).unwrap();
    assert!(refreshed.extended_style_reads > 0);
    assert!(session.backend().document().unwrap().contains("new"));
    assert!(
        !session
            .backend()
            .document()
            .unwrap()
            .contains(">old</text>")
    );
}

#[test]
fn dimension_changes_without_revision_changes_reach_the_next_frame() {
    let mut workbook = UserModel::new_empty("axes", "en", "UTC", "en").unwrap();
    workbook.set_rows_height(0, 1, 40, 30.0).unwrap();
    workbook.set_columns_width(0, 1, 10, 50.0).unwrap();
    let request = request();
    let mut session = CanvasSession::new(SvgSceneBackend::new());
    session.render(&workbook, &request).unwrap();
    let first = session.cell_rect(1, 1).unwrap();
    assert_eq!((first.width, first.height), (50, 30));
    assert!(session.cell_rect(2, 2).is_some());

    // Each render reads current dimensions, including hidden rows and columns.
    workbook.set_rows_height(0, 1, 1, 42.0).unwrap();
    workbook.set_columns_width(0, 1, 1, 70.0).unwrap();
    workbook.set_rows_hidden(0, 2, 2, true).unwrap();
    workbook.set_columns_hidden(0, 2, 2, true).unwrap();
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
            sheet: 0,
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
            sheet: 0,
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
