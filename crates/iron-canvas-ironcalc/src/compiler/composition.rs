use super::merge::MergeRows;
use super::*;
use crate::axis_sizes::round_extent;
use iron_canvas_core::{
    Axis, AxisScroll, Point, Side,
    geometry::path::PointF,
    painter::{TextAlign, TextBaseline},
    scene_geometry::{AxisBandOptions, AxisError, GridGeometry, GridRange, sample_viewport_bands},
};
use ironcalc_base::expressions::utils::number_to_column;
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

fn header_origin(width: i32, height: i32, measured_header_width: Option<i32>) -> Point {
    Point {
        x: measured_header_width.unwrap_or(MIN_HEADER_WIDTH).min(width),
        y: HEADER_STRIP_HEIGHT.min(height),
    }
}

pub(super) fn scrollable_pane(
    workbook: &UserModel<'_>,
    sheet: SheetIndex,
    width: i32,
    height: i32,
    measured_header_width: Option<i32>,
) -> Result<ScrollablePane, String> {
    let frozen = FrozenAxes {
        rows: workbook.get_frozen_rows_count(sheet.get())?,
        cols: workbook.get_frozen_columns_count(sheet.get())?,
    };
    let origin = header_origin(width.max(0), height.max(0), measured_header_width);
    // Sample the frozen band only. This gives the same occupied space as
    // frame preparation even when the saved scroll origin needs normalization.
    let remaining = |pixels, frozen, last, extent: &mut dyn FnMut(i32) -> Result<f64, String>| {
        if frozen == 0 || pixels == 0 {
            return Ok(pixels);
        }
        if frozen == last {
            return Ok(0);
        }
        let bands = sample_viewport_bands(
            AxisBandOptions {
                scroll: AxisScroll {
                    first: 1,
                    offset: 0,
                },
                last: frozen,
                frozen,
                origin: 0,
                pixels,
            },
            extent,
        )
        .map_err(|error| format!("invalid frozen band: {error:?}"))?;
        Ok::<_, String>(pixels - bands.first().map_or(0, |band| band.extent))
    };
    Ok(ScrollablePane {
        width: remaining(
            width.max(0) - origin.x,
            frozen.cols,
            LAST_COLUMN,
            &mut |index| workbook.get_column_width(sheet.get(), index),
        )?,
        height: remaining(
            height.max(0) - origin.y,
            frozen.rows,
            LAST_ROW,
            &mut |index| workbook.get_row_height(sheet.get(), index),
        )?,
        frozen,
    })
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

        let bounds = geometry.cell_bounds();
        // Spill searches beyond the pane edges. Keep merges in that span
        // for spill checks, then keep the viewport merges for paint and queries.
        let spill_bounds = bounds.map(|mut range| {
            let margin = spill::COLUMN_LIMIT as i32;
            range.first.col = range.first.col.saturating_sub(margin);
            range.last.col = range.last.col.saturating_add(margin);
            range
        });
        let mut merges = self.read_merges(spill_bounds)?;
        let merge_rows = MergeRows::new(&merges, &geometry);
        merges.retain(|merge| bounds.is_some_and(|bounds| bounds.intersects(merge.range())));
        self.read_links(spill_bounds, &merges)?;

        // Draw ordinary cells first. Merges cover their contents and reuse their records.
        let mut scene = self.paint_cells(&geometry, frozen, &merge_rows)?;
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

    /// Read links after geometry. Keep links on visible cells, reachable
    /// spill sources, and retained merge anchors. Other links cannot paint.
    fn read_links(
        &mut self,
        spill_bounds: Option<GridRange>,
        merges: &[MergedCell],
    ) -> Result<(), WorksheetCompileError> {
        let Some(spill_bounds) = spill_bounds else {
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
            spill_bounds.contains(CellCoord {
                row: link.row,
                col: link.column,
            }) || anchors.contains(&(link.row, link.column))
        });
        self.links = links;
        Ok(())
    }

    /// Rounded extent for one axis index, read once per attempt.
    pub(super) fn rounded_extent(&mut self, axis: Axis, index: i32) -> Result<i32, String> {
        let dimensions = match axis {
            Axis::Row => &mut self.row_extents,
            Axis::Column => &mut self.column_extents,
        };
        if let Some(value) = dimensions.get(&index) {
            return Ok(*value);
        }
        let workbook = self.context.workbook;
        let sheet = self.context.sheet.get();
        let value = match axis {
            Axis::Row => workbook.get_row_height(sheet, index)?,
            Axis::Column => workbook.get_column_width(sheet, index)?,
        };
        let value = round_extent(value).ok_or("invalid axis extent")?;
        dimensions.insert(index, value);
        Ok(value)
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
            .rounded_extent(axis, first)
            .map_err(|error| self.error(cell, CellReadOperation::Request, error))?;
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
        // Reserve one stable width for the largest row label. File export uses
        // the same width so the page includes the complete last column. Invalid
        // metrics keep the narrow fallback instead of failing the frame.
        let origin = header_origin(viewport.width, viewport.height, measured_header_width);
        let rows = sample_viewport_bands(
            AxisBandOptions {
                scroll: AxisScroll {
                    first: first.row,
                    offset: viewport.scroll.offset_y,
                },
                last: LAST_ROW,
                frozen: frozen.rows,
                origin: origin.y,
                pixels: viewport.height - origin.y,
            },
            |i| self.rounded_extent(Axis::Row, i).map(f64::from),
        )
        .map_err(|e| self.axis_error(first, Axis::Row, e))?;
        let columns = sample_viewport_bands(
            AxisBandOptions {
                scroll: AxisScroll {
                    first: first.col,
                    offset: viewport.scroll.offset_x,
                },
                last: LAST_COLUMN,
                frozen: frozen.cols,
                origin: origin.x,
                pixels: viewport.width - origin.x,
            },
            |i| self.rounded_extent(Axis::Column, i).map(f64::from),
        )
        .map_err(|e| self.axis_error(first, Axis::Column, e))?;
        let clip = PixelRect {
            top_left: Point { x: 0, y: 0 },
            width: viewport.width,
            height: viewport.height,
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
        merge_rows: &MergeRows,
    ) -> Result<GridScene, WorksheetCompileError> {
        let cell_count: usize = geometry
            .panes
            .iter()
            .map(|p| p.rows.len() * p.columns.len())
            .sum();
        let clips = geometry.panes.len() * 2;
        let mut passes = ScenePasses::with_capacity(cell_count, clips);
        passes
            .fill
            .rect_fill(geometry.bounds, &self.context.theme.cell_bg);
        for pane in &geometry.panes {
            passes.push_clip(pane.clip);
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
                        bounds: PixelRect::from_axis(row, col),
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
                        text::CellTextPaint {
                            view,
                            links: &self.links,
                            placement: source.placement,
                            spill_clip: Some(source.clip),
                            cached: Some(spill.source_text(source)),
                        }
                        .paint(
                            &mut passes.text,
                            self.context,
                            self.metrics,
                            &mut self.lines,
                            &mut self.fonts,
                            &mut self.colors,
                        );
                    }
                }
            }
            passes.pop_clip();
        }
        // Header strips lie outside every pane clip. They share the background
        // pass, so no sixth pass is needed.
        self.paint_headers_and_separators(&mut passes.fill, geometry);
        Ok(GridScene {
            clip: geometry.bounds,
            passes: passes.finish(),
        })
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
