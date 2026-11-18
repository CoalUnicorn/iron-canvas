use super::*;
use crate::merge_range;
use iron_canvas_core::{
    Axis, Point, Side,
    geometry::path::PointF,
    painter::{TextAlign, TextBaseline},
    scene_geometry::{AxisCell, AxisError, GridGeometry, GridPane, GridRange, sample_bands},
};
use ironcalc_base::{expressions::utils::number_to_column, types::Border};
use std::collections::HashSet;

/// Height of the column-header strip, in logical pixels.
const HEADER_STRIP_HEIGHT: i32 = 24;

/// Font for header labels, in CSS `font` shorthand form.
const HEADER_FONT_CSS: &str = "12px sans-serif";

/// Padding added to the measured widest visible row label to get the
/// row-header strip width.
const HEADER_LABEL_PADDING: i32 = 16;

/// Floor for the row-header strip width.
const MIN_HEADER_WIDTH: i32 = 48;

/// Reserve room for the widest seven-digit row label. Continuous scrolling
/// must not move columns when a visible label crosses a digit boundary.
const HEADER_RESERVED_LABEL: &str = "8888888";

/// Measure the row-header strip width.
///
/// Compilation and file export call this function so both reserve the same
/// width. A shared width keeps the last exported column inside the page.
/// Return `None` when the metrics produce an invalid width.
pub(super) fn row_header_width(metrics: &dyn TextMetrics) -> Option<i32> {
    let measured = metrics.measure_text_width(HEADER_RESERVED_LABEL, HEADER_FONT_CSS);
    if !measured.is_finite() || measured < 0.0 {
        return None;
    }
    let measured = measured.ceil();
    if measured > f64::from(i32::MAX - HEADER_LABEL_PADDING) {
        return None;
    }
    Some((measured as i32 + HEADER_LABEL_PADDING).max(MIN_HEADER_WIDTH))
}

impl<'w, 'm> Attempt<'w, 'm> {
    /// Compose a complete worksheet viewport from current model data.
    pub(super) fn prepare(
        context: WorksheetContext<'w, 'm>,
        viewport: WorksheetViewport,
        metrics: &'w dyn TextMetrics,
    ) -> Result<PreparedWorksheet, WorksheetCompileError> {
        let header_width = row_header_width(metrics);
        Self::prepare_with_header_width(context, viewport, metrics, header_width)
    }

    /// Compose with a row-header width measured before this call.
    ///
    /// `measured` is the result of [`row_header_width`]. A caller that
    /// prepares many frames measures the fixed label once. `None` keeps the
    /// minimum width.
    pub(super) fn prepare_with_header_width(
        context: WorksheetContext<'w, 'm>,
        viewport: WorksheetViewport,
        metrics: &'w dyn TextMetrics,
        measured: Option<i32>,
    ) -> Result<PreparedWorksheet, WorksheetCompileError> {
        let mut attempt = Self::new(context, viewport, metrics, measured)?;
        attempt.compose()
    }

    /// Run each preparation phase in dependency order.
    fn compose(&mut self) -> Result<PreparedWorksheet, WorksheetCompileError> {
        let frozen = self.read_structure()?;
        let geometry = self.prepare_geometry(frozen)?;
        // Fetch the visible cell source before the spill planner reads any cell.
        self.prefetch_blocks(&geometry)?;

        // Metadata reads follow geometry and keep only records that can paint.
        let bounds = geometry.cell_bounds();
        let merges = self.read_merges(bounds)?;
        self.read_links(bounds, &merges)?;

        // Draw ordinary cells first. Merges cover their contents and reuse their records.
        let mut scene = self.paint_cells(&geometry, frozen, &merges)?;
        self.paint_merges(&geometry, &merges, &mut scene)?;

        // Keep query data in engine types. All reads stop before staging starts.
        Ok(PreparedWorksheet {
            scene,
            data: WorksheetQueryData {
                geometry,
                frozen,
                merges,
                links: std::mem::take(&mut self.links),
            },
            extended_style_reads: self.reads,
        })
    }
}

/// Whether a link on this cell can paint. Visible rows can supply or receive
/// spill text from the column span that the spill planner scans.
fn link_paints(bounds: GridRange, row: i32, column: i32) -> bool {
    let margin = spill::COLUMN_LIMIT as i32;
    (bounds.first.row..=bounds.last.row).contains(&row)
        && (bounds.first.col.saturating_sub(margin)..=bounds.last.col.saturating_add(margin))
            .contains(&column)
}

