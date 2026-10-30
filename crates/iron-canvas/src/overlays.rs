//! Spreadsheet overlay composition from owned, already prepared content.

use crate::interaction::{LAST_COLUMN, LAST_ROW, autofill_handle_rect, logical_range};
use iron_canvas_core::{
    CanvasTheme, CellCoord, PixelRect, Point, Side,
    geometry::{
        constants::{DASHED_RECT_PATTERN, DEFAULT_MITER_LIMIT, STANDARD_BORDER_WIDTH},
        path::{Path, PathCmd, PointF},
    },
    painter::{LineCap, LineJoin, PaintColor, StrokeStyle},
    scene::{Primitive, SceneBuilder},
    scene_geometry::GridRange,
    theme::{FORMULA_REF_COLORS, FORMULA_REF_TINTS},
};
use iron_canvas_ironcalc::PreparedWorksheet;
use std::rc::Rc;

const HEADER_SELECTION_STROKE_WIDTH: f64 = 2.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulaOverlay {
    pub sheet: u32,
    pub range: GridRange,
    pub color_index: usize,
}
/// Passive inspection never supplies input targets or formula-reference indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeMarkStyle {
    InspectionOutline,
    InspectionTint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeMark {
    pub sheet: u32,
    pub range: GridRange,
    pub style: RangeMarkStyle,
    pub color_index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeMarkError {
    SheetOutOfBounds,
    RowOutOfBounds,
    ColumnOutOfBounds,
}

pub(crate) fn validate_marks(
    state: &OverlayState,
    sheet_count: usize,
) -> Result<(), (usize, RangeMarkError)> {
    for (index, mark) in state.range_marks.iter().enumerate() {
        let range = mark.range.normalized();
        let reason = if mark.sheet as usize >= sheet_count {
            Some(RangeMarkError::SheetOutOfBounds)
        } else if range.first.row < 1 || range.last.row > LAST_ROW {
            Some(RangeMarkError::RowOutOfBounds)
        } else if range.first.col < 1 || range.last.col > LAST_COLUMN {
            Some(RangeMarkError::ColumnOutOfBounds)
        } else {
            None
        };
        if let Some(reason) = reason {
            return Err((index, reason));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OverlayState {
    pub selection: Vec<GridRange>,
    pub active_cell: Option<CellCoord>,
    pub clipboard: Option<GridRange>,
    /// The host resolves formula references. This type describes only paint.
    pub formula_references: Vec<FormulaOverlay>,
    /// The complete replacement set of host-owned, passive inspection areas.
    pub range_marks: Vec<RangeMark>,
}
/// Append the overlay passes to a prepared worksheet's scene. Call it on a
/// freshly prepared worksheet: an already composed scene would replay its own
/// overlay passes inside the restore clip.
pub(crate) fn compose(
    worksheet: &mut PreparedWorksheet,
    sheet: u32,
    state: &OverlayState,
    theme: &CanvasTheme,
) {
    let Some(geometry) = worksheet.geometry.as_ref() else {
        return;
    };
    let mut fills = SceneBuilder::default();
    let mut strokes = SceneBuilder::default();
    for range in &state.selection {
        for fragment in geometry.fragments(*range) {
            fills.rect_fill(fragment.rect, PaintColor::Borrowed(&theme.selection_fill));
            outline(
                &mut strokes,
                fragment.rect,
                fragment.edges,
                &theme.selection_color,
                false,
            );
        }
    }
    // Re-paint the active cell's model content above the selection fill. The
    // passes are re-referenced, so the restore copies nothing; merged cells
    // paint in their own passes, so every model pass must replay.
    let mut restore: Vec<Rc<[Primitive]>> = Vec::new();
    if let Some(active) = state.active_cell {
        let model_passes = worksheet.scene.passes.len();
        for fragment in geometry.fragments(logical_range(worksheet, active)) {
            restore.push(Rc::from([Primitive::Clip {
                rect: fragment.rect,
            }]));
            restore.extend(worksheet.scene.passes[..model_passes].iter().map(Rc::clone));
            restore.push(Rc::from([Primitive::EndClip]));
            outline(
                &mut strokes,
                fragment.rect,
                fragment.edges,
                &theme.selection_color,
                false,
            );
        }
    }
    if let Some(range) = state.clipboard {
        for fragment in geometry.fragments(range) {
            outline(
                &mut strokes,
                fragment.rect,
                fragment.edges,
                &theme.selection_color,
                true,
            );
        }
    }
    let mut formula = SceneBuilder::default();
    for reference in &state.formula_references {
        if reference.sheet != sheet {
            continue;
        }
        let index = reference.color_index % FORMULA_REF_COLORS.len();
        for fragment in geometry.fragments(reference.range) {
            formula.rect_fill(fragment.rect, PaintColor::Static(FORMULA_REF_TINTS[index]));
            outline(
                &mut formula,
                fragment.rect,
                fragment.edges,
                FORMULA_REF_COLORS[index],
                true,
            );
        }
    }
    let mut mark_fills = SceneBuilder::default();
    let mut mark_strokes = SceneBuilder::default();
    for mark in &state.range_marks {
        if mark.sheet != sheet {
            continue;
        }
        let index = mark.color_index % theme.inspection_colors.len();
        for fragment in geometry.fragments(mark.range) {
            if mark.style == RangeMarkStyle::InspectionTint {
                mark_fills.rect_fill(
                    fragment.rect,
                    PaintColor::Borrowed(&theme.inspection_tints[index]),
                );
            }
            passive_outline(
                &mut mark_strokes,
                fragment.rect,
                fragment.edges,
                &theme.inspection_colors[index],
            );
        }
    }
    // Header highlights stay clipped to their strips and preserve the labels.
    let mut header = SceneBuilder::default();
    let mut highlighted = Vec::new();
    for range in &state.selection {
        for fragment in geometry.fragments(*range) {
            let row = PixelRect {
                top_left: Point {
                    x: 0,
                    y: fragment.rect.top(),
                },
                width: geometry.origin.x,
                height: fragment.rect.height,
            };
            let col = PixelRect {
                top_left: Point {
                    x: fragment.rect.left(),
                    y: 0,
                },
                width: fragment.rect.width,
                height: geometry.origin.y,
            };
            for (rect, side) in [(row, Side::Right), (col, Side::Bottom)] {
                if !highlighted.contains(&rect) {
                    header.rect_fill(rect, PaintColor::Borrowed(&theme.selection_fill));
                    header.stroke_line(
                        side.line(rect),
                        PaintColor::Borrowed(&theme.selection_color),
                        HEADER_SELECTION_STROKE_WIDTH,
                    );
                    highlighted.push(rect);
                }
            }
        }
    }
    let autofill_range = state
        .active_cell
        .and_then(|active| {
            state
                .selection
                .iter()
                .rev()
                .find(|range| range.contains(active))
                .copied()
        })
        .or_else(|| state.selection.last().copied())
        .or_else(|| {
            state
                .active_cell
                .map(|active| logical_range(worksheet, active))
        });
    let mut autofill = SceneBuilder::default();
    if let Some(range) = autofill_range {
        let last = range.normalized().last;
        if last.row < LAST_ROW
            && last.col < LAST_COLUMN
            && let Some(rect) = autofill_handle_rect(geometry, range)
        {
            autofill.rect_fill(rect, PaintColor::Borrowed(&theme.selection_color));
        }
    }
    worksheet.scene.passes.push(fills.finish());
    worksheet.scene.passes.extend(restore);
    worksheet.scene.passes.push(mark_fills.finish());
    worksheet.scene.passes.push(mark_strokes.finish());
    worksheet.scene.passes.push(strokes.finish());
    worksheet.scene.passes.push(formula.finish());
    worksheet.scene.passes.push(header.finish());
    worksheet.scene.passes.push(autofill.finish());
}
fn outline(out: &mut SceneBuilder, rect: PixelRect, edges: [bool; 4], color: &str, dashed: bool) {
    if rect.width <= 1 || rect.height <= 1 {
        return;
    }
    outline_edges(out, rect, edges, color, dashed);
}

fn passive_outline(out: &mut SceneBuilder, rect: PixelRect, edges: [bool; 4], color: &str) {
    if rect.width <= 0 || rect.height <= 0 {
        return;
    }
    if rect.width == 1 && rect.height == 1 {
        if edges.into_iter().any(|edge| edge) {
            out.rect_fill(rect, PaintColor::Borrowed(color));
        }
        return;
    }
    outline_edges(out, rect, edges, color, true);
}

fn outline_edges(
    out: &mut SceneBuilder,
    rect: PixelRect,
    edges: [bool; 4],
    color: &str,
    dashed: bool,
) {
    // Half-pixel inset so a 1px stroke lands on the pixel grid.
    let x = f64::from(rect.left()) + 0.5;
    let y = f64::from(rect.top()) + 0.5;
    let right = (f64::from(rect.right()) - 0.5).max(x);
    let bottom = (f64::from(rect.bottom()) - 0.5).max(y);
    let mut cmds = Vec::with_capacity(8);
    for side in Side::ALL {
        if !edges[side.index()] {
            continue;
        }
        let (from, to) = side_segment(side, x, y, right, bottom);
        cmds.extend([PathCmd::Move(from), PathCmd::Line(to)]);
    }
    out.stroke_path(
        &Path::new(&cmds),
        PaintColor::Borrowed(color),
        &StrokeStyle {
            width: f64::from(STANDARD_BORDER_WIDTH),
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: DEFAULT_MITER_LIMIT,
            dash: if dashed {
                &DASHED_RECT_PATTERN[..]
            } else {
                &[]
            },
        },
    );
}

/// Endpoints of one side of the half-pixel-inset outline.
fn side_segment(side: Side, x: f64, y: f64, right: f64, bottom: f64) -> (PointF, PointF) {
    match side {
        Side::Left => (PointF::new(x, bottom), PointF::new(x, y)),
        Side::Top => (PointF::new(x, y), PointF::new(right, y)),
        Side::Right => (PointF::new(right, y), PointF::new(right, bottom)),
        Side::Bottom => (PointF::new(right, bottom), PointF::new(x, bottom)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn passive_one_pixel_fragments_remain_visible_without_false_edges() {
        let rect = PixelRect {
            top_left: Point { x: 2, y: 3 },
            width: 1,
            height: 1,
        };
        let mut scene = SceneBuilder::default();
        passive_outline(&mut scene, rect, [false; 4], "#123456");
        assert!(scene.finish().is_empty());
        let mut scene = SceneBuilder::default();
        passive_outline(&mut scene, rect, [true, false, false, false], "#123456");
        assert!(
            matches!(&scene.finish()[0], Primitive::RectFill { rect: actual, .. } if *actual == rect)
        );
    }
    #[test]
    fn passive_thin_lines_draw_only_true_edges() {
        let mut scene = SceneBuilder::default();
        passive_outline(
            &mut scene,
            PixelRect {
                top_left: Point { x: 2, y: 3 },
                width: 1,
                height: 8,
            },
            [true, false, false, false],
            "#123456",
        );
        let commands = scene.finish();
        let Primitive::StrokePath { path, .. } = &commands[0] else {
            panic!("Thin fragments use a stroke")
        };
        assert_eq!(path.len(), 2);
        assert!(matches!(path[0], PathCmd::Move(PointF { x: 2.5, .. })));
        assert!(matches!(path[1], PathCmd::Line(PointF { x: 2.5, .. })));
    }
}
