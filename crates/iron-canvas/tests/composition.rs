#[path = "support/selection.rs"]
mod test_selection;

#[path = "support/recording_backend.rs"]
mod recording_backend;
use recording_backend::RecordingBackend;

use iron_canvas::{
    CanvasSession, FormulaOverlay, FormulaRefColor, FormulaRefHit, HostIntent, OverlayState,
    PointerAction, RefCorner, RefZone, RenderBackend, RenderRequest, RevisionToken,
    SELECTION_LIMIT, SheetIndex, SheetRef,
};
use iron_canvas_core::{
    CanvasTheme, CellCoord, Point, Side,
    painter::TextMetrics,
    scene::{GridScene, Primitive},
    scene_geometry::{GridHit, GridRange},
};
use iron_canvas_export::{PdfSceneBackend, SvgSceneBackend};
use iron_canvas_ironcalc::WorksheetViewport;
use ironcalc_base::{
    UserModel,
    expressions::types::Area,
    types::{BorderItem, BorderStyle, Color, Link},
};
fn coord(row: i32, col: i32) -> CellCoord {
    CellCoord { row, col }
}
fn range(r1: i32, c1: i32, r2: i32, c2: i32) -> GridRange {
    GridRange {
        first: coord(r1, c1),
        last: coord(r2, c2),
    }
}
fn request() -> RenderRequest {
    RenderRequest {
        sheet: SheetIndex::new(0),
        revision: RevisionToken {
            workbook_id: 1,
            revision: 1,
        },
        viewport: WorksheetViewport::aligned(coord(5, 5), 400, 220),
        theme: CanvasTheme::light(),
        overlays: OverlayState::default(),
    }
}
fn workbook() -> UserModel<'static> {
    let mut w = UserModel::new_empty("M2", "en", "UTC", "en").unwrap();
    w.set_rows_height(0, 1, 20, 24.0).unwrap();
    w.set_columns_width(0, 1, 20, 60.0).unwrap();
    w.set_frozen_rows_count(0, 2).unwrap();
    w.set_frozen_columns_count(0, 2).unwrap();
    w.set_rows_hidden(0, 2, 2, true).unwrap();
    w.set_columns_hidden(0, 2, 2, true).unwrap();
    w
}

fn selection_fill_count(scene: &GridScene, theme: &CanvasTheme, point: Point) -> usize {
    scene
        .passes
        .iter()
        .flat_map(|pass| pass.iter())
        .filter(|primitive| {
            matches!(
                primitive,
                Primitive::RectFill { rect, color }
                    if color.as_ref() == theme.selection_fill.as_ref()
                        && rect.contains(point)
            )
        })
        .count()
}

fn header_fill_counts(overlays: OverlayState) -> (usize, usize) {
    let w = workbook();
    let mut request = request();
    request.overlays = overlays;
    let mut session = CanvasSession::new(RecordingBackend::new(SvgSceneBackend::new()));
    session.render(&w, &request).unwrap();
    let cell = session.cell_rect(5, 5).unwrap();
    let scene = session.backend().scene();
    (
        selection_fill_count(
            scene,
            &request.theme,
            Point {
                x: 1,
                y: cell.center().y,
            },
        ),
        selection_fill_count(
            scene,
            &request.theme,
            Point {
                x: cell.center().x,
                y: 1,
            },
        ),
    )
}

