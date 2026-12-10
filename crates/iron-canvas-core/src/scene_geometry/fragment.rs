//! Visible range fragments and reference hit tests.

use crate::{PixelRect, Point, Side};

use super::{CellCoord, GridPane, GridRange};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeFragment {
    pub pane: usize,
    pub range: GridRange,
    pub rect: PixelRect,
    /// Sides of `rect` that are true range edges, keyed by [`Side::index`].
    /// A clipped edge is false.
    pub edges: [bool; 4],
}

/// Which part of a formula-reference rectangle the pointer hits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefZone {
    Body,
    Edge(Side),
    Corner(RefCorner),
}

/// One of the four corners of a formula-reference rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl RangeFragment {
    /// Classify a point within `pad` pixels of this fragment's edges.
    ///
    /// The hit margin extends past true range edges only. A clipped edge
    /// cannot be a target. A body hit requires a point inside the fragment.
    pub fn ref_zone(self, point: Point, pad: i32) -> Option<RefZone> {
        let rect = self.rect;
        let x = i64::from(point.x);
        let y = i64::from(point.y);
        let left = i64::from(rect.left());
        let top = i64::from(rect.top());
        let right = i64::from(rect.right());
        let bottom = i64::from(rect.bottom());
        let pad = i64::from(pad);
        let left_edge = self.edges[Side::Left.index()];
        let right_edge = self.edges[Side::Right.index()];
        let top_edge = self.edges[Side::Top.index()];
        let bottom_edge = self.edges[Side::Bottom.index()];

        if x < left - pad || x > right + pad || y < top - pad || y > bottom + pad {
            return None;
        }

        // Use the same half-open bounds as cell hit tests at clipped edges.
        // This also stops the margin of an adjacent true edge at the split.
        if (!left_edge && x < left)
            || (!right_edge && x >= right)
            || (!top_edge && y < top)
            || (!bottom_edge && y >= bottom)
        {
            return None;
        }

        let near_left = left_edge && (x - left).abs() <= pad;
        let near_right = right_edge && (x - right).abs() <= pad;
        let near_top = top_edge && (y - top).abs() <= pad;
        let near_bottom = bottom_edge && (y - bottom).abs() <= pad;

        let corner = match (near_top, near_right, near_bottom, near_left) {
            (true, _, _, true) => Some(RefCorner::TopLeft),
            (true, true, _, _) => Some(RefCorner::TopRight),
            (_, _, true, true) => Some(RefCorner::BottomLeft),
            (_, true, true, _) => Some(RefCorner::BottomRight),
            _ => None,
        };
        if let Some(corner) = corner {
            return Some(RefZone::Corner(corner));
        }

        if near_top {
            return Some(RefZone::Edge(Side::Top));
        }
        if near_bottom {
            return Some(RefZone::Edge(Side::Bottom));
        }
        if near_left {
            return Some(RefZone::Edge(Side::Left));
        }
        if near_right {
            return Some(RefZone::Edge(Side::Right));
        }

        rect.contains(point).then_some(RefZone::Body)
    }
}

/// Build a [`Side`]-keyed edge array from a per-side predicate.
fn side_flags(mut edge: impl FnMut(Side) -> bool) -> [bool; 4] {
    let mut edges = [false; 4];
    for side in Side::ALL {
        edges[side.index()] = edge(side);
    }
    edges
}
impl GridPane {
    pub(super) fn fragment(&self, pane: usize, range: GridRange) -> Option<RangeFragment> {
        let mut rows = self
            .rows
            .iter()
            .filter(|r| (range.first.row..=range.last.row).contains(&r.index));
        let mut cols = self
            .columns
            .iter()
            .filter(|c| (range.first.col..=range.last.col).contains(&c.index));
        let r1 = rows.next()?;
        let r2 = rows.next_back().unwrap_or(r1);
        let c1 = cols.next()?;
        let c2 = cols.next_back().unwrap_or(c1);
        let rect = PixelRect {
            top_left: Point {
                x: c1.start,
                y: r1.start,
            },
            width: c2.start + c2.extent - c1.start,
            height: r2.start + r2.extent - r1.start,
        }
        .intersection(self.clip)?;
        Some(RangeFragment {
            pane,
            range: GridRange {
                first: CellCoord {
                    row: r1.index,
                    col: c1.index,
                },
                last: CellCoord {
                    row: r2.index,
                    col: c2.index,
                },
            },
            rect,
            edges: side_flags(|side| match side {
                Side::Left => range.first.col >= self.range.first.col && rect.left() == c1.start,
                Side::Top => range.first.row >= self.range.first.row && rect.top() == r1.start,
                Side::Right => {
                    range.last.col <= self.range.last.col && rect.right() == c2.start + c2.extent
                }
                Side::Bottom => {
                    range.last.row <= self.range.last.row && rect.bottom() == r2.start + r2.extent
                }
            }),
        })
    }
}
