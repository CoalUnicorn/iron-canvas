//! Spreadsheet text policy. Generic layout stays in core.
use super::{CellView, ResolvedColors, WorksheetContext};
use iron_canvas_core::painter::TextMetrics;
use iron_canvas_core::painter::{TextAlign, TextBaseline};
use iron_canvas_core::scene::SceneBuilder;
use iron_canvas_core::{PixelRect, geometry::path::PointF, text_layout::*};
use ironcalc_base::types::{CellType, HorizontalAlignment as H, Style, VerticalAlignment as V};
use std::rc::Rc;

pub(super) struct CellTextPaint<'a> {
    pub(super) record: CellView<'a>,
    pub(super) bounds: PixelRect,
    pub(super) reserved_left: i32,
    pub(super) spill_clip: Option<PixelRect>,
    pub(super) has_link: bool,
    pub(super) cached: Option<&'a CachedTextLayout>,
}

/// Layout measured by the spill planner and reused by the text pass.
pub(super) struct CachedTextLayout {
    pub(super) layout: Layout,
    pub(super) lines: Vec<TextLine>,
}

/// Cap for the linear font search. A workbook with more distinct fonts stops
/// caching, so no cell scans a large list.
const MAX_CACHED_FONTS: usize = 64;

/// Builds one `font_css` string and line box per distinct cell font in a
/// preparation.
///
/// Block styles repeat a small set of fonts. A linear scan is cheaper than
/// hashing the family name for every painted cell.
#[derive(Default)]
pub(super) struct FontCssCache {
    fonts: Vec<CachedFont>,
}

struct CachedFont {
    size: i32,
    bold: bool,
    italic: bool,
    family: String,
    css: Rc<str>,
    metrics: TextLineMetrics,
}

impl FontCssCache {
    pub(super) fn intern(
        &mut self,
        style: &Style,
        measurements: &dyn TextMetrics,
    ) -> (Rc<str>, TextLineMetrics) {
        let font = &style.font;
        let family = font.name.trim();
        let family = if family.is_empty() { "Calibri" } else { family };
        if let Some(cached) = self.fonts.iter().find(|cached| {
            cached.size == font.sz
                && cached.bold == font.b
                && cached.italic == font.i
                && cached.family == family
        }) {
            return (Rc::clone(&cached.css), cached.metrics);
        }
        let css: Rc<str> = Rc::from(font_css(style));
        let metrics =
            TextLineMetrics::resolve(measurements, &css, f64::from(font.sz), LINE_HEIGHT_FACTOR);
        if self.fonts.len() < MAX_CACHED_FONTS {
            self.fonts.push(CachedFont {
                size: font.sz,
                bold: font.b,
                italic: font.i,
                family: family.to_owned(),
                css: Rc::clone(&css),
                metrics,
            });
        }
        (css, metrics)
    }

    /// Use identical placement for spill planning and scene emission.
    pub(super) fn layout(
        &mut self,
        measurements: &dyn TextMetrics,
        style: &Style,
        kind: Option<&CellType>,
        text: &str,
        rect: PixelRect,
        lines: &mut Vec<TextLine>,
    ) -> Layout {
        let alignment = style.alignment.as_ref();
        let horizontal = match alignment.map(|a| &a.horizontal) {
            Some(H::Right) => TextAlign::End,
            Some(H::Center | H::CenterContinuous) => TextAlign::Center,
            None | Some(H::General) => {
                if matches!(kind, None | Some(CellType::Number)) {
                    TextAlign::End
                } else {
                    TextAlign::Start
                }
            }
            Some(H::Left | H::Fill | H::Justify | H::Distributed) => TextAlign::Start,
        };
        let vertical = match alignment.map(|a| &a.vertical) {
            None | Some(V::Bottom) => TextVerticalAlign::Bottom,
            Some(V::Center) => TextVerticalAlign::Center,
            Some(V::Top | V::Justify | V::Distributed) => TextVerticalAlign::Top,
        };
        let font = &style.font;
        let size = f64::from(font.sz);
        let (css, metrics) = self.intern(style, measurements);
        let overflows = layout_text_into(
            measurements,
            metrics,
            &css,
            text,
            TextLayoutOptions {
                bounds: rect,
                clip: rect,
                font_size_px: size,
                horizontal,
                vertical,
                wrap: alignment.is_some_and(|a| a.wrap_text),
                horizontal_padding: CELL_PADDING,
                vertical_inset: TEXT_V_INSET_PX,
                line_height_factor: LINE_HEIGHT_FACTOR,
                approx_char_width: size,
            },
            lines,
        );
        Layout {
            css,
            horizontal,
            size,
            metrics,
            overflows,
        }
    }
}

