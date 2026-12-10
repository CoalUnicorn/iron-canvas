use iron_canvas_core::painter::{TextAlign, TextMetrics, approx_text_width};
use iron_canvas_core::text_layout::{TextFont, TextOverflow, TextPlacement};
use iron_canvas_core::{
    PixelRect, Point, TextLayoutOptions, TextVerticalAlign, layout_text_into,
    layout_text_lines_into,
};

struct FixedMetrics;

impl TextMetrics for FixedMetrics {
    fn measure_text_width(&self, text: &str, _font_css: &str) -> f64 {
        text.chars().count() as f64 * 8.0
    }
}

/// A backend with no host text metric at all, so every width falls back to the
/// estimate.
struct MeasurelessMetrics;

impl TextMetrics for MeasurelessMetrics {
    fn measure_text_width(&self, _text: &str, _font_css: &str) -> f64 {
        f64::NAN
    }
}

/// A backend with no width must fall back to the estimate `approx_text_width`
/// gives. `"aa éé"` is 5 characters and 7 bytes: the estimate is 60px and fits
/// the 70px available, a byte count gives 84px and wraps.
#[test]
fn measureless_fallback_uses_the_shared_character_estimate() {
    let mut lines = Vec::new();
    layout_text_lines_into(
        &MeasurelessMetrics,
        "12px sans-serif",
        "aa éé",
        true,
        70.0,
        12.0,
        &mut lines,
    );

    assert_eq!(
        lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        ["aa éé"],
        "a byte-based fallback would wrap this line"
    );
    assert_eq!(lines[0].width, approx_text_width(12.0, "aa éé"));
}

#[test]
fn public_layout_api_wraps_and_positions_resolved_text() {
    let bounds = PixelRect {
        top_left: Point { x: 10, y: 20 },
        width: 50,
        height: 50,
    };
    let mut lines = Vec::new();
    let options = TextLayoutOptions {
        bounds,
        clip: bounds,
        font_size_px: 12.0,
        horizontal: TextAlign::Start,
        vertical: TextVerticalAlign::Top,
        wrap: true,
        horizontal_padding: 4.0,
        vertical_inset: 4.0,
        line_height_factor: 1.2,
        approx_char_width: 12.0,
    };
    let line_metrics = options.line_metrics(&FixedMetrics, "12px sans-serif");
    let needs_clip = layout_text_into(
        &FixedMetrics,
        line_metrics,
        "12px sans-serif",
        "one two",
        options,
        &mut lines,
    );

    assert_eq!(
        lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        ["one ", "two"]
    );
    assert_eq!(lines[0].center_x, 30.0);
    assert!(!needs_clip);
}

#[test]
fn layout_reports_width_and_clip_overflow_separately() {
    let bounds = PixelRect {
        top_left: Point::default(),
        width: 20,
        height: 20,
    };
    let font_css = "12px sans-serif";
    let font = TextFont::new(&FixedMetrics, font_css, 12.0);
    let metrics = font.line_metrics(1.2);
    let mut lines = Vec::new();
    let placement = TextPlacement {
        bounds,
        clip: bounds,
        horizontal: TextAlign::Center,
        vertical: TextVerticalAlign::Center,
        horizontal_padding: 4.0,
        vertical_inset: 0.0,
    };
    assert_eq!(
        placement.layout_with_overflow(font, metrics, "ab", false, &mut lines),
        TextOverflow {
            exceeds_width: true,
            exceeds_clip: false
        }
    );
    let narrow_clip = PixelRect {
        width: 10,
        ..bounds
    };
    assert_eq!(
        TextPlacement {
            clip: narrow_clip,
            horizontal_padding: 0.0,
            ..placement
        }
        .layout_with_overflow(font, metrics, "ab", false, &mut lines),
        TextOverflow {
            exceeds_width: false,
            exceeds_clip: true
        }
    );

    let options = TextLayoutOptions {
        bounds,
        clip: bounds,
        font_size_px: 12.0,
        horizontal: placement.horizontal,
        vertical: placement.vertical,
        wrap: false,
        horizontal_padding: placement.horizontal_padding,
        vertical_inset: placement.vertical_inset,
        line_height_factor: 1.2,
        approx_char_width: 12.0,
    };
    assert!(!layout_text_into(
        &FixedMetrics,
        metrics,
        font_css,
        "ab",
        options,
        &mut lines
    ));
}
