#[path = "support/selection.rs"]
mod test_selection;

#[path = "support/recording_backend.rs"]
mod recording_backend;
use recording_backend::RecordingBackend;

use std::cell::Cell;

use iron_canvas::{
    CanvasSession, OverlayState, RenderBackend, RenderRequest, RevisionToken, SheetIndex,
};
use iron_canvas_core::{
    CanvasTheme, CellCoord, painter::TextMetrics, scene::GridScene, scene_geometry::GridRange,
};
use iron_canvas_ironcalc::WorksheetViewport;
use ironcalc_base::{UserModel, expressions::types::Area};

// Measure each frame and inject publication failures without a drawing surface.
struct Backend {
    width: Cell<f64>,
    measurements: Cell<usize>,
    fail_commit: Cell<bool>,
}
impl Backend {
    fn new(width: f64) -> Self {
        Self {
            width: Cell::new(width),
            measurements: Cell::new(0),
            fail_commit: Cell::new(false),
        }
    }
}
impl TextMetrics for Backend {
    fn measure_text_width(&self, text: &str, _: &str) -> f64 {
        self.measurements.set(self.measurements.get() + 1);
        text.chars().count() as f64 * self.width.get()
    }
}
impl RenderBackend for Backend {
    type StagedFrame = ();
    type Error = &'static str;
    fn metrics(&self) -> &dyn TextMetrics {
        self
    }
    fn stage_frame(&mut self, _: &GridScene) -> Result<(), Self::Error> {
        Ok(())
    }
    fn commit_frame(&mut self, _: ()) -> Result<(), Self::Error> {
        if self.fail_commit.get() {
            return Err("commit failed");
        }
        Ok(())
    }
}

fn fixture() -> (UserModel<'static>, RenderRequest) {
    let mut model = UserModel::new_empty("frames", "en", "UTC", "en").unwrap();
    model.new_sheet().unwrap();
    for sheet in 0..2 {
        model
            .set_user_input(sheet, 1, 1, "a long text for line breaking")
            .unwrap();
        model
            .update_range_style(
                &Area {
                    sheet,
                    row: 1,
                    column: 1,
                    width: 1,
                    height: 1,
                },
                "alignment.wrap_text",
                "true",
            )
            .unwrap();
        model.set_rows_height(sheet, 1, 1, 80.0).unwrap();
        model
            .set_user_input(sheet, 2, 1, &format!("sheet {sheet}"))
            .unwrap();
    }
    let request = RenderRequest {
        sheet: SheetIndex::new(0),
        revision: RevisionToken {
            workbook_id: 1,
            revision: 0,
        },
        viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 400, 200),
        theme: CanvasTheme::light(),
        overlays: Default::default(),
    };
    (model, request)
}

// This comparison detects dependence on earlier session state.
// It is not an independent reference for compiler output.
fn assert_new_session(
    session: &CanvasSession<RecordingBackend<Backend>>,
    model: &UserModel<'_>,
    request: &RenderRequest,
) {
    let mut fresh = CanvasSession::new(RecordingBackend::new(Backend::new(
        session.backend().inner().width.get(),
    )));
    fresh.render(model, request).unwrap();
    let actual = &session.committed_frame().unwrap().worksheet;
    let expected = &fresh.committed_frame().unwrap().worksheet;
    assert_eq!(session.backend().scene(), fresh.backend().scene());
    assert_eq!(actual.geometry, expected.geometry);
    assert_eq!(actual.links, expected.links);
    assert_eq!(actual.merges, expected.merges);
    assert_eq!(actual.cell_count(), expected.cell_count());
    assert!(actual.cells().eq(expected.cells()));
    assert_eq!(
        session.hit_test(iron_canvas_core::Point { x: 100, y: 100 }),
        fresh.hit_test(iron_canvas_core::Point { x: 100, y: 100 })
    );
}

fn metadata_fixture() -> (UserModel<'static>, RenderRequest) {
    let (mut model, request) = fixture();
    // Metadata inside the viewport stays queryable.
    model
        .set_cell_link(
            0,
            2,
            2,
            ironcalc_base::types::Link::External {
                target: "https://visible.example".into(),
                tooltip: None,
            },
            None,
        )
        .unwrap();
    model
        .merge_cells(&Area {
            sheet: 0,
            row: 3,
            column: 1,
            width: 2,
            height: 1,
        })
        .unwrap();
    (model, request)
}