#[test]
fn header_strips_follow_selection_kind() {
    use iron_canvas::{
        AreaId, SelectionArea, SelectionKind, SelectionMode, SelectionSnapshot, SelectionTarget,
    };

    let full_row = OverlayState {
        selection_snapshot: Some(test_selection::snapshot(
            SheetRef::new(1, SheetIndex::new(0)),
            1,
            vec![range(5, 1, 5, 16_384)],
            coord(5, 5),
        )),
        ..Default::default()
    };
    assert_eq!(header_fill_counts(full_row), (1, 0));
    let full_column = OverlayState {
        selection_snapshot: Some(test_selection::snapshot(
            SheetRef::new(1, SheetIndex::new(0)),
            1,
            vec![range(1, 5, 1_048_576, 5)],
            coord(5, 5),
        )),
        ..Default::default()
    };
    assert_eq!(header_fill_counts(full_column), (0, 1));
    let sheet = OverlayState {
        selection_snapshot: Some(test_selection::snapshot(
            SheetRef::new(1, SheetIndex::new(0)),
            1,
            vec![range(1, 1, 1_048_576, 16_384)],
            coord(5, 5),
        )),
        ..Default::default()
    };
    assert_eq!(header_fill_counts(sheet), (1, 1));

    let snapshot = |kind: SelectionKind, target: GridRange| {
        let area = SelectionArea::new(
            AreaId(0),
            SelectionTarget::new(kind, target.first, target.last, target).unwrap(),
        );
        OverlayState {
            selection_snapshot: Some(
                SelectionSnapshot::new(
                    SheetRef::new(1, SheetIndex::new(0)),
                    1,
                    vec![area],
                    AreaId(0),
                    target.first,
                    SelectionMode::Normal,
                )
                .unwrap(),
            ),
            ..Default::default()
        }
    };
    assert_eq!(
        header_fill_counts(snapshot(SelectionKind::Rows, range(5, 1, 5, 16_384))),
        (1, 0)
    );
    assert_eq!(
        header_fill_counts(snapshot(SelectionKind::Columns, range(1, 5, 1_048_576, 5))),
        (0, 1)
    );
}

#[test]
fn snapshots_union_fills_and_headers_without_multi_area_handles() {
    use iron_canvas::{
        AreaId, OverlayError, RenderError, SelectionArea, SelectionKind, SelectionMode,
        SelectionSnapshot, SelectionTarget,
    };
    let w = workbook();
    let mut request = request();
    let mut session = CanvasSession::new(RecordingBackend::new(SvgSceneBackend::new()));
    let areas = [range(1, 1, 7, 7), range(3, 3, 9, 9)]
        .into_iter()
        .enumerate()
        .map(|(index, range)| {
            SelectionArea::new(
                AreaId(index as u64),
                SelectionTarget::new(SelectionKind::Cells, range.first, range.last, range).unwrap(),
            )
        })
        .collect();
    let snapshot = SelectionSnapshot::new(
        SheetRef::new(1, SheetIndex::new(0)),
        3,
        areas,
        AreaId(1),
        coord(9, 9),
        SelectionMode::Normal,
    )
    .unwrap();
    request.overlays.selection_snapshot = Some(snapshot.clone());
    session.render(&w, &request).unwrap();
    let scene = session.backend().scene().clone();
    // A multi-area selection draws no autofill handle. The handle is the only
    // overlay fill that uses the selection stroke colour.
    assert!(
        !scene
            .passes
            .iter()
            .flat_map(|pass| pass.iter())
            .any(|primitive| matches!(
                primitive,
                Primitive::RectFill { color, .. }
                    if color.as_ref() == request.theme.selection_color.as_ref()
            ))
    );
    let rect = session.cell_rect(5, 5).unwrap();
    let geometry = &session.committed_frame().unwrap().worksheet.geometry;
    for point in [
        rect.center(),
        Point {
            x: 1,
            y: rect.center().y,
        },
        Point {
            x: rect.center().x,
            y: 1,
        },
    ] {
        let count = scene.passes.iter().flat_map(|pass| pass.iter()).filter(|primitive| {
            matches!(primitive,Primitive::RectFill { rect,color } if color.as_ref() == request.theme.selection_fill && rect.contains(point))
        }).count();
        assert_eq!(count, 1, "overlap at {point:?}");
    }
    assert_eq!(geometry.panes.len(), 4);
    // An unchanged request reuses the whole frame, so no draw repeats.
    let again = session.render(&w, &request).unwrap();
    assert!(again.grid_reused);
    assert_eq!(again.extended_style_reads, 0);
    assert_eq!(*session.backend().scene(), scene);
    let before = session.committed_frame().cloned();
    request.revision.workbook_id = 2;
    assert!(matches!(
        session.render(&w, &request),
        Err(RenderError::InvalidOverlay(OverlayError::Workbook))
    ));
    assert_eq!(session.committed_frame(), before.as_ref());
    request.revision.workbook_id = 1;
    request.sheet = SheetIndex::new(1);
    assert!(matches!(
        session.render(&w, &request),
        Err(RenderError::InvalidOverlay(OverlayError::Sheet))
    ));
    assert_eq!(session.committed_frame(), before.as_ref());
}
#[test]
fn selection_limits_are_enforced_by_the_snapshot_constructor() {
    use iron_canvas::{
        AreaId, SelectionArea, SelectionError, SelectionKind, SelectionMode, SelectionSnapshot,
        SelectionTarget,
    };
    let areas = (1..=SELECTION_LIMIT as i32 + 1)
        .map(|row| {
            let range = range(row, 1, row, 1);
            SelectionArea::new(
                AreaId(row as u64),
                SelectionTarget::new(SelectionKind::Cells, range.first, range.last, range).unwrap(),
            )
        })
        .collect();
    assert_eq!(
        SelectionSnapshot::new(
            SheetRef::new(1, SheetIndex::new(0)),
            0,
            areas,
            AreaId(1),
            coord(1, 1),
            SelectionMode::Normal
        ),
        Err(SelectionError::AreaLimit)
    );
}

