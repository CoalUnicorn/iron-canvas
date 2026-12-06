//! Spreadsheet overlay composition from owned, already prepared content.

use crate::interaction::{AUTOFILL_HANDLE_PX, LAST_COLUMN, LAST_ROW};
use crate::{SelectionArea, SelectionKind, SelectionSnapshot};
use iron_canvas_core::{
    CanvasTheme, PixelRect, Point, Side,
    geometry::path::{Path, PathCmd, PointF},
    painter::{
        DASHED_RECT_PATTERN, DEFAULT_MITER_LIMIT, LineCap, LineJoin, STANDARD_BORDER_WIDTH,
        StrokeStyle,
    },
    scene::{GridScene, SceneBuilder},
    scene_geometry::{GridGeometry, GridRange, RangeFragment},
    theme::FORMULA_REF_PALETTE,
};
use iron_canvas_ironcalc::{SheetIndex, WorksheetQueryData};

const HEADER_SELECTION_STROKE_WIDTH: f64 = 2.0;

/// Checked palette index for one formula-reference overlay.
///
/// The host builds it from the reference order. The constructor rejects an
/// index outside the palette, so paint never wraps silently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FormulaRefColor(usize);

/// Why a formula-reference colour index cannot be used.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormulaRefColorError {
    /// The index is at or above the palette length.
    OutOfRange { index: usize, palette_len: usize },
}

impl std::fmt::Display for FormulaRefColorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OutOfRange { index, palette_len } => write!(
                f,
                "formula reference colour index {index} is outside the palette of {palette_len}"
            ),
        }
    }
}

impl std::error::Error for FormulaRefColorError {}

impl FormulaRefColor {
    /// Check an index against the palette length.
    pub fn new(index: usize) -> Result<Self, FormulaRefColorError> {
        if index < FORMULA_REF_PALETTE.len() {
            Ok(Self(index))
        } else {
            Err(FormulaRefColorError::OutOfRange {
                index,
                palette_len: FORMULA_REF_PALETTE.len(),
            })
        }
    }

    /// Outline colour for this index.
    pub fn color(self) -> &'static str {
        FORMULA_REF_PALETTE[self.0].0
    }

    /// Fill tint for this index.
    pub fn tint(self) -> &'static str {
        FORMULA_REF_PALETTE[self.0].1
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulaOverlay {
    pub sheet: SheetIndex,
    pub range: GridRange,
    pub color: FormulaRefColor,
}
/// Choose a dashed outline or a dashed outline with a fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeMarkStyle {
    InspectionOutline,
    InspectionTint,
}

/// A worksheet range to highlight during inspection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeMark {
    pub sheet: u32,
    pub range: GridRange,
    pub style: RangeMarkStyle,
    /// Index into the inspection palette. Colors repeat in area order.
    pub color_index: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeMarkError {
    SheetOutOfBounds,
    RowOutOfBounds,
    ColumnOutOfBounds,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OverlayState {
    /// Checked selection and active-cell input for this frame.
    pub selection_snapshot: Option<SelectionSnapshot>,
    pub clipboard: Option<GridRange>,
    /// Drag preview for an autofill operation.
    pub autofill_preview: Option<GridRange>,
    /// The host resolves formula references. This type describes only paint.
    pub formula_references: Vec<FormulaOverlay>,
    /// The host supplies all ranges for each inspection.
    pub range_marks: Vec<RangeMark>,
}
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayError {
    Workbook,
    Sheet,
}
impl std::fmt::Display for OverlayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "selection snapshot mismatch: {self:?}")
    }
}
impl std::error::Error for OverlayError {}
impl OverlayState {
    pub(crate) fn validate(&self, request: &crate::RenderRequest) -> Result<(), OverlayError> {
        if let Some(selection) = &self.selection_snapshot {
            let selection_ref = selection.sheet_ref();
            let request_ref = request.sheet_ref();
            if selection_ref.workbook_id() != request_ref.workbook_id() {
                return Err(OverlayError::Workbook);
            }
            if selection_ref.sheet() != request_ref.sheet() {
                return Err(OverlayError::Sheet);
            }
        }
        Ok(())
    }