impl CellTextPaint<'_> {
    /// Lower one cell's text into scene primitives.
    pub(super) fn compile(
        self,
        out: &mut SceneBuilder,
        context: WorksheetContext<'_, '_>,
        measurements: &dyn TextMetrics,
        lines: &mut Vec<TextLine>,
        fonts: &mut FontCssCache,
        colors: &mut ResolvedColors,
    ) {
        let CellTextPaint {
            record,
            bounds: rect,
            reserved_left,
            spill_clip,
            has_link,
            cached,
        } = self;
        let style = &record.extended.style;
        let kind = record.stored_kind;
        let text = record.display_text;
        let WorksheetContext {
            workbook, theme, ..
        } = context;
        // A narrow source can still paint into a resolved spill clip. Keep the
        // minimum width only when the text stays inside its source cell.
        if text.is_empty() || (rect.width < 10 && spill_clip.is_none()) || rect.height < 10 {
            return;
        }
        let reserved = reserved_left.clamp(0, rect.width);
        let rect = PixelRect {
            top_left: iron_canvas_core::Point {
                x: rect.left() + reserved,
                y: rect.top(),
            },
            width: rect.width - reserved,
            height: rect.height,
        };
        if f64::from(rect.width) <= 2.0 * CELL_PADDING && spill_clip.is_none() {
            return;
        }
        // The planner measured the full cell rectangle. A reserved indicator
        // narrows the layout, so it must lay out again.
        let cached = cached.filter(|_| reserved == 0);
        let measured;
        let (css, horizontal, size, metrics, overflows, lines) = match cached {
            Some(cached) => (
                cached.layout.css.as_ref(),
                cached.layout.horizontal,
                cached.layout.size,
                cached.layout.metrics,
                cached.layout.overflows,
                cached.lines.as_slice(),
            ),
            None => {
                measured = fonts.layout(measurements, style, kind, text, rect, lines);
                (
                    measured.css.as_ref(),
                    measured.horizontal,
                    measured.size,
                    measured.metrics,
                    measured.overflows,
                    lines.as_slice(),
                )
            }
        };
        let font = &style.font;
        let resolved = colors.resolve(workbook, &font.color);
        // IronCalc keeps the hyperlink theme slot private. It is OOXML slot 10.
        let link_color = has_link
            .then(|| colors.resolve(workbook, &ironcalc_base::types::Color::Theme(10, 0.0)));
        let color = if matches!(kind, Some(CellType::ErrorValue)) {
            theme.error_text_color.as_ref()
        } else if let Some(color) = link_color.as_deref().filter(|color| !color.is_empty()) {
            color
        } else if font.color.is_none() {
            theme.default_text_color.as_ref()
        } else {
            resolved.as_ref()
        };
        // Keep the source anchor. Only the resolved clip can extend into neighbors.
        out.push_clip(if overflows {
            spill_clip.unwrap_or(rect)
        } else {
            rect
        });
        for line in lines {
            let x = match horizontal {
                TextAlign::Start => f64::from(rect.left()) + CELL_PADDING,
                TextAlign::End => f64::from(rect.right()) - CELL_PADDING,
                TextAlign::Center => line.center_x,
            };
            out.fill_text(
                &line.text,
                PointF::new(x, line.center_y + metrics.baseline_offset),
                css,
                color,
                horizontal,
                metrics.baseline,
            );
            let x1 = line.center_x - line.width / 2.0;
            let x2 = line.center_x + line.width / 2.0;
            if font.u || has_link {
                // The measured font box does not share the old middle baseline.
                // Place the underline halfway into the descent. The metric
                // interface has no font-specific underline position.
                let underline_y = if metrics.baseline == TextBaseline::Alphabetic {
                    let descent = metrics.height / 2.0 - metrics.baseline_offset;
                    line.center_y + metrics.baseline_offset + (descent / 2.0).max(1.0)
                } else {
                    line.center_y + (size * 0.35).max(2.0)
                };
                out.stroke_text_hline(x1, x2, underline_y, color, 1.0);
            }
            if font.strike {
                out.stroke_text_hline(x1, x2, line.center_y, color, 1.0);
            }
        }
        out.pop_clip();
    }
}

pub(super) struct Layout {
    css: Rc<str>,
    horizontal: TextAlign,
    size: f64,
    metrics: TextLineMetrics,
    pub overflows: bool,
}

/// `ctx.font` string for a cell style, matching the text pass.
pub(crate) fn font_css(style: &Style) -> String {
    let font = &style.font;
    let size = f64::from(font.sz);
    let family = font.name.trim();
    let family = if family.is_empty() { "Calibri" } else { family };
    let family = family.replace(['"', '\\', '\n', '\r'], "");
    format!(
        "{}{}{size}px \"{family}\"",
        if font.b { "bold " } else { "" },
        if font.i { "italic " } else { "" }
    )
}
