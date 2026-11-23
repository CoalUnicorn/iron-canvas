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

/// Default size when a CSS `font` shorthand carries no `<n>px` token.
pub const DEFAULT_FONT_SIZE_PX: f64 = 12.0;

/// Extract the first `<n>px` token from a CSS `font` shorthand, falling back to
/// [`DEFAULT_FONT_SIZE_PX`] when none is present. The single size parser every
/// measureless backend (SVG, PDF) shares so they agree on wrap math.
pub fn parse_font_size_px(font_css: &str) -> f64 {
    font_css
        .split_whitespace()
        .find_map(|tok| tok.strip_suffix("px").and_then(|n| n.parse::<f64>().ok()))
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