    pub(crate) fn validate_marks(&self, sheet_count: usize) -> Result<(), (usize, RangeMarkError)> {
        for (index, mark) in self.range_marks.iter().enumerate() {
            let range = mark.range.normalized();
            if mark.sheet as usize >= sheet_count {
                return Err((index, RangeMarkError::SheetOutOfBounds));
            }
            if range.first.row < 1 || range.last.row > LAST_ROW {
                return Err((index, RangeMarkError::RowOutOfBounds));
            }
            if range.first.col < 1 || range.last.col > LAST_COLUMN {
                return Err((index, RangeMarkError::ColumnOutOfBounds));
            }
        }
        Ok(())
    }

    /// Build the overlay layer for prepared content. The result is a
    /// transparent scene over the grid scene with the same clip. Overlay
    /// paint never repeats grid commands: the grid layer stays below it.
    pub(crate) fn compose(
        &self,
        data: &WorksheetQueryData,
        sheet: SheetIndex,
        theme: &CanvasTheme,
    ) -> GridScene {
        let geometry = &data.geometry;
        let selection = self.selection_snapshot.as_ref();
        // Active-only input has no selected area to fill or tint. The active cell
        // still uses the same outline and handle as other views.
        let areas = selection
            .filter(|snapshot| snapshot.areas()[0].target().kind() != SelectionKind::ActiveCell)
            .map_or(&[][..], SelectionSnapshot::areas);
        let active = selection.map(SelectionSnapshot::active_cell);
        let active_range = active.map(|cell| data.logical_range(cell));
        let active_index = selection.and_then(|snapshot| {
            areas
                .iter()
                .position(|area| area.id() == snapshot.active_area())
        });
        let mut fills = SceneBuilder::default();
        let mut strokes = SceneBuilder::default();
        // Disjoint coverage prevents repeated transparent fills in overlaps.
        // The active cell keeps its grid pixels, so remove its area from the
        // fill instead of repainting model content above it.
        let mut covered = GridRange::union_all(
            areas
                .iter()
                .map(|area| area.range())
                .chain(self.autofill_preview),
        );
        if let Some(active) = active_range {
            covered = covered
                .into_iter()
                .flat_map(|range| range.subtract(active))
                .collect();
        }
        for range in covered {
            for fragment in geometry.fragments(range) {
                fills.rect_fill(fragment.rect, &theme.selection_fill);
            }
        }
        // Keep area boundaries separate from coverage pieces. Decomposition seams
        // have no visible outline and cannot become future gesture borders.
        for (index, area) in areas.iter().enumerate() {
            for fragment in geometry.fragments(area.range()) {
                stroke_fragment(
                    &mut strokes,
                    fragment,
                    &theme.selection_color,
                    active_index != Some(index),
                );
            }
        }
        if let Some(range) = active_range {
            for fragment in geometry.fragments(range) {
                stroke_fragment(&mut strokes, fragment, &theme.selection_color, false);
            }
        }
        for range in self.clipboard.into_iter().chain(self.autofill_preview) {
            for fragment in geometry.fragments(range) {
                stroke_fragment(&mut strokes, fragment, &theme.selection_color, true);
            }
        }
        // Put all inspection fills below all outlines so overlaps keep their borders.
        let mut mark_fills = SceneBuilder::default();
        let mut mark_strokes = SceneBuilder::default();
        for mark in self
            .range_marks
            .iter()
            .filter(|mark| mark.sheet == sheet.get())
        {
            let index = mark.color_index % theme.inspection_colors.len();
            for fragment in geometry.fragments(mark.range) {
                if mark.style == RangeMarkStyle::InspectionTint {
                    mark_fills.rect_fill(fragment.rect, &theme.inspection_tints[index]);
                }
                passive_outline(
                    &mut mark_strokes,
                    fragment.rect,
                    fragment.edges,
                    &theme.inspection_colors[index],
                );
            }
        }
        let mut formula = SceneBuilder::default();
        for reference in &self.formula_references {
            if reference.sheet != sheet {
                continue;
            }
            for fragment in geometry.fragments(reference.range) {
                formula.rect_fill(fragment.rect, reference.color.tint());
                stroke_fragment(&mut formula, fragment, reference.color.color(), true);
            }
        }
        let mut header = SceneBuilder::default();
        // Header strokes can still paint when their rectangles have zero size.
        if geometry.origin.x > 0 || geometry.origin.y > 0 {
            self.paint_headers(geometry, areas, theme, &mut header);
        }

        let autofill_range = selection.and_then(|snapshot| {
            let range = snapshot.autofill_range()?;
            if snapshot.active_target().kind() == SelectionKind::ActiveCell {
                active_range
            } else {
                Some(range)
            }
        });
        let mut autofill = SceneBuilder::default();
        if let Some(range) = autofill_range.filter(|_| self.autofill_preview.is_none())
            && range.last.row < LAST_ROW
            && range.last.col < LAST_COLUMN
            && let Some(rect) = geometry.autofill_handle_rect(range, AUTOFILL_HANDLE_PX)
        {
            autofill.rect_fill(rect, &theme.selection_color);
        }
        let mut passes = Vec::with_capacity(7);
        for pass in [
            fills.finish(),
            mark_fills.finish(),
            mark_strokes.finish(),
            strokes.finish(),
            formula.finish(),
            header.finish(),
            autofill.finish(),
        ] {
            if !pass.is_empty() {
                passes.push(pass);
            }
        }
        GridScene {
            clip: geometry.bounds,
            passes,
        }
    }

