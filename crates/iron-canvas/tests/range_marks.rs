use iron_canvas::{
    CanvasSession, FormulaOverlay, FormulaRefColor, FrameChange, OverlayState, RangeMark,
    RangeMarkStyle, RenderBackend, RenderError, RenderRequest, RevisionToken, SheetIndex,
};
use iron_canvas_core::{
    CanvasTheme, CellCoord,
    painter::TextMetrics,
    scene::{GridScene, Primitive},
    scene_geometry::GridRange,
};
use iron_canvas_export::SvgSceneBackend;
use iron_canvas_ironcalc::WorksheetViewport;
use ironcalc_base::{UserModel, expressions::types::Area};

fn range(r1: i32, c1: i32, r2: i32, c2: i32) -> GridRange {
    GridRange {
        first: CellCoord { row: r1, col: c1 },
        last: CellCoord { row: r2, col: c2 },
    }
}
fn mark(range: GridRange) -> RangeMark {
    RangeMark {
        sheet: 0,
        range,
        style: RangeMarkStyle::InspectionTint,
        color_index: 0,
    }
}
fn request() -> RenderRequest {
    RenderRequest {
        sheet: SheetIndex::new(0),
        revision: RevisionToken {
            workbook_id: 1,
            revision: 1,
        },
        viewport: WorksheetViewport::aligned(CellCoord { row: 4, col: 4 }, 460, 260),
        theme: CanvasTheme::light(),
        overlays: OverlayState::default(),
    }
}
fn workbook() -> UserModel<'static> {
    let mut model = UserModel::new_empty("marks", "en", "UTC", "en").unwrap();
    model.set_rows_height(0, 1, 30, 24.0).unwrap();
    model.set_columns_width(0, 1, 20, 60.0).unwrap();
    model.set_frozen_rows_count(0, 1).unwrap();
    model.set_frozen_columns_count(0, 1).unwrap();
    model.set_rows_hidden(0, 2, 2, true).unwrap();
    model.set_columns_hidden(0, 2, 2, true).unwrap();
    model
}
fn fills(scene: &GridScene, tint: &str) -> Vec<iron_canvas_core::PixelRect> {
    scene
        .passes
        .iter()
        .flat_map(|pass| pass.iter())
        .filter_map(|p| match p {
            Primitive::RectFill { rect, color } if color.as_ref() == tint => Some(*rect),
            _ => None,
        })
        .collect()
}

