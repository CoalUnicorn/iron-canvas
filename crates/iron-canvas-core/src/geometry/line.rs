use serde::{Deserialize, Serialize};

/// An axis-aligned line segment on the canvas.
///
/// Named fields per variant so callers can't transpose the scalars.
/// `offset_cross` shifts perpendicular to the line's direction — used by
/// double borders, which draw two parallel lines at ±1 on the cross-axis.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Line {
    H { span: Span, y: i32 },
    V { x: i32, span: Span },
}

impl Line {
    /// Move the line by `d` perpendicular to its direction.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_canvas_core::{Line, Span};
    /// let h = Line::H { span: Span { from: 0, to: 100 }, y: 10 };
    /// // H runs horizontally, so cross-axis is y.
    /// assert_eq!(
    ///     h.offset_cross(5),
    ///     Line::H { span: Span { from: 0, to: 100 }, y: 15 },
    /// );
    /// ```
    pub fn offset_cross(self, d: i32) -> Self {
        match self {
            Line::H { span, y } => Line::H { span, y: y + d },
            Line::V { span, x } => Line::V { span, x: x + d },
        }
    }

    /// Grow the segment by `d` pixels at each end, along its own direction.
    ///
    /// Borders are butt-capped, so a stroke ends exactly at its endpoint. Where
    /// two perpendicular edges meet at a cell corner the thicker one leaves an
    /// uncovered notch; extending each edge by half its width fills it (a manual
    /// miter).
    ///
    /// ```
    /// use iron_canvas_core::{Line, Span};
    /// let h = Line::H { span: Span { from: 10, to: 100 }, y: 5 };
    /// assert_eq!(
    ///     h.extend(2),
    ///     Line::H { span: Span { from: 8, to: 102 }, y: 5 },
    /// );
    /// ```
    pub fn extend(self, d: i32) -> Self {
        match self {
            Line::H { span, y } => Line::H {
                span: span.extend(d),
                y,
            },
            Line::V { span, x } => Line::V {
                x,
                span: span.extend(d),
            },
        }
    }
}

/// Endpoints of an axis-aligned line. The line covers `from` through `to`;
/// `to - from` is its pixel length.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub from: i32,
    pub to: i32,
}

impl Span {
    /// Move `from` down and `to` up by `d` pixels, along the segment.
    /// Negative `d` shrinks it instead.
    ///
    /// # Examples
    ///
    /// ```
    /// use iron_canvas_core::Span;
    /// assert_eq!(
    ///     Span { from: 10, to: 100 }.extend(2),
    ///     Span { from: 8, to: 102 },
    /// );
    /// ```
    pub fn extend(self, d: i32) -> Span {
        Span {
            from: self.from - d,
            to: self.to + d,
        }
    }
}