impl Attempt<'_, '_> {
    /// Validate the viewport and read the frozen counts.
    fn read_structure(&self) -> Result<FrozenAxes, WorksheetCompileError> {
        let viewport = self.viewport;
        let first = viewport.scroll.first_cell;
        if !(1..=LAST_ROW).contains(&first.row)
            || !(1..=LAST_COLUMN).contains(&first.col)
            || viewport.width < 0
            || viewport.height < 0
            || viewport.scroll.offset_x < 0
            || viewport.scroll.offset_y < 0
        {
            return Err(self.error(
                first,
                CellReadOperation::Request,
                "invalid viewport bounds".into(),
            ));
        }
        let sheet = self.context.sheet.get();
        let workbook = self.context.workbook;
        let frozen_rows = workbook
            .get_frozen_rows_count(sheet)
            .map_err(|e| self.error(first, CellReadOperation::Freeze, e))?;
        let frozen_cols = workbook
            .get_frozen_columns_count(sheet)
            .map_err(|e| self.error(first, CellReadOperation::Freeze, e))?;
        Ok(FrozenAxes {
            rows: frozen_rows,
            cols: frozen_cols,
        })
    }

    /// Copy the merges that reach the visible cells. The engine list is
    /// borrowed, so no offscreen merge is cloned. Every merge is validated
    /// before the filter uses its end cells.
    fn read_merges(
        &self,
        bounds: Option<GridRange>,
    ) -> Result<Vec<MergedCell>, WorksheetCompileError> {
        let Some(bounds) = bounds else {
            return Ok(Vec::new());
        };
        let first = self.viewport.scroll.first_cell;
        let worksheet = self.worksheet(first)?;
        let mut merges = Vec::new();
        for merge in &worksheet.merged_cells {
            if merge.row < 1
                || merge.column < 1
                || merge.width < 1
                || merge.height < 1
                || merge
                    .row
                    .checked_add(merge.height - 1)
                    .is_none_or(|v| v > LAST_ROW)
                || merge
                    .column
                    .checked_add(merge.width - 1)
                    .is_none_or(|v| v > LAST_COLUMN)
            {
                return Err(self.error(
                    CellCoord {
                        row: merge.row,
                        col: merge.column,
                    },
                    CellReadOperation::Merges,
                    "invalid merge bounds".into(),
                ));
            }
            if bounds.intersects(merge_range(*merge)) {
                merges.push(*merge);
            }
        }
        Ok(merges)
    }

    /// Read links after geometry. Keep links on visible cells, reachable
    /// spill sources, and retained merge anchors. Other links cannot paint.
    fn read_links(
        &mut self,
        bounds: Option<GridRange>,
        merges: &[MergedCell],
    ) -> Result<(), WorksheetCompileError> {
        let Some(bounds) = bounds else {
            return Ok(());
        };
        let first = self.viewport.scroll.first_cell;
        let mut links = self
            .context
            .workbook
            .get_links_list(self.context.sheet.get())
            .map_err(|e| self.error(first, CellReadOperation::Links, e))?;
        let anchors: HashSet<(i32, i32)> = merges
            .iter()
            .map(|merge| (merge.row, merge.column))
            .collect();
        links.retain(|link| {
            link_paints(bounds, link.row, link.column) || anchors.contains(&(link.row, link.column))
        });
        self.links = links;
        Ok(())
    }

    /// Validate a submitted axis origin against the live dimensions.
    ///
    /// A scrolling origin must name a cell with a positive extent and an offset
    /// inside that extent. An aligned origin inside the frozen band stays allowed
    /// for exports; a nonzero offset there is rejected.
    fn validate_scroll_axis(
        &mut self,
        axis: Axis,
        first: i32,
        offset: i32,
        frozen: i32,
        last: i32,
    ) -> Result<(), WorksheetCompileError> {
        let cell = match axis {
            Axis::Row => CellCoord { row: first, col: 1 },
            Axis::Column => CellCoord { row: 1, col: first },
        };
        // A frozen band that consumes the axis preserves the last position,
        // including its offset. No scrolling cell exists to invalidate it.
        if frozen >= last {
            return Ok(());
        }
        let extent = self
            .dimensions
            .extent(self.context.workbook, self.context.sheet.get(), axis, first)
            .map_err(|error| self.error(cell, CellReadOperation::Request, error))?;
        let extent = extent.round() as i32;
        if first <= frozen {
            if offset != 0 {
                return Err(self.error(
                    cell,
                    CellReadOperation::Request,
                    "scroll offset starts inside the frozen band".into(),
                ));
            }
            return Ok(());
        }
        if extent <= 0 {
            return Err(self.error(
                cell,
                CellReadOperation::Request,
                "scroll origin has no visible extent".into(),
            ));
        }
        if offset >= extent {
            return Err(self.error(
                cell,
                CellReadOperation::Request,
                "scroll offset is outside the first cell".into(),
            ));
        }
        Ok(())
    }