#[test]
fn marks_use_exact_fragments_across_freeze_hidden_axes_and_merges() {
    let mut model = workbook();
    model
        .merge_cells(&Area {
            sheet: 0,
            row: 4,
            column: 4,
            width: 4,
            height: 3,
        })
        .unwrap();
    let before = model.to_bytes();
    let mut request = request();
    request.overlays.range_marks = vec![
        mark(range(1, 1, 8, 8)),
        RangeMark {
            color_index: 1,
            ..mark(range(4, 4, 4, 4))
        },
    ];
    let mut session = CanvasSession::new(SvgSceneBackend::new());
    let candidate = session.prepare_frame(&model, &request).unwrap();
    let (layers, _) = candidate.layers().unwrap();
    let overlay = layers.overlay.clone();
    assert!(fills(layers.grid, &request.theme.inspection_tints[0]).is_empty());
    session.render_prepared(candidate).unwrap();
    assert_eq!(session.visible_fragments(range(1, 1, 8, 8)).len(), 4);
    assert_eq!(
        fills(&overlay, &request.theme.inspection_tints[0]),
        session
            .visible_fragments(range(1, 1, 8, 8))
            .iter()
            .map(|f| f.rect)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        fills(&overlay, &request.theme.inspection_tints[1]),
        session
            .visible_fragments(range(4, 4, 4, 4))
            .iter()
            .map(|f| f.rect)
            .collect::<Vec<_>>()
    );
    let expected_edges = session
        .visible_fragments(range(1, 1, 8, 8))
        .iter()
        .map(|fragment| fragment.edges.iter().filter(|edge| **edge).count() * 2)
        .collect::<Vec<_>>();
    let actual_edges = overlay
        .passes
        .iter()
        .flat_map(|pass| pass.iter())
        .filter_map(|primitive| match primitive {
            Primitive::StrokePath { path, color, .. }
                if color.as_ref() == request.theme.inspection_colors[0].as_ref() =>
            {
                Some(path.len())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(actual_edges, expected_edges);
    assert_eq!(model.to_bytes(), before);
}

#[test]
fn mark_only_frames_reuse_content_and_never_create_input_targets() {
    let model = workbook();
    let mut request = request();
    request.overlays.formula_references.push(FormulaOverlay {
        sheet: SheetIndex::new(0),
        range: range(5, 5, 6, 6),
        color: FormulaRefColor::new(2).unwrap(),
    });
    let mut session = CanvasSession::new(SvgSceneBackend::new());
    session.render(&model, &request).unwrap();
    let baseline = session.backend().document().unwrap().to_owned();
    let point = session.cell_rect(4, 4).unwrap().center();
    let before_hit = session.hit_test(point);
    let before_intent = session.pointer_intent(point, iron_canvas::PointerAction::Select);
    let formula_hit = session.formula_ref_hit_test(point, &[0]);
    request.overlays.range_marks = vec![mark(range(4, 4, 4, 4))];
    let candidate = session.prepare_frame(&model, &request).unwrap();
    let (layers, change) = candidate.layers().unwrap();
    assert_eq!(change, FrameChange::OverlayOnly);
    assert!(!fills(layers.overlay, &request.theme.inspection_tints[0]).is_empty());
    assert_eq!(
        session
            .render_prepared(candidate)
            .unwrap()
            .extended_style_reads,
        0
    );
    assert_eq!(session.hit_test(point), before_hit);
    assert_eq!(
        session.pointer_intent(point, iron_canvas::PointerAction::Select),
        before_intent
    );
    assert_eq!(session.formula_ref_hit_test(point, &[0]), formula_hit);
    request.overlays.range_marks.clear();
    assert_eq!(
        session
            .render(&model, &request)
            .unwrap()
            .extended_style_reads,
        0
    );
    assert_eq!(session.backend().document(), Some(baseline.as_str()));
}

#[test]
fn inspection_palette_changes_repaint_only_the_overlay() {
    let model = workbook();
    let mut request = request();
    request.overlays.range_marks.push(mark(range(4, 4, 7, 7)));
    let mut session = CanvasSession::new(SvgSceneBackend::new());
    session.render(&model, &request).unwrap();

    request.theme.inspection_colors[0] = "#123456".into();
    let recolored = session.prepare_frame(&model, &request).unwrap();
    let (layers, change) = recolored.layers().unwrap();
    assert_eq!(change, FrameChange::OverlayOnly);
    assert!(
        layers
            .overlay
            .passes
            .iter()
            .flat_map(|pass| pass.iter())
            .any(
                |p| matches!(p, Primitive::StrokePath { color, .. } if color.as_ref() == "#123456")
            )
    );
    session.render_prepared(recolored).unwrap();

    request.theme.inspection_tints[0] = "rgba(18,52,86,0.25)".into();
    let retinted = session.prepare_frame(&model, &request).unwrap();
    let (layers, change) = retinted.layers().unwrap();
    assert_eq!(change, FrameChange::OverlayOnly);
    assert!(!fills(layers.overlay, &request.theme.inspection_tints[0]).is_empty());
    session.render_prepared(retinted).unwrap();
    assert!(
        session
            .prepare_frame(&model, &request)
            .unwrap()
            .layers()
            .is_none()
    );
}

#[test]
fn invalid_other_sheet_marks_preserve_the_published_frame() {
    let model = workbook();
    let mut request = request();
    let mut session = CanvasSession::new(SvgSceneBackend::new());
    session.render(&model, &request).unwrap();
    let before = session.committed_frame().cloned();
    let pixels = session.backend().document().unwrap().to_owned();
    for bad in [
        RangeMark {
            sheet: 9,
            ..mark(range(4, 4, 5, 5))
        },
        mark(range(0, 1, 5, 5)),
        mark(range(1, 1, 1, 16385)),
    ] {
        request.overlays.range_marks = vec![bad];
        assert!(matches!(
            session.render(&model, &request),
            Err(RenderError::InvalidRangeMark { index: 0, .. })
        ));
        assert_eq!(session.committed_frame(), before.as_ref());
        assert_eq!(session.backend().document(), Some(pixels.as_str()));
    }
    request.overlays.range_marks = vec![mark(range(8, 8, 1, 1))];
    assert_eq!(session.render(&model, &request).unwrap().sequence, 2);
}

struct Failing {
    svg: SvgSceneBackend,
    fail_stage: bool,
    fail_commit: bool,
}
impl RenderBackend for Failing {
    type StagedFrame = String;
    type Error = &'static str;
    fn metrics(&self) -> &dyn TextMetrics {
        self.svg.metrics()
    }
    fn stage_frame(&mut self, scene: &GridScene) -> Result<String, Self::Error> {
        if self.fail_stage {
            Err("stage")
        } else {
            self.svg.stage_frame(scene).map_err(|_| "svg")
        }
    }
    fn commit_frame(&mut self, staged: String) -> Result<(), Self::Error> {
        if self.fail_commit {
            Err("commit")
        } else {
            self.svg.commit_frame(staged).map_err(|_| "svg")
        }
    }
}
#[test]
fn failed_clear_keeps_previous_marks_until_successful_publication() {
    let model = workbook();
    let mut request = request();
    request.overlays.range_marks = vec![mark(range(4, 4, 6, 6))];
    let mut session = CanvasSession::new(Failing {
        svg: SvgSceneBackend::new(),
        fail_stage: false,
        fail_commit: false,
    });
    session.render(&model, &request).unwrap();
    let before = session.committed_frame().cloned();
    let visible = session.backend().svg.document().unwrap().to_owned();
    request.overlays.range_marks.clear();
    for (stage, commit) in [(true, false), (false, true)] {
        session.backend_mut().fail_stage = stage;
        session.backend_mut().fail_commit = commit;
        assert!(session.render(&model, &request).is_err());
        assert_eq!(session.committed_frame(), before.as_ref());
        assert_eq!(session.backend().svg.document(), Some(visible.as_str()));
    }
    session.backend_mut().fail_commit = false;
    assert_eq!(session.render(&model, &request).unwrap().sequence, 2);
    assert_ne!(session.backend().svg.document(), Some(visible.as_str()));
}
