//! Measure text and read font metrics.

/// Per-char width as a fraction of font size — the deterministic glyph-width
/// estimate shared by every backend without a host text metric (SVG, PDF)
/// and by the text-layout measure fallback. One value keeps wrap
/// math identical across all non-browser surfaces (measured == painted).
pub const CHAR_WIDTH_FACTOR: f64 = 1.0;

/// Deterministic text-width estimate: `chars × font_size_px × CHAR_WIDTH_FACTOR`.
/// The single fallback every measureless `TextMetrics` backend serializes; each
/// backend parses `font_size_px` via [`parse_font_size_px`] before calling.
pub fn approx_text_width(font_size_px: f64, text: &str) -> f64 {
    text.chars().count() as f64 * font_size_px * CHAR_WIDTH_FACTOR
}

/// Default size when a CSS `font` shorthand has no supported size.
pub const DEFAULT_FONT_SIZE_PX: f64 = 12.0;

/// Read the first positive, finite pixel size in a CSS `font` shorthand.
/// Accept `14px` and `14px/1.4`. Use [`DEFAULT_FONT_SIZE_PX`] if no size matches.
pub fn parse_font_size_px(font_css: &str) -> f64 {
    font_css
        .split_whitespace()
        .find_map(|token| {
            let size = token.split_once('/').map_or(token, |(size, _)| size);
            let (number, unit) = size.split_at_checked(size.len().checked_sub(2)?)?;
            if !unit.eq_ignore_ascii_case("px") {
                return None;
            }
            number
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite() && *n > 0.0)
        })
        .unwrap_or(DEFAULT_FONT_SIZE_PX)
}

/// Vertical font extents in logical pixels, relative to the alphabetic baseline.
/// Ascent and descent are positive distances. The line gap is extra spacing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FontMetrics {
    pub ascent: f64,
    pub descent: f64,
    pub line_gap: f64,
}

impl FontMetrics {
    pub fn is_valid(self) -> bool {
        [self.ascent, self.descent, self.line_gap]
            .into_iter()
            .all(|value| value.is_finite() && value >= 0.0)
            && self.ascent + self.descent > 0.0
            && (self.ascent + self.descent + self.line_gap).is_finite()
    }
}

pub trait TextMetrics {
    /// Measure a complete run in logical pixels. Zero is a valid advance.
    /// A negative or non-finite value selects the shared layout estimate.
    fn measure_text_width(&self, text: &str, font_css: &str) -> f64;

    /// Return selected-font extents. `None` uses the shared size fallback.
    fn font_metrics(&self, _font_css: &str) -> Option<FontMetrics> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_FONT_SIZE_PX, parse_font_size_px};

    #[test]
    fn font_size_accepts_pixel_sizes_with_line_height() {
        assert_eq!(parse_font_size_px("italic 14px/1.4 Arial"), 14.0);
        assert_eq!(parse_font_size_px("14.5PX / 1.4 Arial"), 14.5);
    }

    #[test]
    fn font_size_rejects_nonpositive_and_non_finite_values() {
        for font in [
            "NaNpx Arial",
            "infpx Arial",
            "-4px Arial",
            "0px Arial",
            "1.4em Arial",
        ] {
            assert_eq!(parse_font_size_px(font), DEFAULT_FONT_SIZE_PX);
        }
    }
}