#[test]
fn frozen_panes_hidden_axes_headers_and_explicit_sheet_share_hit_geometry() {
    let mut w = workbook();
    w.new_sheet().unwrap();
    let before = w.to_bytes();
    let mut session = CanvasSession::new(RecordingBackend::new(SvgSceneBackend::new()));
    session.render(&w, &request()).unwrap();
    let frame = session.committed_frame().unwrap();
    let geometry = &frame.worksheet.geometry;
    assert_eq!(geometry.panes.len(), 4);
    assert!(
        frame
            .worksheet
            .cells()
            .all(|p| p.coordinate.row != 2 && p.coordinate.col != 2)
    );
    assert_eq!(
        session.hit_test(Point { x: 1, y: 1 }),
        Some(GridHit::Corner)
    );
    assert_eq!(
        session.hit_test(Point {
            x: geometry.origin.x + 1,
            y: 1
        }),
        Some(GridHit::ColumnHeader(1))
    );
    assert_eq!(
        session.hit_test(Point {
            x: 1,
            y: geometry.origin.y + 1
        }),
        Some(GridHit::RowHeader(1))
    );
    for p in &geometry.panes {
        assert_eq!(
            session.hit_test(Point {
                x: p.clip.left() + 1,
                y: p.clip.top() + 1
            }),
            Some(GridHit::Cell(coord(p.rows[0].index, p.columns[0].index)))
        );
    }
    assert_eq!(w.to_bytes(), before);
}

#[test]
fn hidden_headers_give_their_space_to_cells_with_frozen_panes() {
    let mut w = workbook();
    w.set_user_input(0, 1, 1, "Cell text").unwrap();
    let mut request = request();
    // Use distinct colors so the test can identify each drawing command.
    request.theme.header_bg = "#123456".into();
    request.theme.header_border_color = "#234567".into();
    request.theme.grid_separator_color = "#345678".into();
    request.viewport.scroll.offset_x = 7;
    request.viewport.scroll.offset_y = 3;
    request.overlays.selection_snapshot = Some(test_selection::snapshot(
        request.sheet_ref(),
        request.revision.revision,
        vec![range(1, 1, 5, 5)],
        coord(1, 1),
    ));

    let mut session = CanvasSession::new(RecordingBackend::new(SvgSceneBackend::new()));
    session.set_show_headers(false);
    let pane = session
        .scrollable_pane(
            &w,
            request.sheet,
            request.viewport.width,
            request.viewport.height,
        )
        .unwrap();
    session.render(&w, &request).unwrap();

    let origin = Point { x: 0, y: 0 };
    assert_eq!(session.cell_rect(1, 1).unwrap().top_left, origin);
    assert_eq!(session.hit_test(origin), Some(GridHit::Cell(coord(1, 1))));
    let scroll_rect = session.scroll_pane_rect().unwrap();
    assert_eq!(
        (scroll_rect.width, scroll_rect.height),
        (pane.width, pane.height)
    );
    assert_eq!(
        session.hit_test(scroll_rect.top_left),
        Some(GridHit::Cell(coord(5, 5)))
    );
    let scrolled_cell = session.cell_rect(5, 5).unwrap();
    assert_eq!(scrolled_cell.left(), scroll_rect.left() - 7);
    assert_eq!(scrolled_cell.top(), scroll_rect.top() - 3);
    let frozen_edge = Point {
        x: scroll_rect.left(),
        y: 1,
    };
    assert_eq!(session.resize_target(frozen_edge, 3), None);

    let scene = session.backend().scene();
    let mut separators = 0;
    let mut labels = Vec::new();
    for primitive in scene.passes.iter().flat_map(|pass| pass.iter()) {
        match primitive {
            Primitive::Text { text, .. } => labels.push(text.as_str()),
            Primitive::RectFill { color, .. } => {
                assert_ne!(color.as_ref(), request.theme.header_bg.as_ref());
            }
            Primitive::Line { color, .. } => {
                assert_ne!(color.as_ref(), request.theme.header_border_color.as_ref());
                assert_ne!(color.as_ref(), request.theme.selection_color.as_ref());
                if color.as_ref() == request.theme.grid_separator_color.as_ref() {
                    separators += 1;
                }
            }
            _ => {}
        }
    }
    assert_eq!(labels, ["Cell text"]);
    assert_eq!(separators, 2);
    assert_eq!(
        selection_fill_count(scene, &request.theme, scroll_rect.top_left),
        1
    );
}