    fn prepare_geometry(
        &mut self,
        frozen: FrozenAxes,
    ) -> Result<GridGeometry, WorksheetCompileError> {
        let viewport = self.viewport;
        let first = viewport.scroll.first_cell;
        let workbook = self.context.workbook;
        let sheet = self.context.sheet.get();
        let measured_header_width = self.measured_header_width;
        self.validate_scroll_axis(
            Axis::Row,
            first.row,
            viewport.scroll.offset_y,
            frozen.rows,
            LAST_ROW,
        )?;
        self.validate_scroll_axis(
            Axis::Column,
            first.col,
            viewport.scroll.offset_x,
            frozen.cols,
            LAST_COLUMN,
        )?;
        let header_height = HEADER_STRIP_HEIGHT.min(viewport.height);
        // Reserve one stable width for the largest row label. File export uses
        // the same width so the page includes the complete last column. Invalid
        // metrics keep the narrow fallback instead of failing the frame.
        let header_width = measured_header_width
            .unwrap_or(MIN_HEADER_WIDTH)
            .min(viewport.width);
        let rows = sample_bands(
            first.row,
            LAST_ROW,
            frozen.rows,
            header_height,
            viewport.height - header_height,
            viewport.scroll.offset_y,
            |i| self.dimensions.extent(workbook, sheet, Axis::Row, i),
        )
        .map_err(|e| self.axis_error(first, Axis::Row, e))?;
        let columns = sample_bands(
            first.col,
            LAST_COLUMN,
            frozen.cols,
            header_width,
            viewport.width - header_width,
            viewport.scroll.offset_x,
            |i| self.dimensions.extent(workbook, sheet, Axis::Column, i),
        )
        .map_err(|e| self.axis_error(first, Axis::Column, e))?;
        let clip = PixelRect {
            top_left: Point { x: 0, y: 0 },
            width: viewport.width,
            height: viewport.height,
        };
        let origin = Point {
            x: header_width,
            y: header_height,
        };
        Ok(GridGeometry::new(clip, origin, rows, columns))
    }

    fn axis_error(
        &self,
        mut cell: CellCoord,
        axis: Axis,
        error: AxisError<String>,
    ) -> WorksheetCompileError {
        let index = match &error {
            AxisError::Bounds => None,
            AxisError::Extent { index } | AxisError::Read { index, .. } => Some(*index),
        };
        if let Some(index) = index {
            match axis {
                Axis::Row => cell.row = index,
                Axis::Column => cell.col = index,
            }
        }
        WorksheetCompileError {
            sheet: self.context.sheet,
            cell,
            operation: match axis {
                Axis::Row => CellReadOperation::RowHeight,
                Axis::Column => CellReadOperation::ColumnWidth,
            },
            message: format!("{error:?}"),
        }
    }

