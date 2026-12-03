//! Backend-independent text wrapping and placement for grid paint.
//!
//! The caller resolves spreadsheet-specific font and alignment rules before
//! building [`TextLayoutOptions`]. This module only consumes resolved paint
//! inputs and backend text metrics; it has no workbook or cell-style concepts.

use crate::geometry::pixel_rect::PixelRect;
use crate::painter::{TextAlign, TextBaseline, TextMetrics, approx_text_width};
mod placement;
mod wrap;

pub use placement::{TextOverflow, TextPlacement};
pub use wrap::{layout_text_lines_into, text_paragraphs};

/// Single-line spacing relative to the font's em size.
pub const LINE_HEIGHT_FACTOR: f64 = 1.2;

/// Horizontal inset applied at each edge of the available text rectangle.
pub const CELL_PADDING: f64 = 4.0;

/// Vertical inset between the available rectangle edge and a top/bottom line.
pub const TEXT_V_INSET_PX: f64 = 4.0;

/// Shared line box for placement, baseline selection, and auto-fit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextLineMetrics {
    pub height: f64,
    pub advance: f64,
    pub baseline: TextBaseline,
    pub baseline_offset: f64,
}

impl TextLineMetrics {
    pub fn resolve(metrics: &dyn TextMetrics, font: &str, size: f64, factor: f64) -> Self {
        if let Some(font) = metrics.font_metrics(font).filter(|font| font.is_valid()) {
            let height = font.ascent + font.descent;
            Self {
                height,
                advance: height + font.line_gap,
                baseline: TextBaseline::Alphabetic,
                baseline_offset: (font.ascent - font.descent) / 2.0,
            }
        } else {
            Self {
                height: size,
                advance: size * factor,
                baseline: TextBaseline::Middle,
                baseline_offset: 0.0,
            }
        }
    }

    /// Include the font box once and the baseline spacing between lines.
    pub fn block_height(self, lines: usize, inset: f64) -> f64 {
        if lines == 0 {
            0.0
        } else {
            self.height + (lines - 1) as f64 * self.advance + 2.0 * inset
        }
    }
}

/// Resolved vertical direction for generic text placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextVerticalAlign {
    Top,
    Center,
    Bottom,
}

/// A measured and positioned line, ready for a drawing backend.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    pub text: String,
    pub center_x: f64,
    pub center_y: f64,
    pub width: f64,
}

/// A borrowed font and its measurement backend.
#[derive(Clone, Copy)]
pub struct TextFont<'a> {
    metrics: &'a dyn TextMetrics,
    css: &'a str,
    size_px: f64,
}

impl<'a> TextFont<'a> {
    /// Use `size_px` when the backend cannot measure the selected font.
    pub fn new(metrics: &'a dyn TextMetrics, css: &'a str, size_px: f64) -> Self {
        Self {
            metrics,
            css,
            size_px,
        }
    }

    /// Resolve the line box for this font.
    pub fn line_metrics(self, line_height_factor: f64) -> TextLineMetrics {
        TextLineMetrics::resolve(self.metrics, self.css, self.size_px, line_height_factor)
    }

    /// Wrap text into reusable line storage.
    pub fn wrap_into(self, text: &str, wrap: bool, width: f64, out: &mut Vec<TextLine>) {
        wrap::wrap_into(self, text, wrap, width, out);
    }

    fn measure(self, text: &str) -> f64 {
        let width = self.metrics.measure_text_width(text, self.css);
        if width.is_finite() && width >= 0.0 {
            width
        } else {
            approx_text_width(self.size_px, text)
        }
    }
}

/// Resolved inputs for wrapping, positioning, and overflow detection.
///
/// `bounds` controls wrapping and alignment. `clip` may be a smaller visible
/// fragment (for example when a spanning cell is partly outside the viewport).
/// The font, alignments, and rectangles are all supplied by the caller so the
/// helper does not decide workbook policy.
#[derive(Debug, Clone, Copy)]
pub struct TextLayoutOptions {
    pub bounds: PixelRect,
    pub clip: PixelRect,
    pub font_size_px: f64,
    pub horizontal: TextAlign,
    pub vertical: TextVerticalAlign,
    pub wrap: bool,
    pub horizontal_padding: f64,
    pub vertical_inset: f64,
    pub line_height_factor: f64,
    /// Advance per character when the metrics backend reports an invalid width, in
    /// logical pixels: the font size [`approx_text_width`] takes.
    pub approx_char_width: f64,
}