#[test]
fn offscreen_merge_anchor_is_read_once_and_link_intents_do_not_write() {
    let mut w = workbook();
    w.set_user_input(0, 3, 3, "anchor").unwrap();
    w.merge_cells(&Area {
        sheet: 0,
        row: 3,
        column: 3,
        width: 5,
        height: 5,
    })
    .unwrap();
    w.set_cell_link(
        0,
        3,
        3,
        Link::External {
            target: "https://example.com".into(),
            tooltip: Some("anchor link".into()),
        },
        None,
    )
    .unwrap();
    let before = w.to_bytes();
    let mut session = CanvasSession::new(RecordingBackend::new(SvgSceneBackend::new()));
    let mut req = request();
    req.overlays.selection_snapshot = Some(
        iron_canvas::SelectionSnapshot::for_active_cell(
            req.sheet_ref(),
            req.revision.revision,
            coord(5, 5),
        )
        .unwrap(),
    );
    let outcome = session.render(&w, &req).unwrap();
    let worksheet = &session.committed_frame().unwrap().worksheet;
    // Each visible cell is read once. The offscreen anchor adds one read.
    assert_eq!(outcome.extended_style_reads, worksheet.cell_count() + 1);
    assert!(!worksheet.cells().any(|cell| cell.coordinate == coord(3, 3)));
    let fragments = session.visible_fragments(range(3, 3, 7, 7));
    assert_eq!(fragments.len(), 1);
    let point = fragments[0].rect.center();
    let hit = session.display_cell_at(point).unwrap();
    assert_eq!(hit.anchor, coord(3, 3));
    assert!(
        matches!(&hit.link.unwrap().link,Link::External {tooltip:Some(t),..} if t=="anchor link")
    );
    assert!(
        matches!(session.pointer_intent(point,PointerAction::Select),Some(HostIntent::Select {anchor,range:r,..}) if anchor==coord(3,3) && r==range(3,3,7,7))
    );
    assert!(matches!(
        session.pointer_intent(point, PointerAction::ActivateLink),
        Some(HostIntent::ActivateLink { .. })
    ));
    assert_eq!(w.to_bytes(), before);
}
#[test]
fn merge_crossing_freeze_has_four_fragments_and_one_anchor_read() {
    let mut w = workbook();
    w.set_user_input(0, 1, 1, "merged").unwrap();
    w.merge_cells(&Area {
        sheet: 0,
        row: 1,
        column: 1,
        width: 7,
        height: 7,
    })
    .unwrap();
    let mut session = CanvasSession::new(RecordingBackend::new(SvgSceneBackend::new()));
    let outcome = session.render(&w, &request()).unwrap();
    assert_eq!(session.visible_fragments(range(1, 1, 7, 7)).len(), 4);
    let worksheet = &session.committed_frame().unwrap().worksheet;
    // Merge and overlay paint use the records read for the visible cells.
    assert_eq!(outcome.extended_style_reads, worksheet.cell_count());
    for fragment in session.visible_fragments(range(1, 1, 7, 7)) {
        assert_eq!(
            session
                .display_cell_at(fragment.rect.center())
                .unwrap()
                .anchor,
            coord(1, 1)
        );
    }
}
struct Failing {
    svg: SvgSceneBackend,
    fail: bool,
}
impl RenderBackend for Failing {
    type StagedFrame = String;
    type Error = &'static str;
    fn metrics(&self) -> &dyn TextMetrics {
        self.svg.metrics()
    }
    fn stage_frame(&mut self, scene: &GridScene) -> Result<String, Self::Error> {
        Ok(self.svg.stage_frame(scene).unwrap())
    }
    fn commit_frame(&mut self, staged: String) -> Result<(), Self::Error> {
        if self.fail {
            Err("presentation failed")
        } else {
            self.svg.commit_frame(staged).unwrap();
            Ok(())
        }
    }
}
#[test]
fn failed_commit_keeps_old_merge_link_and_geometry_queries() {
    let mut w = workbook();
    w.set_cell_link(
        0,
        5,
        5,
        Link::Internal {
            location: "Sheet1!A1".into(),
            tooltip: None,
        },
        Some("link"),
    )
    .unwrap();
    let mut session = CanvasSession::new(Failing {
        svg: SvgSceneBackend::new(),
        fail: false,
    });
    let mut req = request();
    session.render(&w, &req).unwrap();
    let point = session.visible_fragments(range(5, 5, 5, 5))[0]
        .rect
        .center();
    let old_frame = session.committed_frame().unwrap().clone();
    let old_link = old_frame.link_at(point).unwrap();
    w.delete_cell_link(0, 5, 5).unwrap();
    w.merge_cells(&Area {
        sheet: 0,
        row: 4,
        column: 4,
        width: 4,
        height: 4,
    })
    .unwrap();
    req.viewport.scroll.first_cell = coord(7, 7);
    req.revision.revision += 1;
    session.backend_mut().fail = true;
    assert!(session.render(&w, &req).is_err());
    assert_eq!(session.link_at(point), Some(old_link));
    assert_eq!(
        session.committed_frame().unwrap().worksheet.geometry,
        old_frame.worksheet.geometry
    );
    session.backend_mut().fail = false;
    session.render(&w, &req).unwrap();
    assert!(session.link_at(point).is_none());
    assert_eq!(old_frame.link_at(point), Some(old_link));
    assert_ne!(
        session.committed_frame().unwrap().worksheet.geometry,
        old_frame.worksheet.geometry
    );
}
#[test]
fn pdf_and_svg_stage_the_identical_prepared_scene_with_overlays() {
    let w = workbook();
    let mut request = request();
    request.overlays = OverlayState {
        selection_snapshot: Some(test_selection::snapshot(
            SheetRef::new(1, SheetIndex::new(0)),
            1,
            vec![range(1, 1, 7, 7)],
            coord(1, 1),
        )),
        clipboard: Some(range(5, 5, 6, 6)),
        range_marks: Vec::new(),
        autofill_preview: None,
        formula_references: vec![
            FormulaOverlay {
                sheet: SheetIndex::new(0),
                range: range(5, 5, 8, 8),
                color: FormulaRefColor::new(2).unwrap(),
            },
            FormulaOverlay {
                sheet: SheetIndex::new(1),
                range: range(5, 5, 8, 8),
                color: FormulaRefColor::new(3).unwrap(),
            },
        ],
    };
    let mut session = CanvasSession::new(RecordingBackend::new(SvgSceneBackend::new()));
    let outcome = session.render(&w, &request).unwrap();
    let worksheet = &session.committed_frame().unwrap().worksheet;
    // Merge and overlay paint use the records read for the visible cells.
    assert_eq!(outcome.extended_style_reads, worksheet.cell_count());
    assert!(
        session
            .backend()
            .scene()
            .passes
            .iter()
            .flat_map(|p| p.iter())
            .any(|p| matches!(p,Primitive::StrokePath {style,..} if !style.dash.is_empty()))
    );
    let mut pdf = PdfSceneBackend::new();
    let stage = pdf.stage_frame(session.backend().scene()).unwrap();
    pdf.commit_frame(stage).unwrap();
    let document = String::from_utf8_lossy(pdf.document().unwrap());
    assert!(document.starts_with("%PDF-"));
    assert!(document.contains("/MediaBox [0 0 400 220]"));
    assert!(
        session
            .backend()
            .inner()
            .document()
            .unwrap()
            .contains("#3358B7")
    );
    assert!(
        !session
            .backend()
            .inner()
            .document()
            .unwrap()
            .contains("#F0C419")
    );
}

