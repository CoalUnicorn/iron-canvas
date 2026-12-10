#![cfg(not(target_arch = "wasm32"))]
#[path = "support/selection.rs"]
mod test_selection;
use iron_canvas::{CanvasSession, RenderBackend, RenderRequest, RevisionToken, SheetIndex};
use iron_canvas_core::{
    CanvasTheme, CellCoord, PixelRect, Point,
    painter::TextMetrics,
    scene::{FrameChange, FrameScene, GridScene, SceneBuilder},
    scene_geometry::GridRange,
};
use iron_canvas_ironcalc::WorksheetViewport;
use iron_canvas_native::NativeSceneBackend;
use ironcalc_base::{UserModel, expressions::types::Area};

#[test]
fn combined_and_retained_frames_keep_the_overlay_clip() {
    let viewport = PixelRect {
        top_left: Point::default(),
        width: 100,
        height: 40,
    };
    let overlay_clip = PixelRect {
        top_left: Point { x: 10, y: 5 },
        width: 20,
        height: 25,
    };
    let mut grid_builder = SceneBuilder::default();
    grid_builder.rect_fill(viewport, "#ffffff");
    let grid = GridScene {
        clip: viewport,
        passes: vec![grid_builder.finish()],
    };
    let mut overlay_builder = SceneBuilder::default();
    overlay_builder.rect_fill(viewport, "#ff0000");
    let overlay = GridScene {
        clip: overlay_clip,
        passes: vec![overlay_builder.finish()],
    };
    let frame = FrameScene {
        grid: &grid,
        overlay: &overlay,
    };

    let mut clipped = SceneBuilder::default();
    clipped.rect_fill(overlay_clip, "#ff0000");
    let mut expected = grid.clone();
    expected.passes.push(clipped.finish());
    let read_pixels = |backend: &NativeSceneBackend| {
        let mut pixels = Vec::new();
        backend
            .surface()
            .unwrap()
            .with_data(|data| pixels.extend_from_slice(data))
            .unwrap();
        pixels
    };
    let mut backend = NativeSceneBackend::new(1.0).unwrap();
    let staged = backend.stage_frame(&expected).unwrap();
    backend.commit_frame(staged).unwrap();
    let expected = read_pixels(&backend);

    let staged = backend.stage_frame(&frame.combined()).unwrap();
    backend.commit_frame(staged).unwrap();
    assert_eq!(read_pixels(&backend), expected);

    let staged = backend.stage_frame(&grid).unwrap();
    backend.commit_frame(staged).unwrap();
    let staged = backend
        .stage_layers(&frame, FrameChange::OverlayOnly)
        .unwrap();
    backend.commit_frame(staged).unwrap();
    assert_eq!(read_pixels(&backend), expected);
}

fn fixture() -> (UserModel<'static>, RenderRequest) {
    let mut m = UserModel::new_empty("complete frames", "en", "UTC", "en").unwrap();
    m.set_rows_height(0, 1, 100, 24.0).unwrap();
    m.set_columns_width(0, 1, 20, 80.0).unwrap();
    for r in 1..40 {
        for c in 1..8 {
            m.set_user_input(0, r, c, &format!("{r}-{c}")).unwrap();
        }
    }
    let r = RenderRequest {
        sheet: SheetIndex::new(0),
        revision: RevisionToken {
            workbook_id: 1,
            revision: 0,
        },
        viewport: WorksheetViewport::aligned(CellCoord { row: 1, col: 1 }, 640, 400),
        theme: CanvasTheme::light(),
        overlays: Default::default(),
    };
    (m, r)
}
fn pixels(s: &CanvasSession<NativeSceneBackend>) -> Vec<u8> {
    let mut bytes = Vec::new();
    s.backend()
        .surface()
        .unwrap()
        .with_data(|data| bytes.extend_from_slice(data))
        .unwrap();
    bytes
}
// A new session detects stale output from earlier frames.
// It does not provide an independent reference for compiler output.
fn compare(
    s: &CanvasSession<NativeSceneBackend>,
    m: &UserModel<'_>,
    r: &RenderRequest,
    scale: f64,
) {
    let mut fresh = CanvasSession::new(NativeSceneBackend::new(scale).unwrap());
    fresh.render(m, r).unwrap();
    let a = pixels(s);
    let b = pixels(&fresh);
    let differences = a.iter().zip(&b).filter(|(a, b)| a != b).count();
    assert_eq!(
        differences, 0,
        "frame pixels depend on earlier session state"
    );
}