    fn paint_cells(
        &mut self,
        geometry: &GridGeometry,
        frozen: FrozenAxes,
        merges: &[MergedCell],
    ) -> Result<GridScene, WorksheetCompileError> {
        let cell_count: usize = geometry
            .panes
            .iter()
            .map(|p| p.rows.len() * p.columns.len())
            .sum();
        let clips = geometry.panes.len() * 2;
        let merge_rows = spill::MergeRows::new(merges, geometry.cell_bounds());
        let mut passes = std::array::from_fn(|index| {
            SceneBuilder::with_capacity(match index {
                2 => cell_count * 2 + clips,
                4 => cell_count * 3 + clips,
                _ => 0,
            })
        });
        passes[0].rect_fill(geometry.bounds, &self.context.theme.cell_bg);
        for pane in &geometry.panes {
            for pass in &mut passes {
                pass.push_clip(pane.clip);
            }
            for row in pane.rows.iter() {
                let limits = if pane
                    .columns
                    .first()
                    .is_some_and(|column| column.index <= frozen.cols)
                {
                    (1, frozen.cols)
                } else {
                    (frozen.cols + 1, LAST_COLUMN)
                };
                let spill = self.plan_spill(
                    row,
                    &pane.columns,
                    pane.clip,
                    limits,
                    merge_rows.row(row.index),
                )?;
                let mut cursor = spill.cursor();
                for col in pane.columns.iter() {
                    let cell = CellPlacement {
                        coordinate: CellCoord {
                            row: row.index,
                            col: col.index,
                        },
                        bounds: cell_rect(row, col),
                    };
                    let clip = cursor.clip(col.index);
                    let hide_left_grid = cursor.hides_grid(col.start);
                    let cached = cursor.text(col.index);
                    self.paint(cell, &mut passes, false, clip, hide_left_grid, cached)?;
                }
                for source in &spill.sources {
                    if pane
                        .columns
                        .binary_search_by_key(&source.placement.coordinate.col, |column| {
                            column.index
                        })
                        .is_err()
                    {
                        let view = self
                            .sources
                            .view(source.placement.coordinate)
                            .expect("spill source is read");
                        let cf =
                            cf::CfDecorationPaint::resolve(view.extended, self.context.workbook);
                        paint_text(
                            TextPaint {
                                view,
                                context: self.context,
                                metrics: self.metrics,
                                links: &self.links,
                                placement: source.placement,
                                spill_clip: Some(source.clip),
                                cf: &cf,
                                cached: Some(spill.source_text(source)),
                            },
                            &mut passes[4],
                            &mut self.lines,
                            &mut self.fonts,
                            &mut self.colors,
                        );
                    }
                }
            }
            for pass in &mut passes {
                pass.pop_clip();
            }
        }
        // Header strips lie outside every pane clip. They share the background
        // pass, so no sixth pass is needed.
        self.paint_headers_and_separators(&mut passes[0], geometry);
        Ok(GridScene {
            clip: geometry.bounds,
            passes: passes.into_iter().map(SceneBuilder::finish).collect(),
        })
    }

    fn paint_merges(
        &mut self,
        geometry: &GridGeometry,
        merges: &[MergedCell],
        scene: &mut GridScene,
    ) -> Result<(), WorksheetCompileError> {
        // Merges cover the completed ordinary-cell passes. Each pane uses the
        // same logical merge rectangle, translated by that pane's axis samples.
        for merge in merges.iter() {
            let range = merge_range(*merge);
            for fragment in geometry.fragments(range) {
                let pane = &geometry.panes[fragment.pane];
                let row = pane
                    .rows
                    .iter()
                    .find(|r| r.index == fragment.range.first.row)
                    .expect("fragment row belongs to pane");
                let col = pane
                    .columns
                    .iter()
                    .find(|c| c.index == fragment.range.first.col)
                    .expect("fragment column belongs to pane");
                let logical = self
                    .dimensions
                    .logical_rect(
                        self.context.workbook,
                        self.context.sheet.get(),
                        *merge,
                        row,
                        col,
                    )
                    .map_err(|e| self.error(range.first, CellReadOperation::Merges, e))?;
                let mut merged_passes = new_passes();
                for pass in &mut merged_passes {
                    pass.push_clip(pane.clip);
                }
                self.paint(
                    CellPlacement {
                        coordinate: range.first,
                        bounds: logical,
                    },
                    &mut merged_passes,
                    true,
                    None,
                    false,
                    None,
                )?;
                let show_merge_grid = self.show_grid && {
                    let view = self
                        .sources
                        .view(range.first)
                        .expect("merge anchor is read");
                    self.colors
                        .resolve(self.context.workbook, &view.extended.style.fill.color)
                        .is_empty()
                };
                self.paint_merge_borders(pane, range, show_merge_grid, &mut merged_passes);
                for pass in &mut merged_passes {
                    pass.pop_clip();
                }
                scene
                    .passes
                    .extend(merged_passes.into_iter().map(SceneBuilder::finish));
            }
        }
        Ok(())
    }