#[test]
fn formula_ref_hit_test_classifies_zones_and_skips_static_overlays() {
    let w = workbook();
    let mut request = request();
    let reference = range(5, 5, 8, 8);
    request.overlays.formula_references = vec![
        FormulaOverlay {
            sheet: SheetIndex::new(0),
            range: reference,
            color: FormulaRefColor::new(0).unwrap(),
        },
        FormulaOverlay {
            sheet: SheetIndex::new(0),
            range: reference,
            color: FormulaRefColor::new(1).unwrap(),
        },
    ];
    let mut session = CanvasSession::new(RecordingBackend::new(SvgSceneBackend::new()));
    session.render(&w, &request).unwrap();
    let draggable_refs = [0];

    let rect = session.visible_fragments(reference)[0].rect;
    let body = Point {
        x: rect.left() + rect.width / 2,
        y: rect.top() + rect.height / 2,
    };
    let Some(GridHit::Cell(grab_cell)) = session.hit_test(body) else {
        panic!("formula reference body must cover a grid cell");
    };
    assert_eq!(
        session.formula_ref_hit_test(body, &draggable_refs),
        Some(FormulaRefHit {
            ref_idx: 0,
            zone: RefZone::Body,
            grab_cell,
        })
    );

    let top_left = Point {
        x: rect.left(),
        y: rect.top(),
    };
    assert!(matches!(
        session.formula_ref_hit_test(top_left, &draggable_refs),
        Some(FormulaRefHit {
            ref_idx: 0,
            zone: RefZone::Corner(RefCorner::TopLeft),
            ..
        })
    ));

    for x in [rect.right(), rect.right() + 1] {
        let right_edge = Point {
            x,
            y: rect.center().y,
        };
        assert!(matches!(
            session.formula_ref_hit_test(right_edge, &draggable_refs),
            Some(FormulaRefHit {
                ref_idx: 0,
                zone: RefZone::Edge(Side::Right),
                ..
            })
        ));
    }
}

