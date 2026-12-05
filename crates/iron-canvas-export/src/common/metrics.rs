//! Real font metrics for the SVG/PDF export backends.
//!
//! The core crate's `approx_text_width` (flat `CHAR_WIDTH_FACTOR = 1.0` per
//! char) is ~2x wider than any real proportional font, so wrap math built on
//! it disagrees badly with what's actually painted — that mismatch is what
//! clips exported text (see `docs/reviews/2026-07-01-export-font-metrics-plan.md`).
//!
//! SVG measures the bundled Inter Regular face. PDF uses the selected
//! Helvetica face and the WinAnsi bytes written to the content stream.
//! Unmapped SVG glyphs use the shared width estimate. Unsupported PDF
//! characters use the advance of the emitted `?` replacement.

use std::sync::LazyLock;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use iron_canvas_core::painter::{FontMetrics, approx_text_width};
use ttf_parser::{
    Face, GlyphId, Tag,
    gdef::GlyphClass,
    gpos::{PairAdjustment, PositioningSubtable},
};

//  Inter (SVG)

/// Inter Regular (v13, Latin subset) — see `assets/FONT-NOTICE.txt` for
/// source, submodule commit, and license (`assets/OFL.txt`).
const INTER_TTF: &[u8] = include_bytes!("../../assets/inter-regular.ttf");

fn inter_face() -> &'static Face<'static> {
    static FACE: LazyLock<Face<'static>> =
        LazyLock::new(|| Face::parse(INTER_TTF, 0).expect("bundled Inter TTF must parse"));
    &FACE
}

/// Vertical extents from the same bundled face used by SVG paint.
pub fn inter_font_metrics(size_px: f64) -> FontMetrics {
    let face = inter_face();
    let scale = size_px / f64::from(face.units_per_em());
    FontMetrics {
        ascent: f64::from(face.ascender()) * scale,
        descent: -f64::from(face.descender()) * scale,
        line_gap: (f64::from(face.line_gap()) * scale).max(0.0),
    }
}

/// Inter has one kerning lookup. Its subtables contain individual pairs and
/// classes of pairs. For each pair, the first matching subtable sets the advance.
fn inter_pair_adjustment(left: GlyphId, right: GlyphId) -> i16 {
    static PAIRS: LazyLock<Vec<PairAdjustment<'static>>> = LazyLock::new(|| {
        let layout = inter_face()
            .tables()
            .gpos
            .expect("Inter has positioning data");
        let feature = layout
            .features
            .find(Tag::from_bytes(b"kern"))
            .expect("Inter has kerning data");
        let lookup = feature
            .lookup_indices
            .get(0)
            .and_then(|index| layout.lookups.get(index))
            .expect("Inter has a kerning lookup");
        lookup
            .subtables
            .into_iter::<PositioningSubtable>()
            .filter_map(|table| match table {
                PositioningSubtable::Pair(pairs) => Some(pairs),
                _ => None,
            })
            .collect()
    });
    PAIRS
        .iter()
        .find_map(|table| {
            let index = table.coverage().get(left)?;
            let (first, _) = match table {
                PairAdjustment::Format1 { sets, .. } => sets.get(index)?.get(right)?,
                PairAdjustment::Format2 {
                    classes, matrix, ..
                } => matrix.get((classes.0.get(left), classes.1.get(right)))?,
            };
            Some(first.x_advance)
        })
        .unwrap_or(0)
}

/// Measure the glyph advances and kerning of the Inter font embedded in the SVG.
pub fn inter_advance_width(text: &str, size_px: f64) -> f64 {
    let face = inter_face();
    let scale = size_px / f64::from(face.units_per_em());
    let mut width = 0.0;
    let mut previous = None;
    for ch in text.chars() {
        let Some((glyph, advance)) = face
            .glyph_index(ch)
            .and_then(|glyph| Some((glyph, face.glyph_hor_advance(glyph)?)))
        else {
            width += approx_text_width(size_px, ch.encode_utf8(&mut [0; 4]));
            // A fallback font ends the Inter run. Its neighbors cannot form a pair.
            previous = None;
            continue;
        };

        width += f64::from(advance) * scale;
        // Inter's kerning lookup skips combining marks when it selects a pair.
        if face
            .tables()
            .gdef
            .and_then(|table| table.glyph_class(glyph))
            != Some(GlyphClass::Mark)
        {
            if let Some(left) = previous {
                width += f64::from(inter_pair_adjustment(left, glyph)) * scale;
            }
            previous = Some(glyph);
        }
    }
    width
}

/// Base64 (standard alphabet, padded) of the embedded Inter TTF, for the SVG
/// `@font-face` data URI. Encoded once per process — the TTF is a build-time
/// constant, and every document that drew text carries the same data URI.
pub fn inter_base64() -> &'static str {
    static ENCODED: LazyLock<String> = LazyLock::new(|| STANDARD.encode(INTER_TTF));
    &ENCODED
}

//  Helvetica (PDF)

/// Sum of regular Helvetica advances for the emitted WinAnsi text.
/// Unsupported characters use the width of `?`, matching PDF output.
/// The PDF painter selects style-specific advances through `HelveticaFace`.
pub fn helvetica_advance_width(text: &str, size_px: f64) -> f64 {
    super::helvetica::regular_advance_width(text, size_px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inter_word_measures_below_flat_estimate() {
        let flat = approx_text_width(13.0, "mortgage");
        let real = inter_advance_width("mortgage", 13.0);
        assert!(
            real < flat * 0.8,
            "real Inter advance ({real}) should be well below the flat 1.0-factor estimate ({flat})"
        );
        assert!(real > 0.0);
    }

    #[test]
    fn inter_unmapped_glyph_falls_back_instead_of_zero() {
        // Not in the Latin subset — must not silently measure 0.
        let w = inter_advance_width("📋", 13.0);
        assert_eq!(w, approx_text_width(13.0, "📋"));
        let pair = inter_advance_width("AV", 13.0);
        assert!((inter_advance_width("AV📋AV", 13.0) - (pair + w + pair)).abs() < 1e-9);
    }

    #[test]
    fn inter_euro_sign_is_covered_by_the_embedded_subset() {
        // The Google Fonts "latin" subset explicitly includes U+20AC.
        let flat = approx_text_width(13.0, "€");
        let real = inter_advance_width("€", 13.0);
        assert!(real > 0.0);
        assert_ne!(
            real, flat,
            "€ should resolve to a real glyph advance, not the flat fallback"
        );
    }

    #[test]
    fn helvetica_ascii_word_measures_below_flat_estimate() {
        let flat = approx_text_width(13.0, "mortgage");
        let real = helvetica_advance_width("mortgage", 13.0);
        assert!(real < flat * 0.8);
        assert!(real > 0.0);
    }

    #[test]
    fn helvetica_measures_the_encoded_euro_glyph() {
        let w = helvetica_advance_width("€", 13.0);
        assert!((w - 0.556 * 13.0).abs() < 1e-9);
    }

    #[test]
    fn inter_base64_decodes_to_the_embedded_ttf() {
        use base64::Engine as _;

        let decoded = STANDARD
            .decode(inter_base64())
            .expect("inter_base64 must be standard-alphabet base64");
        assert_eq!(decoded, INTER_TTF);
    }
}
