//! Regression for the SVG/PDF export text-clipping bug (2026-07-01):
//! `CHAR_WIDTH_FACTOR = 1.0` was ~2x wider than any real font, so a
//! wrapped cell that fits ~3 lines in the live canvas wrapped to 7 lines
//! in SVG/PDF export and overflowed its fixed row height, getting clipped.
//!
//! Reproduces the exact numbers from the reported bug's exported SVG: a
//! 253px-wide column (245px usable after `CELL_PADDING`), a 13px font, a
//! 55px-tall row, and the actual wrapped paragraph. Asserts not just that
//! the line count fell (a real fix could still overflow a *shorter* row),
//! but that the wrapped block's total height now fits inside the row —
//! the thing that was actually reported broken.

#![cfg(any(feature = "svg", feature = "pdf"))]

use iron_canvas_core::painter::CHAR_WIDTH_FACTOR;
use iron_canvas_core::text_layout::{LINE_HEIGHT_FACTOR, TextLine, layout_text_lines_into};

const REAL_ROW_HEIGHT_PX: f64 = 55.0;
const REAL_USABLE_WIDTH_PX: f64 = 245.0;
const REAL_FONT_SIZE_PX: f64 = 13.0;
const PARAGRAPH: &str = "Estimate your monthly mortgage payments \
and explore how different loan conditions affect your repayment";

fn wrapped_lines(
    metrics: &dyn iron_canvas_core::painter::TextMetrics,
    font_css: &str,
) -> Vec<TextLine> {
    let mut lines = Vec::new();
    layout_text_lines_into(
        metrics,
        font_css,
        PARAGRAPH,
        true, // wrap_text: true, same as the failing cell's style
        REAL_USABLE_WIDTH_PX,
        REAL_FONT_SIZE_PX * CHAR_WIDTH_FACTOR,
        &mut lines,
    );
    lines
}

fn assert_block_fits_row(lines: &[TextLine], backend: &str) {
    assert!(
        lines.len() <= 4,
        "{backend}: expected far fewer than the old 7 wrapped lines, got {}",
        lines.len()
    );
    let block_height = lines.len() as f64 * (REAL_FONT_SIZE_PX * LINE_HEIGHT_FACTOR);
    assert!(
        block_height <= REAL_ROW_HEIGHT_PX,
        "{backend}: wrapped block ({block_height:.1}px) still overflows the real \
         {REAL_ROW_HEIGHT_PX}px row — this is the bug that was reported, not just a \
         reduced line count"
    );
}

#[cfg(feature = "svg")]
#[test]
fn svg_wrap_keeps_a_kerned_word_on_one_line() {
    let painter = iron_canvas_export::SvgPainter::new(165, 60);
    let mut lines = Vec::new();
    layout_text_lines_into(
        &painter,
        "32px Inter",
        "AVAVAVAV",
        true,
        165.0,
        32.0,
        &mut lines,
    );

    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].text, "AVAVAVAV");
    // Chromium measures 158.375 px after it loads the embedded font.
    assert!((lines[0].width - 158.375).abs() < 0.1);
}

#[cfg(feature = "svg")]
#[test]
fn svg_export_wraps_the_mortgage_paragraph_to_fit_its_row() {
    let painter = iron_canvas_export::SvgPainter::new(10, 10);
    let lines = wrapped_lines(&painter, "13px Inter");
    assert_block_fits_row(&lines, "svg");
}

#[cfg(feature = "pdf")]
#[test]
fn pdf_export_wraps_the_mortgage_paragraph_to_fit_its_row() {
    let painter = iron_canvas_export::PdfPainter::new(300, 300);
    let lines = wrapped_lines(&painter, "13px Aptos Narrow");
    assert_block_fits_row(&lines, "pdf");
}