#[test]
fn native_spill_matches_a_new_session_after_offscreen_source_and_blocker_edits() {
    for (scale, source_width) in [1.0, 1.25, 2.0]
        .into_iter()
        .flat_map(|scale| [1.0, 60.0].map(|width| (scale, width)))
    {
        let (mut model, mut request) = fixture();
        model
            .range_clear_all(&Area {
                sheet: 0,
                row: 1,
                column: 1,
                width: 20,
                height: 100,
            })
            .unwrap();
        model.set_columns_width(0, 1, 20, 60.0).unwrap();
        model.set_columns_width(0, 1, 1, source_width).unwrap();
        request.viewport.scroll.first_cell.col = 2;
        model
            .set_user_input(0, 4, 1, "Offscreen text extends across empty cells")
            .unwrap();
        let mut session = CanvasSession::new(NativeSceneBackend::new(scale).unwrap());
        session.render(&model, &request).unwrap();
        compare(&session, &model, &request, scale);
        let before = pixels(&session);
        model.set_user_input(0, 4, 2, "=\"\"").unwrap();
        request.revision.revision += 1;
        session.render(&model, &request).unwrap();
        compare(&session, &model, &request, scale);
        assert_ne!(pixels(&session), before);
        model
            .range_clear_contents(&Area {
                sheet: 0,
                row: 4,
                column: 2,
                width: 1,
                height: 1,
            })
            .unwrap();
        request.revision.revision += 1;
        session.render(&model, &request).unwrap();
        compare(&session, &model, &request, scale);
        assert_eq!(pixels(&session), before);
    }
}

#[path = "support/text_spill.rs"]
mod text_spill;

#[test]
fn native_spill_paints_over_fills_and_keeps_borders_after_style_changes() {
    for scale in [1.0, 1.25, 2.0] {
        let (mut model, mut request) = text_spill::fixture();
        let mut session = CanvasSession::new(NativeSceneBackend::new(scale).unwrap());
        session.render(&model, &request).unwrap();
        for color in ["#ffffff", "#00bfff", "#ffffff"] {
            text_spill::format(&mut model, color);
            request.revision.revision += 1;
            session.render(&model, &request).unwrap();
            compare(&session, &model, &request, scale);
            let before = pixels(&session);
            let cell = session.cell_rect(2, 2).unwrap();
            let stride = session.backend().surface().unwrap().stride() as usize;
            model.set_user_input(0, 2, 1, "").unwrap();
            request.revision.revision += 1;
            session.render(&model, &request).unwrap();
            compare(&session, &model, &request, scale);
            assert_ne!(
                text_spill::interior_pixels(&before, stride, cell, scale),
                text_spill::interior_pixels(&pixels(&session), stride, cell, scale),
                "text must reach the formatted destination at scale {scale}"
            );
            model.set_user_input(0, 2, 1, text_spill::TEXT).unwrap();
            request.revision.revision += 1;
            session.render(&model, &request).unwrap();
            compare(&session, &model, &request, scale);
            assert_eq!(pixels(&session), before);
        }
    }
}
#[test]
fn native_reuses_unchanged_requests_and_repaints_edits_and_scrolls() {
    for scale in [1.0, 1.25, 1.5] {
        let (mut model, mut request) = fixture();
        let mut s = CanvasSession::new(NativeSceneBackend::new(scale).unwrap());
        s.render(&model, &request).unwrap();
        let same = s.render(&model, &request).unwrap();

        // An unchanged request reuses the retained grid layer.
        assert!(same.grid_reused);
        assert_eq!(same.extended_style_reads, 0);

        for value in ["changed", "6-3", ""] {
            model.set_user_input(0, 6, 3, value).unwrap();
            request.revision.revision += 1;
            let result = s.render(&model, &request).unwrap();

            assert!(result.extended_style_reads > 0);
            compare(&s, &model, &request, scale);
        }
        for row in [2, 3, 2, 1] {
            request.viewport.scroll.first_cell.row = row;
            s.render(&model, &request).unwrap();
            compare(&s, &model, &request, scale);
        }
    }
}
#[test]
fn overlays_metrics_and_merges_repaint_complete_frames() {
    let (mut model, mut request) = fixture();
    let mut s = CanvasSession::new(NativeSceneBackend::new(1.25).unwrap());
    s.render(&model, &request).unwrap();
    request.overlays.selection_snapshot = Some(test_selection::snapshot(
        request.sheet_ref(),
        request.revision.revision,
        vec![GridRange {
            first: CellCoord { row: 4, col: 2 },
            last: CellCoord { row: 8, col: 5 },
        }],
        CellCoord { row: 5, col: 3 },
    ));
    let outcome = s.render(&model, &request).unwrap();
    // Overlay paint does not prepare or draw worksheet content.
    assert!(outcome.grid_reused);
    assert_eq!(outcome.extended_style_reads, 0);
    compare(&s, &model, &request, 1.25);
    request.overlays = Default::default();
    s.render(&model, &request).unwrap();
    compare(&s, &model, &request, 1.25);

    s.render(&model, &request).unwrap();
    for row in 2..5 {
        for col in 2..4 {
            model.set_user_input(0, row, col, "").unwrap();
        }
    }
    model
        .merge_cells(&Area {
            sheet: 0,
            row: 2,
            column: 2,
            width: 2,
            height: 3,
        })
        .unwrap();
    request.revision.revision += 1;
    s.render(&model, &request).unwrap();
    compare(&s, &model, &request, 1.25);
}