    fn paint_headers(
        &self,
        geometry: &GridGeometry,
        areas: &[SelectionArea],
        theme: &CanvasTheme,
        header: &mut SceneBuilder,
    ) {
        // Header highlights stay clipped to their strips and preserve the labels.
        // A full-row selection highlights the row strip only. A full-column
        // selection highlights the column strip only. Cells and whole sheets keep
        // the covered row and column spans.
        let mut rows = Vec::new();
        let mut columns = Vec::new();
        let header_ranges = areas
            .iter()
            .map(|area| (area.range(), area.target().kind()))
            .chain(
                self.autofill_preview
                    .map(|range| (range, SelectionKind::of_range(range))),
            );
        for (range, kind) in header_ranges {
            let row_strip = matches!(
                kind,
                SelectionKind::Rows | SelectionKind::Cells | SelectionKind::Sheet
            );
            let column_strip = matches!(
                kind,
                SelectionKind::Columns | SelectionKind::Cells | SelectionKind::Sheet
            );
            for fragment in geometry.fragments(range) {
                if row_strip {
                    rows.push((fragment.rect.top(), fragment.rect.bottom()));
                }
                if column_strip {
                    columns.push((fragment.rect.left(), fragment.rect.right()));
                }
            }
        }
        for (spans, side) in [(&mut rows, Side::Right), (&mut columns, Side::Bottom)] {
            spans.sort_unstable();
            let mut merged: Vec<(i32, i32)> = Vec::new();
            for &(start, end) in spans.iter() {
                if let Some(last) = merged.last_mut()
                    && start <= last.1
                {
                    last.1 = last.1.max(end);
                } else {
                    merged.push((start, end));
                }
            }
            for (start, end) in merged {
                let rect = if side == Side::Right {
                    PixelRect {
                        top_left: Point { x: 0, y: start },
                        width: geometry.origin.x,
                        height: end - start,
                    }
                } else {
                    PixelRect {
                        top_left: Point { x: start, y: 0 },
                        width: end - start,
                        height: geometry.origin.y,
                    }
                };
                header.rect_fill(rect, &theme.selection_fill);
                header.stroke_line(
                    rect.edge(side),
                    &theme.selection_color,
                    HEADER_SELECTION_STROKE_WIDTH,
                );
            }
        }
    }
}

fn stroke_fragment(out: &mut SceneBuilder, fragment: RangeFragment, color: &str, dashed: bool) {
    let rect = fragment.rect;
    if rect.width <= 1 || rect.height <= 1 {
        return;
    }
    stroke_edges(out, rect, fragment.edges, color, dashed);
}

fn passive_outline(out: &mut SceneBuilder, rect: PixelRect, edges: [bool; 4], color: &str) {
    // A single visible pixel has no stroke length. Paint it only on a true range edge.
    if rect.width == 1 && rect.height == 1 {
        if edges.contains(&true) {
            out.rect_fill(rect, color);
        }
    } else if rect.width > 0 && rect.height > 0 {
        stroke_edges(out, rect, edges, color, true);
    }
}