#[test]
fn formula_ref_hit_test_treats_frozen_pane_edges_as_body() {
    let w = workbook();
    let mut request = request();
    let reference = range(1, 5, 5, 8);
    request.overlays.formula_references = vec![FormulaOverlay {
        sheet: SheetIndex::new(0),
        range: reference,
        color: FormulaRefColor::new(0).unwrap(),
    }];
    let mut session = CanvasSession::new(RecordingBackend::new(SvgSceneBackend::new()));
    session.render(&w, &request).unwrap();

    let fragments = session.visible_fragments(reference);
    let frozen_fragment = fragments
        .iter()
        .find(|fragment| !fragment.edges[Side::Bottom.index()])
        .expect("reference crosses the frozen-row boundary");
    let point = Point {
        x: frozen_fragment.rect.left() + frozen_fragment.rect.width / 2,
        y: frozen_fragment.rect.bottom() - 1,
    };

    assert!(matches!(
        session.formula_ref_hit_test(point, &[0]),
        Some(FormulaRefHit {
            zone: RefZone::Body,
            ..
        })
    ));
}

#[test]
fn formula_ref_hit_test_stops_at_the_clipped_pane_edge() {
    let w = workbook();
    let mut request = request();
    let reference = range(1, 5, 3, 8);
    request.overlays.formula_references = vec![FormulaOverlay {
        sheet: SheetIndex::new(0),
        range: reference,
        color: FormulaRefColor::new(0).unwrap(),
    }];
    let mut session = CanvasSession::new(RecordingBackend::new(SvgSceneBackend::new()));
    session.render(&w, &request).unwrap();

    let fragments = session.visible_fragments(reference);
    let [fragment] = fragments.as_slice() else {
        panic!("the reference is visible only in the frozen rows");
    };
    assert!(!fragment.edges[Side::Bottom.index()]);
    assert!(fragment.edges[Side::Left.index()]);
    // Check the body and the margin of a real edge that meets the clipped edge.
    for x in [fragment.rect.center().x, fragment.rect.left()] {
        for y in [fragment.rect.bottom(), fragment.rect.bottom() + 1] {
            let point = Point { x, y };
            assert!(matches!(session.hit_test(point), Some(GridHit::Cell(cell)) if cell.row == 5));
            assert_eq!(session.formula_ref_hit_test(point, &[0]), None);
        }
    }
}