#[path = "support/text_wrap.rs"]
mod text_wrap;

#[test]
fn native_unicode_wrap_and_autofit_match_a_new_session_after_font_changes() {
    use iron_canvas_core::scene::RenderBackend;
    for scale in [1.0, 1.25, 2.0] {
        let (mut model, mut request) = text_wrap::fixture();
        let mut session = CanvasSession::new(NativeSceneBackend::new(scale).unwrap());
        text_wrap::fit(&mut model, session.backend().metrics());
        session.render(&model, &request).unwrap();
        compare(&session, &model, &request, scale);
        for step in 0..6 {
            text_wrap::update(&mut model, step);
            text_wrap::fit(&mut model, session.backend().metrics());
            request.revision.revision += 1;
            session.render(&model, &request).unwrap();
            compare(&session, &model, &request, scale);
        }

        session.render(&model, &request).unwrap();
        compare(&session, &model, &request, scale);
    }
}

/// Records the layer decision of each staged frame and can fail a commit.
struct LayerBackend {
    inner: NativeSceneBackend,
    changes: Vec<FrameChange>,
    fail_commit: bool,
}
impl LayerBackend {
    fn new(scale: f64) -> Self {
        Self {
            inner: NativeSceneBackend::new(scale).unwrap(),
            changes: Vec::new(),
            fail_commit: false,
        }
    }
    fn pixels(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        self.inner
            .surface()
            .unwrap()
            .with_data(|data| bytes.extend_from_slice(data))
            .unwrap();
        bytes
    }
    fn stride(&self) -> usize {
        self.inner.surface().unwrap().stride() as usize
    }
}
impl RenderBackend for LayerBackend {
    type StagedFrame = <NativeSceneBackend as RenderBackend>::StagedFrame;
    type Error = &'static str;
    fn metrics(&self) -> &dyn TextMetrics {
        self.inner.metrics()
    }
    fn stage_frame(&mut self, scene: &GridScene) -> Result<Self::StagedFrame, Self::Error> {
        self.inner.stage_frame(scene).map_err(|_| "stage")
    }
    fn stage_layers(
        &mut self,
        frame: &FrameScene<'_>,
        change: FrameChange,
    ) -> Result<Self::StagedFrame, Self::Error> {
        self.changes.push(change);
        self.inner.stage_layers(frame, change).map_err(|_| "stage")
    }
    fn commit_frame(&mut self, staged: Self::StagedFrame) -> Result<(), Self::Error> {
        if self.fail_commit {
            return Err("commit");
        }
        self.inner.commit_frame(staged).map_err(|_| "commit")
    }
}