impl TextLayoutOptions {
    /// Resolve the line box for `font_css` once.
    ///
    /// Reuse the result for [`layout_text_into`] and for a later
    /// [`TextLineMetrics::block_height`] call. Do not resolve it again.
    pub fn line_metrics(&self, metrics: &dyn TextMetrics, font_css: &str) -> TextLineMetrics {
        TextFont::new(metrics, font_css, self.font_size_px).line_metrics(self.line_height_factor)
    }
}

/// Lay out text into reusable storage and report whether clipping is required.
///
/// Newline-separated paragraphs are always retained. When wrapping is enabled,
/// Unicode break positions take priority. Long tokens break between grapheme
/// clusters. Spaces remain in the output. Protected punctuation and nonbreaking
/// glue can form a group wider than the available width.
/// The return value tells if a positioned line extends beyond the clip.
///
/// Resolve `line_metrics` with [`TextLayoutOptions::line_metrics`] before this
/// call. The caller can reuse the same value for height calculations.
///
/// Existing line strings in `out` reuse their storage on later calls.
pub fn layout_text_into(
    metrics: &dyn TextMetrics,
    line_metrics: TextLineMetrics,
    font_css: &str,
    text: &str,
    options: TextLayoutOptions,
    out: &mut Vec<TextLine>,
) -> bool {
    TextPlacement {
        bounds: options.bounds,
        clip: options.clip,
        horizontal: options.horizontal,
        vertical: options.vertical,
        horizontal_padding: options.horizontal_padding,
        vertical_inset: options.vertical_inset,
    }
    .layout_with_overflow(
        TextFont::new(metrics, font_css, options.approx_char_width),
        line_metrics,
        text,
        options.wrap,
        out,
    )
    .exceeds_clip
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_segmentation::UnicodeSegmentation;

    struct FixedMetrics;

    impl TextMetrics for FixedMetrics {
        fn measure_text_width(&self, text: &str, _font_css: &str) -> f64 {
            text.chars().count() as f64 * 10.0
        }
    }

    fn options(vertical: TextVerticalAlign) -> TextLayoutOptions {
        TextLayoutOptions {
            bounds: PixelRect {
                top_left: crate::geometry::prim::Point { x: 0, y: 0 },
                width: 60,
                height: 60,
            },
            clip: PixelRect {
                top_left: crate::geometry::prim::Point { x: 0, y: 0 },
                width: 60,
                height: 60,
            },
            font_size_px: 12.0,
            horizontal: TextAlign::Start,
            vertical,
            wrap: true,
            horizontal_padding: CELL_PADDING,
            vertical_inset: TEXT_V_INSET_PX,
            line_height_factor: LINE_HEIGHT_FACTOR,
            approx_char_width: 12.0,
        }
    }

    fn run_layout(
        metrics: &dyn TextMetrics,
        font_css: &str,
        text: &str,
        options: TextLayoutOptions,
        lines: &mut Vec<TextLine>,
    ) -> bool {
        let line_metrics = options.line_metrics(metrics, font_css);
        layout_text_into(metrics, line_metrics, font_css, text, options, lines)
    }

    #[test]
    fn wraps_words_and_preserves_explicit_newlines() {
        let mut lines = Vec::new();
        let clipped = run_layout(
            &FixedMetrics,
            "12px sans-serif",
            "one two\nthree",
            options(TextVerticalAlign::Top),
            &mut lines,
        );

        assert_eq!(
            lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            ["one ", "two", "three"]
        );
        assert!(!clipped);
    }

    #[test]
    fn wrapping_preserves_leading_repeated_and_trailing_whitespace() {
        let mut lines = Vec::new();
        layout_text_lines_into(
            &FixedMetrics,
            "12px sans-serif",
            "  a  b  ",
            true,
            52.0,
            12.0,
            &mut lines,
        );

        assert_eq!(
            lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            ["  a  ", "b  "]
        );
    }

    #[test]
    fn wrapping_keeps_nonbreaking_spaces_within_words() {
        let mut lines = Vec::new();
        layout_text_lines_into(
            &FixedMetrics,
            "12px sans-serif",
            "a\u{00a0}b",
            true,
            20.0,
            12.0,
            &mut lines,
        );

        assert_eq!(lines[0].text, "a\u{00a0}b");
    }

    #[test]
    fn wraps_a_long_word_between_graphemes() {
        let mut lines = Vec::new();
        let clipped = run_layout(
            &FixedMetrics,
            "12px sans-serif",
            "unbroken",
            options(TextVerticalAlign::Top),
            &mut lines,
        );

        assert!(!clipped);
        assert_eq!(lines[0].text, "unbro");
        assert_eq!(lines[1].text, "ken");
    }

    fn wrapped(metrics: &dyn TextMetrics, text: &str, width: f64) -> Vec<TextLine> {
        let mut lines = Vec::new();
        layout_text_lines_into(metrics, "12px test", text, true, width, 10.0, &mut lines);
        lines
    }

    #[test]
    fn hard_separators_keep_empty_paragraphs_and_crlf_is_one_break() {
        assert_eq!(
            text_paragraphs("\r\na\r\nb\rc\u{85}d\u{2028}e\u{2029}\n").collect::<Vec<_>>(),
            ["", "a", "b", "c", "d", "e", "", ""]
        );
    }

    #[test]
    fn complete_run_measurements_control_breaks_and_stored_widths() {
        struct Shaped;
        impl TextMetrics for Shaped {
            fn measure_text_width(&self, text: &str, _: &str) -> f64 {
                // The full run is narrower than its independently shaped words.
                if text == "AV fi " {
                    35.0
                } else {
                    text.len() as f64 * 10.0
                }
            }
        }
        let lines = wrapped(&Shaped, "AV fi zzzzz", 40.0);
        assert_eq!(lines[0].text, "AV fi ");
        assert_eq!(lines[0].width, 35.0);
        for line in lines {
            assert_eq!(
                line.width,
                Shaped.measure_text_width(&line.text, "12px test")
            );
        }
    }

    #[test]
    fn long_urls_hyphens_and_cjk_use_safe_breaks() {
        for (text, width, expected) in [
            ("abcd-efgh", 50.0, vec!["abcd-", "efgh"]),
            ("漢字、漢字。", 20.0, vec!["漢", "字、", "漢", "字。"]),
            ("（漢字）", 20.0, vec!["（漢", "字）"]),
        ] {
            let lines = wrapped(&FixedMetrics, text, width);
            assert_eq!(
                lines
                    .iter()
                    .map(|line| line.text.as_str())
                    .collect::<Vec<_>>(),
                expected
            );
        }
        let url = "https://example.com/verylongpath?query=abcdef";
        let lines = wrapped(&FixedMetrics, url, 80.0);
        assert!(lines.len() > 1);
        assert_eq!(
            lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<String>(),
            url
        );
        assert!(lines.iter().all(|line| line.width <= 80.0));
    }

    #[test]
    fn emergency_breaks_preserve_combining_marks_emoji_and_joiners() {
        struct GraphemeMetrics;
        impl TextMetrics for GraphemeMetrics {
            fn measure_text_width(&self, text: &str, _: &str) -> f64 {
                text.graphemes(true).count() as f64 * 10.0
            }
        }
        for text in ["a\u{301}b\u{301}", "👩‍💻👨‍👩‍👧‍👦", "🇬🇧🇫🇷", "👍🏽👍🏻", "क्षक्ष"]
        {
            let lines = wrapped(&GraphemeMetrics, text, 10.0);
            assert_eq!(
                lines
                    .iter()
                    .map(|line| line.text.as_str())
                    .collect::<Vec<_>>(),
                text.graphemes(true).collect::<Vec<_>>()
            );
        }
        for text in [
            "a\u{a0}b",
            "a\u{2007}b",
            "a\u{202f}b",
            "a\u{2060}b",
            "（字）",
        ] {
            let lines = wrapped(&FixedMetrics, text, 1.0);
            assert_eq!(lines.len(), 1, "{text}");
            assert_eq!(lines[0].text, text);
            assert!(lines[0].width > 1.0);
        }
    }

    #[test]
    fn zero_width_is_valid_but_invalid_widths_use_the_estimate() {
        struct Width(f64);
        impl TextMetrics for Width {
            fn measure_text_width(&self, _: &str, _: &str) -> f64 {
                self.0
            }
        }
        assert_eq!(wrapped(&Width(0.0), "\u{200b}", 10.0)[0].width, 0.0);
        for width in [-1.0, f64::NAN, f64::INFINITY] {
            let lines = wrapped(&Width(width), "ab", 10.0);
            assert_eq!(lines.len(), 2);
            assert!(lines.iter().all(|line| line.width == 10.0));
        }
    }

    #[test]
    fn font_extents_control_alignment_baselines_and_fitted_height() {
        use crate::painter::FontMetrics;
        struct Vertical(Option<FontMetrics>);
        impl TextMetrics for Vertical {
            fn measure_text_width(&self, _: &str, _: &str) -> f64 {
                10.0
            }
            fn font_metrics(&self, _: &str) -> Option<FontMetrics> {
                self.0
            }
        }
        let metrics = Vertical(Some(FontMetrics {
            ascent: 13.0,
            descent: 5.0,
            line_gap: 3.0,
        }));
        let line = TextLineMetrics::resolve(&metrics, "12px test", 12.0, 1.2);
        assert_eq!(line.block_height(2, 4.0), 47.0);
        assert_eq!(line.baseline_offset, 4.0);
        assert_eq!(line.baseline, TextBaseline::Alphabetic);
        for (align, first) in [
            (TextVerticalAlign::Top, 13.0),
            (TextVerticalAlign::Center, 19.5),
            (TextVerticalAlign::Bottom, 26.0),
        ] {
            let mut lines = Vec::new();
            assert!(!run_layout(
                &metrics,
                "12px test",
                "a\nb",
                options(align),
                &mut lines,
            ));
            assert_eq!(lines[0].center_y, first);
            assert_eq!(lines[1].center_y, first + 21.0);
        }
        for invalid in [
            None,
            Some(FontMetrics {
                ascent: f64::NAN,
                descent: 5.0,
                line_gap: 0.0,
            }),
            Some(FontMetrics {
                ascent: 13.0,
                descent: -1.0,
                line_gap: 0.0,
            }),
        ] {
            let fallback = TextLineMetrics::resolve(&Vertical(invalid), "12px test", 12.0, 1.2);
            assert_eq!(fallback.baseline, TextBaseline::Middle);
            assert_eq!(fallback.height, 12.0);
            assert_eq!(fallback.advance, 12.0 * 1.2);
        }
    }

    #[test]
    fn changed_font_measurements_update_lines_and_positions() {
        use crate::painter::FontMetrics;
        use std::cell::Cell;

        struct ChangingMetrics {
            width: Cell<f64>,
            ascent: Cell<f64>,
        }
        impl TextMetrics for ChangingMetrics {
            fn measure_text_width(&self, text: &str, _: &str) -> f64 {
                text.chars().count() as f64 * self.width.get()
            }

            fn font_metrics(&self, _: &str) -> Option<FontMetrics> {
                Some(FontMetrics {
                    ascent: self.ascent.get(),
                    descent: 4.0,
                    line_gap: 2.0,
                })
            }
        }

        let metrics = ChangingMetrics {
            width: Cell::new(4.0),
            ascent: Cell::new(12.0),
        };
        let mut lines = Vec::new();
        let options = options(TextVerticalAlign::Top);
        run_layout(&metrics, "font", "one two", options, &mut lines);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].width, 28.0);
        assert_eq!(lines[0].center_y, 12.0);

        // The font name stays the same after the host supplies new measurements.
        metrics.width.set(10.0);
        metrics.ascent.set(20.0);
        run_layout(&metrics, "font", "one two", options, &mut lines);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "one ");
        assert_eq!(lines[0].width, 40.0);
        assert_eq!(lines[1].text, "two");
        assert_eq!(lines[1].width, 30.0);
        assert_eq!(lines[0].center_y, 16.0);
        assert_eq!(lines[1].center_y, 42.0);
    }

    #[test]
    fn positions_centered_text_from_resolved_alignment() {
        let mut layout = options(TextVerticalAlign::Center);
        layout.bounds.width = 101;
        layout.bounds.height = 61;
        layout.clip = layout.bounds;
        layout.horizontal = TextAlign::Center;
        let mut lines = Vec::new();
        run_layout(&FixedMetrics, "12px sans-serif", "one", layout, &mut lines);

        assert_eq!(lines[0].center_x, 50.5);
        assert_eq!(lines[0].center_y, 30.5);
    }

    #[test]
    fn clips_text_that_fits_bounds_but_escapes_a_visible_fragment() {
        let mut layout = options(TextVerticalAlign::Top);
        layout.bounds.width = 100;
        layout.clip.top_left.x = 30;
        layout.clip.width = 20;
        let clipped = run_layout(
            &FixedMetrics,
            "12px sans-serif",
            "one",
            layout,
            &mut Vec::new(),
        );

        assert!(clipped);
    }

    #[test]
    fn reuses_line_string_allocations_when_line_count_shrinks() {
        let mut lines = Vec::new();
        let options = options(TextVerticalAlign::Top);
        run_layout(
            &FixedMetrics,
            "12px sans-serif",
            "one two three",
            options,
            &mut lines,
        );
        let capacity = lines[0].text.capacity();
        run_layout(&FixedMetrics, "12px sans-serif", "x", options, &mut lines);

        assert_eq!(lines.len(), 1);
        assert!(lines[0].text.capacity() >= capacity);
    }

    #[test]
    fn bottom_aligned_block_that_crosses_clip_boundary_requires_clipping() {
        let mut layout = options(TextVerticalAlign::Bottom);
        layout.bounds.height = 20;
        layout.clip.height = 10;
        let clipped = run_layout(
            &FixedMetrics,
            "12px sans-serif",
            "one\ntwo",
            layout,
            &mut Vec::new(),
        );

        assert!(clipped);
    }
}