#[test]
fn dragged_range_overlay_covers_both_corners_and_draws_its_handle() {
    let w = workbook();
    let mut request = request();
    let backward = range(6, 6, 5, 5);
    request.overlays.selection_snapshot = Some(test_selection::snapshot(
        request.sheet_ref(),
        request.revision.revision,
        vec![backward],
        coord(5, 5),
    ));
    let mut session = CanvasSession::new(RecordingBackend::new(SvgSceneBackend::new()));
    session.render(&w, &request).unwrap();

    let handle_rect = session
        .autofill_handle_rect(backward)
        .expect("selected range handle");
    let primitives = session
        .backend()
        .scene()
        .passes
        .iter()
        .flat_map(|pass| pass.iter());

    // The selection fill covers the range but leaves the active cell to the
    // grid layer, which holds its content.
    let active_rect = session.cell_rect(5, 5).expect("active cell rect");
    let last_rect = session.cell_rect(6, 6).expect("last cell rect");
    assert!(primitives.clone().any(|primitive| matches!(
        primitive,
        Primitive::RectFill { rect, color }
            if rect.contains(last_rect.center())
                && color.as_ref() == request.theme.selection_fill.as_ref()
    )));
    assert!(!primitives.clone().any(|primitive| matches!(
        primitive,
        Primitive::RectFill { rect, color }
            if rect.contains(active_rect.center())
                && color.as_ref() == request.theme.selection_fill.as_ref()
    )));
    assert!(primitives.clone().any(|primitive| matches!(
        primitive,
        Primitive::RectFill { rect, color }
            if *rect == handle_rect
                && color.as_ref() == request.theme.selection_color.as_ref()
    )));
}
#[test]
fn offset_viewport_clips_merge_text_border_and_overlay_queries() {
    let mut w = workbook();
    w.set_user_input(0, 5, 5, "offset").unwrap();
    w.merge_cells(&Area {
        sheet: 0,
        row: 5,
        column: 5,
        width: 2,
        height: 2,
    })
    .unwrap();
    let mut style = w.get_cell_style(0, 5, 5).unwrap();
    style.border.top = Some(BorderItem {
        style: BorderStyle::Thin,
        color: Color::Rgb("#123456".into()),
    });
    w.set_selected_cell(5, 5).unwrap();
    w.on_paste_styles(&[vec![style]]).unwrap();
    let mut request = request();
    request.viewport = WorksheetViewport::aligned(coord(5, 5), 400, 220);
    request.viewport.scroll.offset_x = 7;
    request.viewport.scroll.offset_y = 5;
    request.overlays.selection_snapshot = Some(test_selection::snapshot(
        request.sheet_ref(),
        request.revision.revision,
        vec![range(5, 5, 7, 7)],
        coord(5, 5),
    ));
    let mut session = CanvasSession::new(RecordingBackend::new(SvgSceneBackend::new()));
    session.render(&w, &request).unwrap();

    let full = session.cell_rect(5, 5).expect("full cell rect");
    let pane = session.scroll_pane_rect().expect("scroll pane");
    assert!(full.left() < pane.left());
    assert!(full.top() < pane.top());

    let fragments = session.visible_fragments(range(5, 5, 6, 6));
    assert_eq!(fragments.len(), 1);
    let fragment = fragments[0];
    assert_eq!(
        (fragment.rect.left(), fragment.rect.top()),
        (pane.left(), pane.top())
    );
    assert!(!fragment.edges[Side::Left.index()]);
    assert!(!fragment.edges[Side::Top.index()]);
    assert!(fragment.edges[Side::Right.index()]);
    assert!(fragment.edges[Side::Bottom.index()]);
    assert_eq!(
        session.hit_test(Point {
            x: pane.left() + 1,
            y: pane.top() + 1,
        }),
        Some(GridHit::Cell(coord(5, 5)))
    );

    let scene = session.backend().scene();
    let primitives = scene.passes.iter().flat_map(|pass| pass.iter());
    assert!(primitives.clone().any(|primitive| matches!(
        primitive,
        Primitive::Text { text, .. } if text == "offset"
    )));
    assert!(primitives.clone().any(|primitive| matches!(
        primitive,
        Primitive::Line { color, .. } if color.as_ref() == "#123456"
    )));
    let filled = session.visible_fragments(range(7, 7, 7, 7))[0].rect;
    assert!(primitives.clone().any(|primitive| matches!(
        primitive,
        Primitive::RectFill { rect, color }
            if rect.contains(filled.center())
                && color.as_ref() == request.theme.selection_fill.as_ref()
    )));
    // The active merged block keeps its grid pixels, so the fill skips it.
    assert!(!primitives.clone().any(|primitive| matches!(
        primitive,
        Primitive::RectFill { rect, color }
            if rect.contains(fragment.rect.center())
                && color.as_ref() == request.theme.selection_fill.as_ref()
    )));
}

