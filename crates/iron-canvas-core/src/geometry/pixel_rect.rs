use std::fmt::{self, Display};

use serde::{Deserialize, Serialize};

use super::{CanvasSize, Line, Point, Span};

/// A rectangle in logical (CSS) pixels on the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PixelRect {
    pub top_left: Point,
    pub width: i32,
    pub height: i32,
}

impl PixelRect {
    pub fn left(&self) -> i32 {
        self.top_left.x
    }
    pub fn top(&self) -> i32 {
        self.top_left.y
    }
    pub fn right(&self) -> i32 {
        self.top_left.x + self.width
    }
    pub fn bottom(&self) -> i32 {
        self.top_left.y + self.height
    }

    /// Return the line along the specified edge.
    pub fn edge(self, side: Side) -> Line {
        let vertical = |x| Line::V {
            x,
            span: Span {
                from: self.top(),
                to: self.bottom(),
            },
        };
        let horizontal = |y| Line::H {
            span: Span {
                from: self.left(),
                to: self.right(),
            },
            y,
        };
        match side {
            Side::Left => vertical(self.left()),
            Side::Top => horizontal(self.top()),
            Side::Right => vertical(self.right()),
            Side::Bottom => horizontal(self.bottom()),
        }
    }

    /// True when `point` is inside this half-open rectangle.
    ///
    /// The right and bottom edges are outside. This matches
    /// [`intersection`](Self::intersection), which rejects edge-only contact.
    pub fn contains(self, point: Point) -> bool {
        point.x >= self.left()
            && point.x < self.right()
            && point.y >= self.top()
            && point.y < self.bottom()
    }

    /// True when both extents are nonnegative and both far edges fit in `i32`.
    pub fn is_valid(self) -> bool {
        self.width >= 0
            && self.height >= 0
            && self.left().checked_add(self.width).is_some()
            && self.top().checked_add(self.height).is_some()
    }

    /// Return the positive-area overlap between two pixel rectangles.
    pub fn intersection(self, other: Self) -> Option<Self> {
        let left = self.left().max(other.left());
        let top = self.top().max(other.top());
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if left >= right || top >= bottom {
            return None;
        }

        Some(Self {
            top_left: Point { x: left, y: top },
            width: right - left,
            height: bottom - top,
        })
    }

    pub fn center(&self) -> Point {
        Point {
            x: self.left() + self.width / 2,
            y: self.top() + self.height / 2,
        }
    }
    /// Shrink by `dx` / `dy` on each side (negative values grow the rect).
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_canvas_core::{PixelRect, Point};
    /// let r = PixelRect { top_left: Point { x: 10, y: 20 }, width: 100, height: 50 };
    ///
    /// let shrunk = r.inset(2, 3);
    /// assert_eq!(shrunk.top_left, Point { x: 12, y: 23 });
    /// assert_eq!((shrunk.width, shrunk.height), (96, 44));
    ///
    /// let grown = r.inset(-1, -1);
    /// assert_eq!(grown.top_left, Point { x: 9, y: 19 });
    /// assert_eq!((grown.width, grown.height), (102, 52));
    /// ```
    pub fn inset(&self, dx: i32, dy: i32) -> Self {
        Self {
            top_left: Point {
                x: self.left() + dx,
                y: self.top() + dy,
            },

            width: self.width - 2 * dx,
            height: self.height - 2 * dy,
        }
    }

    /// True when this rectangle and the canvas share a positive area.
    pub fn intersects(&self, canvas: CanvasSize) -> bool {
        let left = f64::from(self.left());
        let top = f64::from(self.top());
        self.width > 0
            && self.height > 0
            && canvas.w > 0.0
            && canvas.h > 0.0
            && left < canvas.w
            && left + f64::from(self.width) > 0.0
            && top < canvas.h
            && top + f64::from(self.height) > 0.0
    }

    pub fn as_f64_tuple(self) -> (f64, f64, f64, f64) {
        (
            f64::from(self.left()),
            f64::from(self.top()),
            f64::from(self.width),
            f64::from(self.height),
        )
    }
}

/// Cardinal side of a rectangle.
///
/// Border paint uses [`PixelRect::edge`] to project the side onto a stroke
/// segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Top,
    Right,
    Bottom,
    Left,
}

impl Side {
    /// Return the line along this side of the rectangle.
    pub fn line(self, rect: PixelRect) -> Line {
        rect.edge(self)
    }