    fn paint_merge_borders(
        &mut self,
        pane: &GridPane,
        range: GridRange,
        show_merge_grid: bool,
        passes: &mut [SceneBuilder; 5],
    ) {
        // IronCalc stores the border on each perimeter cell. Reuse the
        // views fetched by the ordinary pass, including partial edges.
        for row in pane.rows.iter() {
            if !(range.first.row..=range.last.row).contains(&row.index) {
                continue;
            }
            for col in pane.columns.iter() {
                if !(range.first.col..=range.last.col).contains(&col.index) {
                    continue;
                }
                let coord = CellCoord {
                    row: row.index,
                    col: col.index,
                };
                let view = self.sources.view(coord).expect("merge perimeter is read");
                let b = &view.extended.style.border;
                let border = Border {
                    left: (coord.col == range.first.col)
                        .then(|| b.left.clone())
                        .flatten(),
                    right: (coord.col == range.last.col)
                        .then(|| b.right.clone())
                        .flatten(),
                    top: (coord.row == range.first.row)
                        .then(|| b.top.clone())
                        .flatten(),
                    bottom: (coord.row == range.last.row)
                        .then(|| b.bottom.clone())
                        .flatten(),
                    ..Default::default()
                };
                let rect = cell_rect(row, col);
                let (grid_side, border_side) = passes.split_at_mut(3);
                borders::compile_borders(
                    &mut border_side[0],
                    &mut grid_side[2],
                    self.context,
                    &mut self.colors,
                    &border,
                    rect,
                    borders::GridEdges::default(),
                );
                if show_merge_grid {
                    for (edge, side, item) in [
                        (coord.col == range.first.col, Side::Left, &border.left),
                        (coord.col == range.last.col, Side::Right, &border.right),
                        (coord.row == range.first.row, Side::Top, &border.top),
                        (coord.row == range.last.row, Side::Bottom, &border.bottom),
                    ] {
                        if edge && item.is_none() {
                            passes[2].stroke_line(
                                side.line(rect),
                                &self.context.theme.grid_color,
                                1.0,
                            );
                        }
                    }
                }
            }
        }
    }

    fn paint_headers_and_separators(&self, out: &mut SceneBuilder, geometry: &GridGeometry) {
        let theme = self.context.theme;
        for (axis, bands) in [
            (Axis::Row, &geometry.row_bands),
            (Axis::Column, &geometry.column_bands),
        ] {
            if bands.len() > 1 {
                let split = bands[1].start;
                let rect = match axis {
                    Axis::Row => PixelRect {
                        top_left: Point {
                            x: geometry.origin.x,
                            y: split,
                        },
                        width: geometry.bounds.width - geometry.origin.x,
                        height: 0,
                    },
                    Axis::Column => PixelRect {
                        top_left: Point {
                            x: split,
                            y: geometry.origin.y,
                        },
                        width: 0,
                        height: geometry.bounds.height - geometry.origin.y,
                    },
                };
                out.stroke_line(
                    match axis {
                        Axis::Row => Side::Top,
                        Axis::Column => Side::Left,
                    }
                    .line(rect),
                    &theme.grid_separator_color,
                    2.0,
                );
            }
        }
        self.headers(out, geometry);
    }

