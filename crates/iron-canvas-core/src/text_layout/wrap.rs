//! Measure and wrap text before placement.

use crate::painter::TextMetrics;
use unicode_linebreak::{BreakClass, break_property, linebreaks};
use unicode_segmentation::UnicodeSegmentation;

use super::{TextFont, TextLine};

/// Split mandatory separators, including CRLF as one separator. Keep empty lines.
pub fn text_paragraphs(text: &str) -> impl Iterator<Item = &str> {
    let mut remaining = Some(text);
    std::iter::from_fn(move || {
        let text = remaining.take()?;
        for (index, ch) in text.char_indices() {
            if matches!(
                break_property(ch as u32),
                BreakClass::Mandatory
                    | BreakClass::CarriageReturn
                    | BreakClass::LineFeed
                    | BreakClass::NextLine
            ) {
                let mut end = index + ch.len_utf8();
                if ch == '\r' && text[end..].starts_with('\n') {
                    end += 1;
                }
                remaining = Some(&text[end..]);
                return Some(&text[..index]);
            }
        }
        Some(text)
    })
}

// Emergency breaks relax word boundaries, but keep punctuation and glue intact.
// Inspect whole graphemes so a combining mark cannot hide the base character.
fn emergency_break(left: &str, right: &str) -> bool {
    use BreakClass::*;
    let glued = |ch: char| matches!(break_property(ch as u32), NonBreakingGlue | WordJoiner);
    !left.chars().chain(right.chars()).any(glued)
        && !left
            .chars()
            .any(|ch| matches!(break_property(ch as u32), OpenPunctuation | Quotation))
        && !right.chars().any(|ch| {
            matches!(
                break_property(ch as u32),
                ClosePunctuation
                    | CloseParenthesis
                    | Exclamation
                    | Inseparable
                    | NonStarter
                    | ConditionalJapaneseStarter
                    | InfixSeparator
                    | Symbol
                    | Hyphen
                    | After
                    | Quotation
            )
        })
}

/// Split and wrap text without placement. Keep line strings in the output
/// storage so callers can use it for the next cell.
pub fn layout_text_lines_into(
    metrics: &dyn TextMetrics,
    font_css: &str,
    text: &str,
    wrap: bool,
    usable_w: f64,
    approx_char_w: f64,
    out: &mut Vec<TextLine>,
) {
    TextFont::new(metrics, font_css, approx_char_w).wrap_into(text, wrap, usable_w, out);
}

pub(super) fn wrap_into(
    font: TextFont<'_>,
    text: &str,
    wrap: bool,
    usable_w: f64,
    out: &mut Vec<TextLine>,
) {
    let mut idx = 0usize;

    for paragraph in text_paragraphs(text) {
        let width = font.measure(paragraph);
        if !wrap || usable_w <= 0.0 || width <= usable_w || paragraph.is_empty() {
            write_line(out, &mut idx, paragraph, width);
            continue;
        }

        // Intersect Unicode breaks with grapheme boundaries. Keep emergency
        // boundaries too, so an overlong URL does not require a glyph split.
        let graphemes: Vec<_> = paragraph.grapheme_indices(true).collect();
        let mut normal = linebreaks(paragraph).peekable();
        let mut boundaries = Vec::new();
        for (i, &(start, grapheme)) in graphemes.iter().enumerate() {
            let end = start + grapheme.len();
            while normal.peek().is_some_and(|&(index, _)| index < end) {
                normal.next();
            }
            let allowed = normal.peek().is_some_and(|&(index, _)| index == end);
            let emergency = graphemes
                .get(i + 1)
                .is_none_or(|&(_, next)| emergency_break(grapheme, next));
            if allowed || emergency {
                boundaries.push((end, allowed));
            }
        }

        let mut start = 0;
        let mut first_boundary = 0;
        let mut fit: Option<(usize, f64)> = None;
        for normal_index in (0..boundaries.len()).filter(|&i| boundaries[i].1) {
            let end = boundaries[normal_index].0;
            let mut width = font.measure(&paragraph[start..end]);
            if width > usable_w
                && let Some((index, previous_width)) = fit.take()
            {
                let previous_end = boundaries[index].0;
                write_line(
                    out,
                    &mut idx,
                    &paragraph[start..previous_end],
                    previous_width,
                );
                start = previous_end;
                first_boundary = index + 1;
                width = font.measure(&paragraph[start..end]);
            }
            if width <= usable_w {
                fit = Some((normal_index, width));
                continue;
            }

            // The complete token does not fit. Only now inspect its emergency
            // breaks. Measuring a partial word first could miss a narrower
            // complete run after kerning or ligature shaping.
            let mut cursor = first_boundary;
            while cursor <= normal_index {
                let mut emergency_fit = None;
                let chosen = loop {
                    let end = boundaries[cursor].0;
                    let width = font.measure(&paragraph[start..end]);
                    if width > usable_w {
                        break emergency_fit.unwrap_or((cursor, width));
                    }
                    emergency_fit = Some((cursor, width));
                    if cursor == normal_index {
                        break (cursor, width);
                    }
                    cursor += 1;
                };
                if chosen.0 == normal_index {
                    fit = Some(chosen);
                    break;
                }
                let end = boundaries[chosen.0].0;
                write_line(out, &mut idx, &paragraph[start..end], chosen.1);
                start = end;
                first_boundary = chosen.0 + 1;
                cursor = first_boundary;
            }
        }
        if let Some((index, width)) = fit {
            write_line(out, &mut idx, &paragraph[start..boundaries[index].0], width);
        }
    }
    out.truncate(idx);
}

fn write_line(out: &mut Vec<TextLine>, idx: &mut usize, text: &str, width: f64) {
    if let Some(slot) = out.get_mut(*idx) {
        slot.text.clear();
        slot.text.push_str(text);
        slot.center_x = 0.0;
        slot.center_y = 0.0;
        slot.width = width;
    } else {
        out.push(TextLine {
            text: text.to_owned(),
            center_x: 0.0,
            center_y: 0.0,
            width,
        });
    }
    *idx += 1;
}