#[test]
fn frames_keep_offscreen_merge_anchors_and_linked_spill_sources() {
    let (mut model, mut request) = metadata_fixture();
    model.set_columns_width(0, 1, 20, 50.0).unwrap();
    model.set_rows_height(0, 1, 20, 24.0).unwrap();
    model.set_user_input(0, 3, 3, "merged anchor").unwrap();
    model
        .merge_cells(&Area {
            sheet: 0,
            row: 3,
            column: 3,
            width: 5,
            height: 5,
        })
        .unwrap();
    model
        .set_user_input(
            0,
            5,
            1,
            "=HYPERLINK(\"https://spill.example\",\"long linked text outside the viewport\")",
        )
        .unwrap();
    model.evaluate();
    let mut session = CanvasSession::new(RecordingBackend::new(Backend::new(6.0)));
    session.render(&model, &request).unwrap();
    request.viewport.scroll.first_cell = CellCoord { row: 5, col: 2 };
    session.render(&model, &request).unwrap();
    let current = &session.committed_frame().unwrap().worksheet;
    for coordinate in [CellCoord { row: 3, col: 3 }, CellCoord { row: 5, col: 1 }] {
        assert!(!current.cells().any(|cell| cell.coordinate == coordinate));
    }
    for label in ["merged anchor", "long linked text outside the viewport"] {
        assert!(session.backend().scene().passes.iter().flat_map(|pass| pass.iter()).any(|primitive| {
            matches!(primitive, iron_canvas_core::scene::Primitive::Text { text, .. } if text == label)
        }));
    }
    assert_new_session(&session, &model, &request);
}

#[test]
fn failed_metadata_publication_preserves_committed_data() {
    let (mut model, mut request) = metadata_fixture();
    let mut session = CanvasSession::new(RecordingBackend::new(Backend::new(6.0)));
    session.render(&model, &request).unwrap();
    let original = session.committed_frame().unwrap().clone();
    model
        .set_cell_link(
            0,
            2,
            2,
            ironcalc_base::types::Link::External {
                target: "https://changed.example".into(),
                tooltip: None,
            },
            None,
        )
        .unwrap();
    request.revision.revision += 1;
    session.backend().inner().fail_commit.set(true);
    assert!(session.render(&model, &request).is_err());
    assert_eq!(session.committed_frame(), Some(&original));
    session.backend().inner().fail_commit.set(false);
    let outcome = session.render(&model, &request).unwrap();
    assert_eq!(outcome.sequence, original.sequence + 1);
    let links = &session.committed_frame().unwrap().worksheet.links;
    assert!(
        matches!(&links[0].link, ironcalc_base::types::Link::External { target, .. } if target == "https://changed.example")
    );
    assert_new_session(&session, &model, &request);
}

#[test]
fn metadata_stays_correct_after_scroll_resize_and_theme_changes() {
    let (model, mut request) = metadata_fixture();
    let mut session = CanvasSession::new(RecordingBackend::new(Backend::new(6.0)));
    for change in 0..3 {
        match change {
            0 => request.viewport.scroll.first_cell.row += 1,
            1 => request.viewport.width += 30,
            _ => request.theme = CanvasTheme::dark(),
        }
        session.render(&model, &request).unwrap();
        let current = &session.committed_frame().unwrap().worksheet;
        assert_eq!(current.links.len(), 1);
        assert_eq!(current.merges.len(), 1);
        assert_new_session(&session, &model, &request);
    }
}

#[test]
fn formula_links_and_merges_update_after_revision_changes() {
    let (mut model, mut request) = metadata_fixture();
    model
        .set_user_input(0, 100, 2, "https://first.example")
        .unwrap();
    model
        .set_user_input(0, 3, 1, "=HYPERLINK(B100,\"label\")")
        .unwrap();
    let mut session = CanvasSession::new(RecordingBackend::new(Backend::new(6.0)));
    for target in ["https://first.example", "https://second.example", "=1/0"] {
        model.set_user_input(0, 100, 2, target).unwrap();
        model.evaluate();
        if target == "https://second.example" {
            model
                .unmerge_cells(&Area {
                    sheet: 0,
                    row: 3,
                    column: 1,
                    width: 2,
                    height: 1,
                })
                .unwrap();
        }
        request.revision.revision += 1;
        session.render(&model, &request).unwrap();
        let current = &session.committed_frame().unwrap().worksheet;
        let link = current
            .links
            .iter()
            .find(|link| link.row == 3 && link.column == 1);
        if target == "=1/0" {
            assert!(link.is_none());
        } else {
            assert!(
                matches!(&link.unwrap().link, ironcalc_base::types::Link::External { target: actual, .. } if actual == target)
            );
        }
        assert_eq!(
            current.merges.len(),
            usize::from(target == "https://first.example")
        );
        assert_new_session(&session, &model, &request);
    }
}