    /// All four sides in the renderer's explicit-stroke order.
    ///
    /// The order is observable where differently styled strokes overlap at a
    /// corner, so border paint must preserve it.
    pub const ALL: [Self; 4] = [Self::Left, Self::Top, Self::Right, Self::Bottom];

    /// Position in a side-keyed array, in [`Side::ALL`] order.
    pub const fn index(self) -> usize {
        match self {
            Side::Left => 0,
            Side::Top => 1,
            Side::Right => 2,
            Side::Bottom => 3,
        }
    }
}

// `index` must agree with `ALL`.
const _: () = {
    assert!(matches!(Side::ALL[Side::Left.index()], Side::Left));
    assert!(matches!(Side::ALL[Side::Top.index()], Side::Top));
    assert!(matches!(Side::ALL[Side::Right.index()], Side::Right));
    assert!(matches!(Side::ALL[Side::Bottom.index()], Side::Bottom));
};

/// Inline-CSS layout string (`left:Xpx;top:Ypx;width:Wpx;height:Hpx;`),
/// useful for setting a Leptos element's `style` attribute.
///
/// # Examples
///
/// ```
/// use iron_canvas_core::{PixelRect, Point};
/// let r = PixelRect { top_left: Point { x: 10, y: 20 }, width: 100, height: 50 };
/// assert_eq!(r.to_string(), "left:10px;top:20px;width:100px;height:50px;");
/// ```
impl Display for PixelRect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "left:{}px;top:{}px;width:{}px;height:{}px;",
            self.left(),
            self.top(),
            self.width,
            self.height
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: i32, height: i32) -> PixelRect {
        PixelRect {
            top_left: Point { x, y },
            width,
            height,
        }
    }

    #[test]
    fn contains_uses_half_open_edges() {
        let r = rect(10, 20, 5, 7);
        assert!(r.contains(Point { x: 10, y: 20 }));
        assert!(r.contains(Point { x: 14, y: 26 }));
        assert!(!r.contains(Point { x: 15, y: 26 }));
        assert!(!r.contains(Point { x: 14, y: 27 }));
        assert!(!r.contains(Point { x: 9, y: 20 }));
        assert!(!r.contains(Point { x: 10, y: 19 }));
    }

    #[test]
    fn is_valid_rejects_negative_extent_and_overflow() {
        assert!(rect(0, 0, 5, 5).is_valid());
        assert!(rect(0, 0, 0, 0).is_valid());
        assert!(!rect(0, 0, -1, 5).is_valid());
        assert!(!rect(0, 0, 5, -1).is_valid());
        assert!(!rect(i32::MAX, 0, 1, 1).is_valid());
        assert!(!rect(0, i32::MAX, 1, 1).is_valid());
    }

    #[test]
    fn canvas_overlap_requires_positive_area_on_both_sides() {
        let canvas = CanvasSize { w: 8.0, h: 8.0 };
        assert!(!rect(2, 2, 0, 3).intersects(canvas));
        assert!(!rect(2, 2, 3, 0).intersects(canvas));
        assert!(!rect(2, 2, -1, 3).intersects(canvas));
        let crossing_origin = rect(-2, -2, 3, 3);
        assert!(!crossing_origin.intersects(CanvasSize { w: 0.0, h: 8.0 }));
        assert!(!crossing_origin.intersects(CanvasSize { w: 8.0, h: 0.0 }));
        assert!(crossing_origin.intersects(CanvasSize { w: 0.5, h: 0.5 }));
    }

    #[test]
    fn intersection_returns_positive_overlap() {
        assert_eq!(
            rect(1, 2, 8, 7).intersection(rect(5, 4, 8, 9)),
            Some(rect(5, 4, 4, 5))
        );
    }

    #[test]
    fn intersection_rejects_edge_only_contact_and_disjoint_rects() {
        assert_eq!(rect(0, 0, 5, 5).intersection(rect(5, 0, 4, 4)), None);
        assert_eq!(rect(0, 0, 5, 5).intersection(rect(8, 8, 2, 2)), None);
    }

    #[test]
    fn intersection_returns_none_for_far_offscreen_rectangles() {
        assert_eq!(
            rect(i32::MIN, 0, 1, 1).intersection(rect(2, 0, 100, 96)),
            None
        );
    }

    #[test]
    fn intersection_clamps_to_canvas_bounds() {
        assert_eq!(
            rect(-3, -4, 10, 12).intersection(rect(0, 0, 100, 50)),
            Some(rect(0, 0, 7, 8))
        );
    }
}