    fn headers(&self, out: &mut SceneBuilder, geometry: &GridGeometry) {
        let origin = geometry.origin;
        let theme = self.context.theme;
        let font = HEADER_FONT_CSS;
        out.rect_fill(
            PixelRect {
                top_left: Point { x: 0, y: 0 },
                width: geometry.bounds.width,
                height: origin.y,
            },
            &theme.header_bg,
        );
        out.rect_fill(
            PixelRect {
                top_left: Point { x: 0, y: 0 },
                width: origin.x,
                height: geometry.bounds.height,
            },
            &theme.header_bg,
        );
        for (axis, bands) in [
            (Axis::Row, &geometry.row_bands),
            (Axis::Column, &geometry.column_bands),
        ] {
            for band in bands {
                let clip = match axis {
                    Axis::Row => PixelRect {
                        top_left: Point {
                            x: 0,
                            y: band.start,
                        },
                        width: origin.x,
                        height: band.extent,
                    },
                    Axis::Column => PixelRect {
                        top_left: Point {
                            x: band.start,
                            y: 0,
                        },
                        width: band.extent,
                        height: origin.y,
                    },
                };
                out.push_clip(clip);
                for cell in band.cells.iter() {
                    let rect = match axis {
                        Axis::Row => PixelRect {
                            top_left: Point {
                                x: 0,
                                y: cell.start,
                            },
                            width: origin.x,
                            height: cell.extent,
                        },
                        Axis::Column => PixelRect {
                            top_left: Point {
                                x: cell.start,
                                y: 0,
                            },
                            width: cell.extent,
                            height: origin.y,
                        },
                    };
                    let label = match axis {
                        Axis::Row => cell.index.to_string(),
                        Axis::Column => number_to_column(cell.index).unwrap_or_default(),
                    };
                    out.push_clip(rect);
                    out.fill_text(
                        &label,
                        PointF::new(f64::from(rect.center().x), f64::from(rect.center().y)),
                        font,
                        &theme.header_text_color,
                        TextAlign::Center,
                        TextBaseline::Middle,
                    );
                    out.pop_clip();
                    out.stroke_line(
                        match axis {
                            Axis::Row => Side::Bottom,
                            Axis::Column => Side::Right,
                        }
                        .line(rect),
                        &theme.header_border_color,
                        1.0,
                    );
                }
                out.pop_clip();
            }
        }
        let top = PixelRect {
            top_left: Point { x: 0, y: 0 },
            width: geometry.bounds.width,
            height: origin.y,
        };
        let left = PixelRect {
            top_left: Point { x: 0, y: 0 },
            width: origin.x,
            height: geometry.bounds.height,
        };
        out.stroke_line(Side::Bottom.line(top), &theme.header_border_color, 1.0);
        out.stroke_line(Side::Right.line(left), &theme.header_border_color, 1.0);
    }
}

pub(super) fn cell_rect(row: &AxisCell, col: &AxisCell) -> PixelRect {
    PixelRect {
        top_left: Point {
            x: col.start,
            y: row.start,
        },
        width: col.extent,
        height: row.extent,
    }
}

/// Cached rounded axis extents for one compilation.
///
/// The cache is source agnostic. Each read names the workbook and sheet that
/// supply missing extents, so the cache borrows nothing.
#[derive(Default)]
pub(super) struct Dimensions {
    rows: HashMap<i32, i32>,
    cols: HashMap<i32, i32>,
}
impl Dimensions {
    pub(super) fn extent(
        &mut self,
        workbook: &UserModel<'_>,
        sheet: u32,
        axis: Axis,
        index: i32,
    ) -> Result<f64, String> {
        let dimensions = match axis {
            Axis::Row => &mut self.rows,
            Axis::Column => &mut self.cols,
        };
        if let Some(v) = dimensions.get(&index) {
            return Ok(f64::from(*v));
        }
        let value = match axis {
            Axis::Row => workbook.get_row_height(sheet, index)?,
            Axis::Column => workbook.get_column_width(sheet, index)?,
        };
        if !value.is_finite() || value < 0.0 || value.round() > f64::from(i32::MAX) {
            return Err("invalid axis extent".into());
        }
        let value = value.round() as i32;
        dimensions.insert(index, value);
        Ok(f64::from(value))
    }
    fn sum(
        &mut self,
        workbook: &UserModel<'_>,
        sheet: u32,
        axis: Axis,
        first: i32,
        end: i32,
    ) -> Result<i32, String> {
        let mut total = 0_i32;
        for i in first..end {
            total = total
                .checked_add(self.extent(workbook, sheet, axis, i)? as i32)
                .ok_or("merge extent overflow")?;
        }
        Ok(total)
    }
    fn logical_rect(
        &mut self,
        workbook: &UserModel<'_>,
        sheet: u32,
        merge: MergedCell,
        row: &AxisCell,
        col: &AxisCell,
    ) -> Result<PixelRect, String> {
        let x = col
            .start
            .checked_sub(self.sum(workbook, sheet, Axis::Column, merge.column, col.index)?)
            .ok_or("merge position overflow")?;
        let y = row
            .start
            .checked_sub(self.sum(workbook, sheet, Axis::Row, merge.row, row.index)?)
            .ok_or("merge position overflow")?;
        let rect = PixelRect {
            top_left: Point { x, y },
            width: self.sum(
                workbook,
                sheet,
                Axis::Column,
                merge.column,
                merge.column + merge.width,
            )?,
            height: self.sum(
                workbook,
                sheet,
                Axis::Row,
                merge.row,
                merge.row + merge.height,
            )?,
        };
        if !rect.is_valid() {
            return Err("merge rectangle overflow".into());
        }
        Ok(rect)
    }
}