#[test]
fn active_cell_overlay_draws_an_autofill_handle() {
    let w = workbook();
    let mut request = request();
    request.overlays.selection_snapshot = Some(
        iron_canvas::SelectionSnapshot::for_active_cell(
            request.sheet_ref(),
            request.revision.revision,
            coord(5, 5),
        )
        .unwrap(),
    );
    let mut session = CanvasSession::new(RecordingBackend::new(SvgSceneBackend::new()));
    session.render(&w, &request).unwrap();

    let handle_rect = session
        .autofill_handle_rect(range(5, 5, 5, 5))
        .expect("active cell handle");
    assert!(
        session
            .backend()
            .scene()
            .passes
            .iter()
            .flat_map(|pass| pass.iter())
            .any(|primitive| matches!(
                primitive,
                Primitive::RectFill { rect, color }
                    if *rect == handle_rect
                        && color.as_ref() == request.theme.selection_color.as_ref()
            ))
    );
}

#[test]
fn autofill_handle_stays_in_the_scrolling_pane() {
    for frozen_columns in [0, 2] {
        let mut w = workbook();
        w.set_frozen_columns_count(0, frozen_columns).unwrap();
        let mut request = request();
        request.viewport.scroll.offset_x = w.get_column_width(0, 5).unwrap().round() as i32 - 2;
        let cell = coord(5, 5);
        let range = GridRange {
            first: cell,
            last: cell,
        };
        request.overlays.selection_snapshot = Some(
            iron_canvas::SelectionSnapshot::for_active_cell(
                request.sheet_ref(),
                request.revision.revision,
                cell,
            )
            .unwrap(),
        );
        let mut session = CanvasSession::new(RecordingBackend::new(SvgSceneBackend::new()));
        session.render(&w, &request).unwrap();

        let pane_left = session.scroll_pane_rect().unwrap().left();
        let anchor = session.autofill_handle(range).expect("handle anchor");
        assert_eq!(anchor.x, pane_left + 2);
        let handle = session.autofill_handle_rect(range).expect("visible handle");
        assert_eq!(handle.left(), pane_left);
        assert_eq!(handle.width, 2);
        assert_eq!(handle.height, iron_canvas::AUTOFILL_HANDLE_PX);

        let handle_fills: Vec<_> = session
            .backend()
            .scene()
            .passes
            .iter()
            .flat_map(|pass| pass.iter())
            .filter_map(|command| match command {
                Primitive::RectFill { rect, color }
                    if color.as_ref() == request.theme.selection_color.as_ref() =>
                {
                    Some(*rect)
                }
                _ => None,
            })
            .collect();
        assert_eq!(handle_fills, [handle]);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn native_stages_the_shared_scene_and_rejects_invalid_sizes_without_publication() {
    use iron_canvas_native::NativeSceneBackend;
    let w = workbook();
    let mut source = CanvasSession::new(RecordingBackend::new(SvgSceneBackend::new()));
    source.render(&w, &request()).unwrap();
    let scene = source.backend().scene();
    let mut native = NativeSceneBackend::new(1.25).unwrap();
    let stage = native.stage_frame(scene).unwrap();
    native.commit_frame(stage).unwrap();
    assert_eq!(
        (
            native.surface().unwrap().width(),
            native.surface().unwrap().height()
        ),
        (500, 275)
    );
    let mut png = Vec::new();
    native.surface().unwrap().write_to_png(&mut png).unwrap();
    assert!(png.len() > 1000);
    let mut bad = scene.clone();
    bad.clip.width = -1;
    assert!(native.stage_frame(&bad).is_err());
    let mut after = Vec::new();
    native.surface().unwrap().write_to_png(&mut after).unwrap();
    assert_eq!(png, after);
}
