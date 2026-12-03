//! Position measured lines and check the clip.

use crate::PixelRect;
use crate::painter::TextAlign;

use super::{TextFont, TextLine, TextLineMetrics, TextVerticalAlign};

/// Bounds, clip, alignment, and spacing for text placement.
#[derive(Debug, Clone, Copy)]
pub struct TextPlacement {
    pub bounds: PixelRect,
    pub clip: PixelRect,
    pub horizontal: TextAlign,
    pub vertical: TextVerticalAlign,
    pub horizontal_padding: f64,
    pub vertical_inset: f64,
}

/// Overflow measured against the layout width and the clip rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextOverflow {
    /// A line is wider than the layout bounds after padding.
    pub exceeds_width: bool,
    /// A positioned line extends beyond the clip rectangle.
    pub exceeds_clip: bool,
}

impl TextPlacement {
    /// Wrap and position text. Return true if text exceeds the usable width or clip.
    pub fn layout_into(
        self,
        font: TextFont<'_>,
        line_metrics: TextLineMetrics,
        text: &str,
        wrap: bool,
        out: &mut Vec<TextLine>,
    ) -> bool {
        let overflow = self.layout_with_overflow(font, line_metrics, text, wrap, out);
        overflow.exceeds_width || overflow.exceeds_clip
    }

    /// Wrap and position text. Report width and clip overflow separately.
    pub fn layout_with_overflow(
        self,
        font: TextFont<'_>,
        line_metrics: TextLineMetrics,
        text: &str,
        wrap: bool,
        out: &mut Vec<TextLine>,
    ) -> TextOverflow {
        let usable_w = f64::from(self.bounds.width) - 2.0 * self.horizontal_padding;
        font.wrap_into(text, wrap, usable_w, out);
        position_lines(out, self, line_metrics);
        TextOverflow {
            exceeds_width: out.iter().any(|line| line.width > usable_w),
            exceeds_clip: lines_escape_clip(out, self.clip, line_metrics.height),
        }
    }
}

fn position_lines(lines: &mut [TextLine], options: TextPlacement, metrics: TextLineMetrics) {
    let rect = options.bounds;
    let font_box_height = metrics.height;
    let line_spacing = metrics.advance;
    let right = rect.right();
    let bottom = rect.bottom();
    let center_x = f64::from(rect.left()) + f64::from(rect.width) / 2.0;
    let center_y = f64::from(rect.top()) + f64::from(rect.height) / 2.0;
    let line_count = lines.len() as f64;
    for (i, line) in lines.iter_mut().enumerate() {
        let i_f = i as f64;
        let tw = line.width;
        line.center_x = match options.horizontal {
            TextAlign::End => f64::from(right) - options.horizontal_padding - tw / 2.0,
            TextAlign::Center => center_x,
            TextAlign::Start => f64::from(rect.left()) + options.horizontal_padding + tw / 2.0,
        };
        line.center_y = match options.vertical {
            TextVerticalAlign::Bottom => {
                f64::from(bottom) - font_box_height / 2.0 - options.vertical_inset
                    + (i_f - line_count + 1.0) * line_spacing
            }
            TextVerticalAlign::Center => center_y + (i_f + (1.0 - line_count) / 2.0) * line_spacing,
            TextVerticalAlign::Top => {
                f64::from(rect.top())
                    + font_box_height / 2.0
                    + options.vertical_inset
                    + i_f * line_spacing
            }
        };
    }
}

fn lines_escape_clip(lines: &[TextLine], rect: PixelRect, line_height: f64) -> bool {
    let half_line = line_height / 2.0;
    let left = f64::from(rect.left());
    let right = f64::from(rect.right());
    let top = f64::from(rect.top());
    let bottom = f64::from(rect.bottom());
    lines.iter().any(|line| {
        line.center_x - line.width / 2.0 < left
            || line.center_x + line.width / 2.0 > right
            || line.center_y - half_line < top
            || line.center_y + half_line > bottom
    })
}