fn fresh_pixels(model: &UserModel<'_>, request: &RenderRequest, scale: f64) -> Vec<u8> {
    let mut fresh = CanvasSession::new(LayerBackend::new(scale));
    fresh.render(model, request).unwrap();
    fresh.backend().pixels()
}

fn cells(r1: i32, c1: i32, r2: i32, c2: i32) -> GridRange {
    GridRange {
        first: CellCoord { row: r1, col: c1 },
        last: CellCoord { row: r2, col: c2 },
    }
}

#[test]
fn overlay_changes_reuse_grid_pixels_and_match_a_fresh_frame() {
    let (model, request) = fixture();
    let mut session = CanvasSession::new(LayerBackend::new(1.0));
    let selected_range = cells(4, 2, 8, 5);
    let mut selected = request.clone();
    selected.overlays.selection_snapshot = Some(test_selection::snapshot(
        request.sheet_ref(),
        request.revision.revision,
        vec![selected_range],
        CellCoord { row: 5, col: 3 },
    ));

    session.render(&model, &request).unwrap();
    assert_eq!(session.backend().changes, [FrameChange::Full]);
    let base = session.backend().pixels();

    // Adding overlay paint stages the overlay layer only.
    session.backend_mut().changes.clear();
    let outcome = session.render(&model, &selected).unwrap();
    assert_eq!(session.backend().changes, [FrameChange::OverlayOnly]);
    assert_eq!(outcome.extended_style_reads, 0);
    assert!(outcome.grid_reused);
    let painted = session.backend().pixels();
    assert_ne!(painted, base);
    assert_eq!(painted, fresh_pixels(&model, &selected, 1.0));

    // Moving the selection keeps the grid layer and replaces the overlay.
    let mut moved = selected.clone();
    moved.overlays.selection_snapshot = Some(test_selection::snapshot(
        request.sheet_ref(),
        request.revision.revision,
        vec![cells(10, 2, 12, 4)],
        CellCoord { row: 11, col: 3 },
    ));
    session.backend_mut().changes.clear();
    session.render(&model, &moved).unwrap();
    assert_eq!(session.backend().changes, [FrameChange::OverlayOnly]);
    let moved_pixels = session.backend().pixels();
    assert_ne!(moved_pixels, painted);
    assert_eq!(moved_pixels, fresh_pixels(&model, &moved, 1.0));

    // Overlay colours belong to the overlay layer.
    let mut recoloured = moved.clone();
    recoloured.theme.selection_color = "#FF8800".into();
    recoloured.theme.selection_fill = "rgba(255,136,0,0.2)".into();
    session.backend_mut().changes.clear();
    session.render(&model, &recoloured).unwrap();
    assert_eq!(session.backend().changes, [FrameChange::OverlayOnly]);
    assert_ne!(session.backend().pixels(), moved_pixels);
    assert_eq!(
        session.backend().pixels(),
        fresh_pixels(&model, &recoloured, 1.0)
    );

    // Removing the overlay returns the grid-only frame.
    session.backend_mut().changes.clear();
    session.render(&model, &request).unwrap();
    assert_eq!(session.backend().changes, [FrameChange::OverlayOnly]);
    assert_eq!(session.backend().pixels(), base);
}