#[test]
fn an_unchanged_frame_reuses_its_prepared_grid() {
    let (model, request) = fixture();
    let mut session = CanvasSession::new(RecordingBackend::new(Backend::new(6.0)));
    session.render(&model, &request).unwrap();
    let first_calls = session.backend().inner().measurements.get();
    let scene = session.backend().scene().clone();
    let outcome = session.render(&model, &request).unwrap();
    assert!(outcome.grid_reused);
    assert_eq!(outcome.extended_style_reads, 0);
    assert!(first_calls > 1);
    // Reuse measures no text and stages no drawing.
    assert_eq!(session.backend().inner().measurements.get(), first_calls);
    assert_eq!(*session.backend().scene(), scene);
}

#[test]
fn invalidate_grid_rebuilds_text_after_a_metrics_change() {
    let (model, request) = fixture();
    let mut session = CanvasSession::new(RecordingBackend::new(Backend::new(3.0)));
    session.render(&model, &request).unwrap();
    let narrow = session.backend().scene().clone();
    session.backend().inner().width.set(14.0);
    session.invalidate_grid();
    session.render(&model, &request).unwrap();
    assert_ne!(*session.backend().scene(), narrow);
    assert_new_session(&session, &model, &request);
}

#[test]
fn failed_frame_does_not_publish_changed_metrics() {
    let (model, request) = fixture();
    let mut session = CanvasSession::new(RecordingBackend::new(Backend::new(3.0)));
    session.render(&model, &request).unwrap();
    let committed = session.committed_frame().unwrap().clone();
    let previous_scene = session.backend().scene().clone();
    session.backend().inner().width.set(14.0);
    session.invalidate_grid();
    session.backend().inner().fail_commit.set(true);
    assert!(session.render(&model, &request).is_err());
    assert_eq!(session.committed_frame(), Some(&committed));
    session.backend().inner().width.set(3.0);
    session.backend().inner().fail_commit.set(false);
    session.render(&model, &request).unwrap();
    assert_eq!(*session.backend().scene(), previous_scene);
}

#[test]
fn sheet_changes_prepare_current_content_and_metadata() {
    let (model, mut request) = metadata_fixture();
    let mut session = CanvasSession::new(RecordingBackend::new(Backend::new(6.0)));
    for sheet in [0, 1, 0] {
        request.sheet = SheetIndex::new(sheet);
        let measurements = session.backend().inner().measurements.get();
        let outcome = session.render(&model, &request).unwrap();
        assert!(outcome.extended_style_reads > 0);
        assert!(session.backend().inner().measurements.get() > measurements);
        let worksheet = &session.committed_frame().unwrap().worksheet;
        assert_eq!(worksheet.links.len(), usize::from(sheet == 0));
        assert_eq!(worksheet.merges.len(), usize::from(sheet == 0));
        assert_new_session(&session, &model, &request);
    }
}

#[test]
fn removing_an_overlay_restores_the_unmarked_scene() {
    let (model, mut request) = fixture();
    let mut session = CanvasSession::new(RecordingBackend::new(Backend::new(6.0)));
    session.render(&model, &request).unwrap();
    let plain = session.backend().scene().clone();
    request.overlays.selection_snapshot = Some(test_selection::snapshot(
        request.sheet_ref(),
        request.revision.revision,
        vec![GridRange {
            first: CellCoord { row: 1, col: 1 },
            last: CellCoord { row: 2, col: 2 },
        }],
        CellCoord { row: 1, col: 1 },
    ));
    session.render(&model, &request).unwrap();
    assert_ne!(*session.backend().scene(), plain);
    request.overlays = OverlayState::default();
    session.render(&model, &request).unwrap();
    assert_eq!(*session.backend().scene(), plain);
}

#[test]
fn empty_viewports_commit_without_cell_reads() {
    let (model, mut request) = fixture();
    request.viewport.width = 1;
    request.viewport.height = 1;
    let mut session = CanvasSession::new(RecordingBackend::new(Backend::new(6.0)));
    for sequence in 1..=2 {
        let outcome = session.render(&model, &request).unwrap();
        assert_eq!(outcome.cell_count, 0);
        assert_eq!(outcome.extended_style_reads, 0);
        assert_eq!(outcome.sequence, sequence);
    }
}