fn stroke_edges(
    out: &mut SceneBuilder,
    rect: PixelRect,
    edges: [bool; 4],
    color: &str,
    dashed: bool,
) {
    // Half-pixel inset so a 1px stroke lands on the pixel grid.
    let x = f64::from(rect.left()) + 0.5;
    let y = f64::from(rect.top()) + 0.5;
    let right = f64::from(rect.right()) - 0.5;
    let bottom = f64::from(rect.bottom()) - 0.5;
    let mut cmds = Vec::with_capacity(8);
    for side in Side::ALL {
        if !edges[side.index()] {
            continue;
        }
        let (from, to) = match side {
            Side::Left => (PointF::new(x, bottom), PointF::new(x, y)),
            Side::Top => (PointF::new(x, y), PointF::new(right, y)),
            Side::Right => (PointF::new(right, y), PointF::new(right, bottom)),
            Side::Bottom => (PointF::new(right, bottom), PointF::new(x, bottom)),
        };
        if from == to {
            // A one pixel thick fragment has zero length edges. A butt cap
            // paints nothing, so fill the edge pixel directly.
            let top_left = match side {
                Side::Left | Side::Top => rect.top_left,
                Side::Right => Point {
                    x: rect.right() - 1,
                    y: rect.top(),
                },
                Side::Bottom => Point {
                    x: rect.left(),
                    y: rect.bottom() - 1,
                },
            };
            out.rect_fill(
                PixelRect {
                    top_left,
                    width: 1,
                    height: 1,
                },
                color,
            );
            continue;
        }
        cmds.extend([PathCmd::Move(from), PathCmd::Line(to)]);
    }
    if !cmds.is_empty() {
        out.stroke_path(
            &Path::new(&cmds),
            color,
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
}

#[cfg(test)]
mod tests {
    use super::*;

    use iron_canvas_core::scene::Primitive;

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
    #[test]
    fn zero_length_edges_paint_their_pixel() {
        // One-pixel-wide fragment with only its top edge.
        let mut scene = SceneBuilder::default();
        passive_outline(
            &mut scene,
            PixelRect {
                top_left: Point { x: 2, y: 3 },
                width: 1,
                height: 8,
            },
            [false, true, false, false],
            "#123456",
        );
        assert!(matches!(
            &scene.finish()[..],
            [Primitive::RectFill { rect, .. }]
                if *rect == PixelRect {
                    top_left: Point { x: 2, y: 3 },
                    width: 1,
                    height: 1,
                }
        ));

        // One-pixel-high fragment with only its left edge.
        let mut scene = SceneBuilder::default();
        passive_outline(
            &mut scene,
            PixelRect {
                top_left: Point { x: 4, y: 5 },
                width: 8,
                height: 1,
            },
            [true, false, false, false],
            "#123456",
        );
        assert!(matches!(
            &scene.finish()[..],
            [Primitive::RectFill { rect, .. }]
                if *rect == PixelRect {
                    top_left: Point { x: 4, y: 5 },
                    width: 1,
                    height: 1,
                }
        ));

        // An interior fragment with no true edges paints nothing.
        let mut scene = SceneBuilder::default();
        passive_outline(
            &mut scene,
            PixelRect {
                top_left: Point { x: 6, y: 7 },
                width: 5,
                height: 5,
            },
            [false; 4],
            "#123456",
        );
        assert!(scene.finish().is_empty());
    }
    #[test]
    fn formula_ref_colors_accept_the_palette_and_reject_beyond_it() {
        assert!(FormulaRefColor::new(0).is_ok());
        let last = FORMULA_REF_PALETTE.len() - 1;
        let color = FormulaRefColor::new(last).expect("last palette index");
        assert_eq!(color.color(), FORMULA_REF_PALETTE[last].0);
        assert_eq!(color.tint(), FORMULA_REF_PALETTE[last].1);
        assert_eq!(
            FormulaRefColor::new(FORMULA_REF_PALETTE.len()),
            Err(FormulaRefColorError::OutOfRange {
                index: FORMULA_REF_PALETTE.len(),
                palette_len: FORMULA_REF_PALETTE.len(),
            })
        );
    }
}