#[test]
fn grid_inputs_stage_a_full_frame() {
    let (mut model, mut request) = fixture();
    let mut session = CanvasSession::new(LayerBackend::new(1.0));
    session.render(&model, &request).unwrap();

    // A content revision prepares and draws the grid again.
    model.set_user_input(0, 1, 1, "changed").unwrap();
    request.revision.revision += 1;
    session.backend_mut().changes.clear();
    let outcome = session.render(&model, &request).unwrap();
    assert_eq!(session.backend().changes, [FrameChange::Full]);
    assert!(!outcome.grid_reused);
    assert!(outcome.extended_style_reads > 0);

    // Viewport and grid colour changes also rebuild the grid.
    for change in 0..2 {
        match change {
            0 => request.viewport.width += 40,
            _ => request.theme.cell_bg = "#F4F4F4".into(),
        }
        session.backend_mut().changes.clear();
        session.render(&model, &request).unwrap();
        assert_eq!(session.backend().changes, [FrameChange::Full]);
    }

    // An overlay colour change alone keeps the grid layer.
    request.theme.selection_color = "#FF8800".into();
    request.overlays.selection_snapshot = Some(test_selection::snapshot(
        request.sheet_ref(),
        request.revision.revision,
        vec![cells(3, 3, 5, 5)],
        CellCoord { row: 4, col: 4 },
    ));
    session.backend_mut().changes.clear();
    let outcome = session.render(&model, &request).unwrap();
    assert_eq!(session.backend().changes, [FrameChange::OverlayOnly]);
    assert_eq!(outcome.extended_style_reads, 0);
}

#[test]
fn merged_active_cell_keeps_grid_pixels_at_fractional_scales() {
    for scale in [1.0, 1.25, 1.5] {
        let (mut model, mut request) = fixture();
        for row in 3..=4 {
            for col in 3..=4 {
                model.set_user_input(0, row, col, "").unwrap();
            }
        }
        model
            .merge_cells(&Area {
                sheet: 0,
                row: 3,
                column: 3,
                width: 2,
                height: 2,
            })
            .unwrap();
        request.revision.revision += 1;
        let mut session = CanvasSession::new(LayerBackend::new(scale));
        session.render(&model, &request).unwrap();
        let base = session.backend().pixels();
        let stride = session.backend().stride();

        request.overlays.selection_snapshot = Some(test_selection::snapshot(
            request.sheet_ref(),
            request.revision.revision,
            vec![cells(2, 2, 5, 5)],
            CellCoord { row: 3, col: 3 },
        ));
        session.backend_mut().changes.clear();
        session.render(&model, &request).unwrap();
        assert_eq!(session.backend().changes, [FrameChange::OverlayOnly]);
        assert_eq!(
            session.backend().pixels(),
            fresh_pixels(&model, &request, scale)
        );

        // The selected merged block keeps the grid pixels of the base frame.
        let merged = session.visible_fragments(cells(3, 3, 4, 4))[0].rect;
        assert_eq!(
            text_spill::interior_pixels(&base, stride, merged, scale),
            text_spill::interior_pixels(&session.backend().pixels(), stride, merged, scale),
            "the active merged cell keeps its grid pixels at scale {scale}"
        );
    }
}

#[test]
fn failed_overlay_update_keeps_pixels_queries_and_reuse() {
    let (model, mut request) = fixture();
    let mut session = CanvasSession::new(LayerBackend::new(1.0));
    session.render(&model, &request).unwrap();
    let base = session.backend().pixels();
    let frame = session.committed_frame().cloned();

    request.overlays.selection_snapshot = Some(test_selection::snapshot(
        request.sheet_ref(),
        request.revision.revision,
        vec![cells(4, 2, 8, 5)],
        CellCoord { row: 5, col: 3 },
    ));
    session.backend_mut().changes.clear();
    session.backend_mut().fail_commit = true;
    assert!(session.render(&model, &request).is_err());
    assert_eq!(session.backend().changes, [FrameChange::OverlayOnly]);
    assert_eq!(session.backend().pixels(), base);
    assert_eq!(session.committed_frame(), frame.as_ref());

    // The retained grid layer still serves the next overlay update.
    session.backend_mut().fail_commit = false;
    session.backend_mut().changes.clear();
    let outcome = session.render(&model, &request).unwrap();
    assert_eq!(outcome.sequence, frame.unwrap().sequence + 1);
    assert_eq!(session.backend().changes, [FrameChange::OverlayOnly]);
    assert_eq!(outcome.extended_style_reads, 0);
    assert_ne!(session.backend().pixels(), base);
}
