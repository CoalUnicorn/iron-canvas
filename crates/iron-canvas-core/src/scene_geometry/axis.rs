//! Sample row and column bands for the viewport.

use std::rc::Rc;

use crate::{AxisScroll, PixelRect, Point};

/// The row or column dimension of the grid.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Axis {
    Row,
    Column,
}

/// Position and extent of one sampled row or column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxisCell {
    pub index: i32,
    pub start: i32,
    pub extent: i32,
}

impl PixelRect {
    /// Build a cell rectangle from its row and column slots.
    pub fn from_axis(row: &AxisCell, col: &AxisCell) -> Self {
        Self {
            top_left: Point {
                x: col.start,
                y: row.start,
            },
            width: col.extent,
            height: row.extent,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AxisBand {
    pub first_index: i32,
    pub last_index: i32,
    pub start: i32,
    pub extent: i32,
    /// True for the frozen band. The scrolling band is `!frozen`, and its
    /// `start` is the frozen band's end when one exists. Used to locate the
    /// scrollable pane without re-reading freeze counts.
    pub frozen: bool,
    /// Cells this band covers. Every pane on this axis holds this same slice.
    pub cells: Rc<[AxisCell]>,
}

impl AxisBand {
    pub(super) fn contains_pixel(&self, pixel: i32) -> bool {
        pixel >= self.start && pixel < self.start + self.extent
    }

    pub(super) fn cell_index_at(&self, pixel: i32) -> Option<i32> {
        self.cells
            .iter()
            .find(|cell| pixel >= cell.start && pixel < cell.start + cell.extent)
            .map(|cell| cell.index)
    }

    /// Return an error if a band or cell end does not fit in `i32`.
    pub(super) fn trailing_edge_near(
        &self,
        pixel: i32,
        tolerance: i32,
    ) -> Result<Option<i32>, AxisError<std::convert::Infallible>> {
        let band_end = self
            .start
            .checked_add(self.extent)
            .ok_or(AxisError::Bounds)?;
        // The split pixel can hit the trailing frozen edge.
        if pixel < self.start || pixel > band_end {
            return Ok(None);
        }
        let hot = pixel.saturating_add(tolerance);
        for cell in self.cells.iter() {
            let end = cell
                .start
                .checked_add(cell.extent)
                .ok_or(AxisError::Extent { index: cell.index })?;
            let visible = end >= self.start && end <= band_end;
            if visible && (end - pixel).abs() <= tolerance {
                return Ok(Some(cell.index));
            }
            if end > hot {
                break;
            }
        }
        Ok(None)
    }
}

/// Retain hidden indices at the viewport edge without adding another visible cell.
fn sample_band_axis<E>(
    first: i32,
    last: i32,
    pixels: i32,
    offset: i32,
    extent: &mut impl FnMut(i32) -> Result<f64, E>,
) -> Result<(Vec<AxisCell>, i32), AxisError<E>> {
    let mut last_index = first - 1;
    let cells = sample_axis(first, last, pixels, offset, |index| {
        let value = extent(index)?;
        last_index = index;
        Ok(value)
    })?;
    if cells
        .last()
        .is_some_and(|cell| cell.start + cell.extent == pixels)
    {
        while last_index < last {
            let index = last_index + 1;
            let value = extent(index).map_err(|error| AxisError::Read { index, error })?;
            if !value.is_finite() || value < 0.0 || value.round() > f64::from(i32::MAX) {
                return Err(AxisError::Extent { index });
            }
            if value.round() > 0.0 {
                break;
            }
            last_index = index;
        }
    }
    Ok((cells, last_index))
}

/// Sample the frozen band first, then the scrolling band. Both are bounded by
/// the viewport. A frozen band can consume the entire drawable extent.
///
/// `offset` applies only to the scrolling band. Frozen bands never move.
pub fn sample_bands<E>(
    first: i32,
    last: i32,
    frozen: i32,
    origin: i32,
    pixels: i32,
    offset: i32,
    extent: impl FnMut(i32) -> Result<f64, E>,
) -> Result<Vec<AxisBand>, AxisError<E>> {
    sample_viewport_bands(
        AxisBandOptions {
            scroll: AxisScroll { first, offset },
            last,
            frozen,
            origin,
            pixels,
        },
        extent,
    )
}

/// Inputs for sampling the frozen and scrolling bands on one axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxisBandOptions {
    /// First scrolling index and the pixels removed from its start.
    pub scroll: AxisScroll,
    /// Last index on the axis, inclusive.
    pub last: i32,
    /// Number of frozen indices, starting at 1.
    pub frozen: i32,
    /// Start of the grid on this axis, in canvas pixels.
    pub origin: i32,
    /// Available pixels from `origin` to the viewport edge.
    pub pixels: i32,
}

/// Sample the frozen band first, then the scrolling band.
pub fn sample_viewport_bands<E>(
    options: AxisBandOptions,
    mut extent: impl FnMut(i32) -> Result<f64, E>,
) -> Result<Vec<AxisBand>, AxisError<E>> {
    let AxisBandOptions {
        scroll: AxisScroll { first, offset },
        last,
        frozen,
        origin,
        pixels,
    } = options;
    if first < 1
        || first > last
        || frozen < 0
        || frozen > last
        || origin < 0
        || pixels < 0
        || offset < 0
        || origin.checked_add(pixels).is_none()
    {
        return Err(AxisError::Bounds);
    }
    let mut bands = Vec::new();
    let mut used = 0;
    if frozen > 0 && pixels > 0 {
        let (mut cells, last_index) = sample_band_axis(1, frozen, pixels, 0, &mut extent)?;
        used = cells.last().map_or(0, |c| c.start + c.extent).min(pixels);
        for cell in &mut cells {
            cell.start = cell
                .start
                .checked_add(origin)
                .ok_or(AxisError::Extent { index: cell.index })?;
            cell.start
                .checked_add(cell.extent)
                .ok_or(AxisError::Extent { index: cell.index })?;
        }
        bands.push(AxisBand {
            first_index: 1,
            last_index,
            start: origin,
            extent: used,
            frozen: true,
            cells: cells.into(),
        });
    }
    if used < pixels && frozen < last {
        let start = origin + used;
        let scroll_extent = pixels - used;
        let (mut cells, last_index) = sample_band_axis(
            first.max(frozen + 1),
            last,
            scroll_extent,
            offset,
            &mut extent,
        )?;
        for cell in &mut cells {
            cell.start = cell
                .start
                .checked_add(start)
                .ok_or(AxisError::Extent { index: cell.index })?;
            cell.start
                .checked_add(cell.extent)
                .ok_or(AxisError::Extent { index: cell.index })?;
        }
        bands.push(AxisBand {
            first_index: first.max(frozen + 1),
            last_index,
            start,
            extent: scroll_extent,
            frozen: false,
            cells: cells.into(),
        });
    }
    Ok(bands)
}

#[derive(Debug, PartialEq)]
pub enum AxisError<E> {
    Bounds,
    Extent { index: i32 },
    Read { index: i32, error: E },
}

/// Sample only the visible window. Zero extents are skipped within `last`.
/// The final cell keeps its full extent so text aligns before viewport clipping.
///
/// `offset` is the pixel distance removed from the start of `first`. The first
/// slot can therefore start before zero. The caller normalizes `first` to a
/// visible cell before sampling.
pub fn sample_axis<E>(
    first: i32,
    last: i32,
    pixels: i32,
    offset: i32,
    mut extent: impl FnMut(i32) -> Result<f64, E>,
) -> Result<Vec<AxisCell>, AxisError<E>> {
    if first < 1 || first > last || pixels < 0 || offset < 0 {
        return Err(AxisError::Bounds);
    }
    let mut cells = Vec::new();
    let mut cursor = offset.checked_neg().ok_or(AxisError::Bounds)?;
    for index in first..=last {
        if cursor >= pixels {
            break;
        }
        let value = extent(index).map_err(|error| AxisError::Read { index, error })?;
        if !value.is_finite() || value < 0.0 || value.round() > f64::from(i32::MAX) {
            return Err(AxisError::Extent { index });
        }
        let size = value.round() as i32;
        let end = cursor
            .checked_add(size)
            .ok_or(AxisError::Extent { index })?;
        if size > 0 {
            cells.push(AxisCell {
                index,
                start: cursor,
                extent: size,
            });
        }
        cursor = end;
    }
    Ok(cells)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sampling_is_bounded_and_preserves_the_final_full_cell() {
        let mut reads = Vec::new();
        let slots = sample_axis(2, 100, 25, 0, |i| {
            reads.push(i);
            Ok::<_, ()>(if i == 2 { 0.0 } else { 20.0 })
        })
        .unwrap();
        assert_eq!(reads, [2, 3, 4]);
        assert_eq!(
            slots.last(),
            Some(&AxisCell {
                index: 4,
                start: 20,
                extent: 20
            })
        );
        let mut reads = 0;
        assert!(
            sample_axis(1, 4, 20, 0, |_| {
                reads += 1;
                Ok::<_, ()>(0.0)
            })
            .unwrap()
            .is_empty()
        );
        assert_eq!(reads, 4);
    }
    #[test]
    fn invalid_extents_and_overflow_are_errors() {
        for extent in [-1.0, f64::NAN, f64::INFINITY, f64::from(i32::MAX) + 1.0] {
            assert!(sample_axis(1, 2, 20, 0, |_| Ok::<_, ()>(extent)).is_err());
        }
        assert!(sample_axis(1, 2, i32::MAX, 0, |_| Ok::<_, ()>(f64::from(i32::MAX - 1))).is_err());
        assert!(sample_axis(1, 2, 20, -1, |_| Ok::<_, ()>(10.0)).is_err());
    }

    #[test]
    fn frozen_band_consumes_viewport_without_reading_scroll_window() {
        let mut reads = Vec::new();
        let bands = sample_bands(90, 100, 5, 24, 25, 0, |i| {
            reads.push(i);
            Ok::<_, ()>(20.0)
        })
        .unwrap();
        assert_eq!(reads, [1, 2]);
        assert_eq!(bands.len(), 1);
        assert_eq!(bands[0].extent, 25);
        assert_eq!(bands[0].cells[1].extent, 20);
    }

    #[test]
    fn hidden_frozen_axes_leave_room_for_scroll_and_bounds_are_checked() {
        let bands = sample_bands(1, 10, 2, 24, 50, 0, |i| {
            Ok::<_, ()>(if i <= 2 { 0.0 } else { 20.0 })
        })
        .unwrap();
        assert_eq!(bands[0].extent, 0);
        assert_eq!(bands[1].cells[0].index, 3);
        assert!(sample_bands(1, 10, 11, 0, 10, 0, |_| Ok::<_, ()>(20.0)).is_err());
        assert!(sample_bands(1, 10, 0, i32::MAX, 10, 0, |_| Ok::<_, ()>(20.0)).is_err());
    }

    #[test]
    fn exact_viewport_boundary_stops_before_the_next_visible_cell() {
        let mut reads = Vec::new();
        let bands = sample_bands(1, 10, 0, 0, 40, 0, |index| {
            reads.push(index);
            Ok::<_, ()>(if (3..=4).contains(&index) { 0.0 } else { 20.0 })
        })
        .unwrap();
        assert_eq!(reads, [1, 2, 3, 4, 5]);
        assert_eq!(bands[0].last_index, 4);
        assert_eq!(bands[0].cells.len(), 2);
    }

    #[test]
    fn offset_sampling_keeps_partly_visible_first_and_last_cells() {
        let mut reads = Vec::new();
        let bands = sample_bands(10, 100, 0, 0, 25, 7, |index| {
            reads.push(index);
            Ok::<_, ()>(20.0)
        })
        .unwrap();
        assert_eq!(reads, [10, 11]);
        assert_eq!(
            bands[0].cells.as_ref(),
            [
                AxisCell {
                    index: 10,
                    start: -7,
                    extent: 20
                },
                AxisCell {
                    index: 11,
                    start: 13,
                    extent: 20
                },
            ]
        );
        // Offset zero stops exactly at the band end; extent - 1 keeps the last
        // visible cell and starts the next one at the far edge.
        let exact = sample_bands(10, 100, 0, 0, 20, 0, |_| Ok::<_, ()>(20.0)).unwrap();
        assert_eq!(exact[0].cells.len(), 1);
        let edge = sample_bands(10, 100, 0, 0, 20, 19, |_| Ok::<_, ()>(20.0)).unwrap();
        assert_eq!(edge[0].cells.len(), 2);
        assert_eq!(edge[0].cells[0].start, -19);
        assert_eq!(edge[0].cells[1].start, 1);
        assert_eq!(edge[0].last_index, 11);
    }

    #[test]
    fn offsets_apply_only_to_the_scrolling_band() {
        let bands = sample_bands(5, 100, 1, 24, 60, 7, |index| {
            Ok::<_, ()>(if index == 1 { 20.0 } else { 30.0 })
        })
        .unwrap();
        assert_eq!(bands.len(), 2);
        assert_eq!(bands[0].start, 24);
        assert_eq!(bands[0].cells[0].start, 24);
        assert_eq!(bands[1].start, 44);
        assert_eq!(bands[1].cells[0].index, 5);
        assert_eq!(bands[1].cells[0].start, 37);
    }
}
