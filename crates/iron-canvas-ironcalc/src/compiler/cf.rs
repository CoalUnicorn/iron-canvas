//! IronCalc CF placement policy, lowered to generic scene primitives.
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
use std::rc::Rc;

use iron_canvas_core::geometry::constants::DEFAULT_MITER_LIMIT;
use iron_canvas_core::geometry::path::{ArcSpec, Path, PathCmd, PointF};
use iron_canvas_core::geometry::pixel_rect::PixelRect;
use iron_canvas_core::geometry::prim::Point;
use iron_canvas_core::painter::{LineCap, LineJoin, StrokeStyle};
use iron_canvas_core::scene::SceneBuilder;
use ironcalc_base::{
    UserModel,
    cf_types::{ExtendedStyle, Icon},
};

use super::glyphs::{self as cf, GlyphDef, GlyphPart};
use iron_canvas_core::shape::place::{Placement, star_vertices};

/// Resolved icon decoration with the engine-selected glyph and an owned color.
#[derive(Debug, Clone, PartialEq)]
pub struct CfIconPaint {
    pub glyph: Icon,
    pub color: String,
    /// When false, the painted cell value is hidden (the model value, the
    /// formula bar, and editing are unaffected).
    pub show_value: bool,
}

/// Resolved data bar: owned positive/negative colors plus the shared lighter
/// shade each gradient runs from at the axis. `value` and `axis_position` are
/// normalized positions in `[0, 1]`; the bar spans them, so it is not
/// necessarily anchored at the cell's left edge.
#[derive(Debug, Clone, PartialEq)]
pub struct CfDataBarPaint {
    pub positive: String,
    pub positive_light: Rc<str>,
    pub negative: String,
    pub negative_light: Rc<str>,
    pub is_gradient: bool,
    pub value: f64,
    pub axis_position: f64,
    /// When false, the painted cell value is hidden.
    pub show_value: bool,
}

/// Resolved rating with its draw style, engine counts, and an owned color.
#[derive(Debug, Clone, PartialEq)]
pub struct CfRatingPaint {
    pub style: Icon,
    pub color: String,
    /// Rating points the engine selected (`0..=max`).
    pub count: u32,
    /// Rating scale maximum (3, 4, or 5 for the built-in sets).
    pub max: u32,
    /// When false, the painted cell value is hidden.
    pub show_value: bool,
}

/// Resolved CF decoration for one cell. The engine resolves each category
/// independently, so all three may be present; `paint` draws them in
/// data-bar -> icon -> rating order (background to foreground).
#[derive(Debug, Clone, PartialEq)]
pub struct CfDecorationPaint {
    pub icon: Option<CfIconPaint>,
    pub data_bar: Option<CfDataBarPaint>,
    pub rating: Option<CfRatingPaint>,
}

impl CfDecorationPaint {
    /// Resolve the engine's evaluated conditional formatting for one cell.
    ///
    /// Colors resolve through `workbook`, matching what the compiler paints.
    /// Every category is independent, so all three may be present; absent
    /// categories are `None`. The value-hiding flags and normalized bar
    /// positions are the engine's, so a host can read them without
    /// reimplementing the resolution.
    pub fn resolve(deco: &ExtendedStyle, workbook: &UserModel<'_>) -> Self {
        // Keep the engine's allocation. Only an empty result needs a fallback.
        let color = |c: &ironcalc_base::types::Color, fallback: &str| -> String {
            let value = workbook.resolve_color(c);
            if value.is_empty() {
                fallback.to_owned()
            } else {
                value
            }
        };
        Self {
            icon: deco.icon.as_ref().map(|icon| CfIconPaint {
                glyph: icon.icon.clone(),
                color: color(&icon.color, "#000000"),
                show_value: icon.show_value,
            }),
            data_bar: deco.data_bar.as_ref().map(|bar| {
                let positive = color(&bar.positive_color, "#638ec6");
                let negative = color(&bar.negative_color, "#ff0000");
                CfDataBarPaint {
                    positive_light: light_color(&positive),
                    negative_light: light_color(&negative),
                    positive,
                    negative,
                    is_gradient: bar.is_gradient,
                    value: bar.value.clamp(0.0, 1.0),
                    axis_position: bar.axis_position.clamp(0.0, 1.0),
                    show_value: bar.show_value,
                }
            }),
            rating: deco.rating.as_ref().map(|rating| CfRatingPaint {
                style: rating.icon.clone(),
                color: color(&rating.color, "#000000"),
                count: rating.count,
                max: rating.max,
                show_value: rating.show_value,
            }),
        }
    }

    /// Paint every present decoration over the already-filled cell `rect`,
    /// purely in `Painter` primitives. The renderer owns CF geometry so the
    /// backend stays primitive-only: data bars become a solid or gradient
    /// rect; icons and ratings become path and circle primitives.
    pub(crate) fn paint(&self, painter: &mut SceneBuilder, rect: PixelRect) {
        // Background to foreground: the bar must not cover the glyphs.
        if let Some(bar) = &self.data_bar {
            bar.paint(painter, rect);
        }
        let count = glyph_count(
            self.icon.is_some(),
            self.rating
                .as_ref()
                .map(|rating| (&rating.style, rating.count, rating.max)),
        );
        if count == 0 {
            return;
        }
        let Some(inner) = inner_rect(rect) else {
            return;
        };
        let slot = GlyphSlot::in_area(inner);
        let needs_clip = slot.nth(count).left > inner.right();
        if needs_clip {
            painter.push_clip(inner);
        }
        if let Some(icon) = &self.icon {
            icon.paint(painter, slot);
        }
        if let Some(rating) = &self.rating {
            let rating_slot = slot.nth(i32::from(self.icon.is_some()));
            rating.paint(painter, rating_slot, inner.right());
        }
        if needs_clip {
            painter.pop_clip();
        }
    }
}

/// Return the left text inset in pixels, or `None` when a decoration hides the value.
pub(crate) fn text_inset(style: &ExtendedStyle, rect: PixelRect) -> Option<i32> {
    if style.icon.as_ref().is_some_and(|icon| !icon.show_value)
        || style.data_bar.as_ref().is_some_and(|bar| !bar.show_value)
        || style
            .rating
            .as_ref()
            .is_some_and(|rating| !rating.show_value)
    {
        return None;
    }

    let count = glyph_count(
        style.icon.is_some(),
        style
            .rating
            .as_ref()
            .map(|rating| (&rating.icon, rating.count, rating.max)),
    );
    if count == 0 {
        return Some(0);
    }
    let Some(inner) = inner_rect(rect) else {
        return Some(0);
    };
    let slot = GlyphSlot::in_area(inner);
    let offset = slot.left - rect.left();
    Some(
        offset
            .saturating_add(count.saturating_mul(slot.size))
            .min(rect.width),
    )
}

fn glyph_count(has_icon: bool, rating: Option<(&Icon, u32, u32)>) -> i32 {
    let rating_slots = rating.map_or(0, |(icon, count, max)| match icon {
        Icon::Circle => i32::from(max > 0),
        _ => count_as_i32(count),
    });
    i32::from(has_icon).saturating_add(rating_slots)
}

/// Pixel inset applied to a cell rect before painting a CF decoration, so the
/// decoration never overlaps grid lines or explicit borders.
const CF_INSET: i32 = 2;

/// Width reserved on the left of a decorated cell for an icon-set glyph or a
/// rating. The text layout reserves the same width, so the value never
/// overlaps the indicator.
pub(crate) const CF_ICON_AREA_WIDTH: i32 = 20;

/// Gap between the cell's inner edge and the first icon.
const ICON_LEFT_MARGIN: i32 = 3;

/// How far the gradient's axis-side stop is lightened toward white. Excel's
/// gradient data bars run the same hue from the tip to the axis.
const GRADIENT_LIGHTEN: f64 = 0.6;

/// Vertical padding of a data bar inside its inner rect, as a fraction of the
/// inner height.
const BAR_VERTICAL_PAD_FACTOR: f64 = 0.15;

/// Minimum vertical padding of a data bar, in pixels.
const BAR_MIN_VERTICAL_PAD: i32 = 2;

/// Radius of a circle rating as a fraction of its slot size.
const CIRCLE_RADIUS_FACTOR: f64 = 0.42;

/// Stroke width of a circle rating outline as a fraction of its slot size.
const CIRCLE_STROKE_FACTOR: f64 = 0.06;

/// Pixel box for one conditional-formatting glyph.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GlyphSlot {
    left: i32,
    top: i32,
    size: i32,
}

impl GlyphSlot {
    /// Place the first glyph in the area left by the decoration inset.
    fn in_area(inner: PixelRect) -> Self {
        let size = CF_ICON_AREA_WIDTH.min(inner.height);
        Self {
            left: inner.left().saturating_add(ICON_LEFT_MARGIN),
            top: inner.top().saturating_add((inner.height - size) / 2),
            size,
        }
    }

    /// The same slot shifted right by `index` glyph widths.
    fn nth(self, index: i32) -> Self {
        Self {
            left: self.left.saturating_add(index.saturating_mul(self.size)),
            ..self
        }
    }
}

/// Inner area of a CF decoration rect, or `None` when the inset leaves no room.
fn inner_rect(rect: PixelRect) -> Option<PixelRect> {
    if rect.width <= 2 * CF_INSET || rect.height <= 2 * CF_INSET {
        return None;
    }
    let inner = rect.inset(CF_INSET, CF_INSET);
    (inner.width > 0 && inner.height > 0).then_some(inner)
}

fn light_color(color: &str) -> Rc<str> {
    let hex = color.trim_start_matches('#');
    let rgb = if hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        std::array::from_fn(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0))
    } else {
        [0, 0, 0]
    };
    let [r, g, b] = lighten(rgb, GRADIENT_LIGHTEN);
    Rc::from(format!("#{r:02x}{g:02x}{b:02x}"))
}

/// Lighten `rgb` toward white by `amount` (0.0 = unchanged, 1.0 = white).
fn lighten(rgb: [u8; 3], amount: f64) -> [u8; 3] {
    std::array::from_fn(|i| {
        let channel = f64::from(rgb[i]);
        (channel + (255.0 - channel) * amount)
            .round()
            .clamp(0.0, 255.0) as u8
    })
}

/// Engine count as `i32`, saturating on overflow.
fn count_as_i32(count: u32) -> i32 {
    i32::try_from(count).unwrap_or(i32::MAX)
}

impl CfDataBarPaint {
    /// Paint the bar: a solid or horizontal-gradient rect spanning the zero
    /// axis and the value endpoint, colored by the endpoint's side of the axis.
    fn paint(&self, painter: &mut SceneBuilder, rect: PixelRect) {
        let Some(inner) = inner_rect(rect) else {
            return;
        };
        let pad_y = ((f64::from(inner.height) * BAR_VERTICAL_PAD_FACTOR).round() as i32)
            .max(BAR_MIN_VERTICAL_PAD);
        let bar_height = inner.height - pad_y * 2;
        if bar_height <= 0 {
            return;
        }
        let width = f64::from(inner.width);
        let axis_x = inner.left() + (self.axis_position * width).round() as i32;
        let value_x = inner.left() + (self.value * width).round() as i32;
        let positive_side = self.value >= self.axis_position;
        let (left, right) = if positive_side {
            (axis_x, value_x)
        } else {
            (value_x, axis_x)
        };
        let bar_width = right - left;
        // Zero-length bar (including a zero value on a split axis): draw nothing.
        if bar_width <= 0 {
            return;
        }
        let bar_rect = PixelRect {
            top_left: Point {
                x: left,
                y: inner.top() + pad_y,
            },
            width: bar_width,
            height: bar_height,
        };
        if self.is_gradient && bar_width > 1 {
            // Axial side is lighter, the tip keeps the full color.
            let (from, to): (&str, &str) = if positive_side {
                (&self.positive_light, &self.positive)
            } else {
                (&self.negative, &self.negative_light)
            };
            painter.rect_fill_hgradient(bar_rect, from, to);
        } else {
            let solid = if positive_side {
                &self.positive
            } else {
                &self.negative
            };
            painter.rect_fill(bar_rect, solid);
        }
    }
}

impl GlyphDef {
    /// The shared unit-box definition for an icon glyph.
    ///
    /// Select an icon definition from [`super::glyphs`]. Each backend draws
    /// the same vector geometry.
    ///
    /// Crate-visible for the glyph capacity tests.
    pub(crate) fn for_icon(glyph: Icon) -> Self {
        match glyph {
            Icon::ArrowUp => GlyphDef::arrow(-FRAC_PI_2),
            Icon::ArrowRight => GlyphDef::arrow(0.0),
            Icon::ArrowDown => GlyphDef::arrow(FRAC_PI_2),
            Icon::ArrowAngleUp => GlyphDef::arrow(-FRAC_PI_4),
            Icon::ArrowAngleDown => GlyphDef::arrow(FRAC_PI_4),
            Icon::Circle => cf::CIRCLE,
            Icon::TriangleUp => GlyphDef::triangle(cf::TriangleStyle::Chevron, 0.0),
            Icon::TriangleDown => GlyphDef::triangle(cf::TriangleStyle::Chevron, PI),
            Icon::TriangleUpFilled => GlyphDef::triangle(cf::TriangleStyle::Filled, 0.0),
            Icon::TriangleDownFilled => GlyphDef::triangle(cf::TriangleStyle::Filled, PI),
            Icon::FlatRectangle => cf::FLAT_RECTANGLE,
            Icon::Rhombus => cf::RHOMBUS,
            Icon::Flag => cf::FLAG,
            Icon::Check => cf::CHECK,
            Icon::Cross => cf::CROSS,
            Icon::Exclamation => cf::EXCLAMATION,
            Icon::Star => cf::STAR,
            Icon::Heart => cf::HEART,
            Icon::ThumbsUp => cf::THUMBS_UP,
            Icon::ThumbsDown => cf::THUMBS_DOWN,
        }
    }

    /// Rating glyph definition. Ratings reuse the icon definitions, except the
    /// flat bar: the renderer tiles one copy per rating point, so that glyph
    /// uses the padded `RATING_BAR` and neighbouring points stay separate.
    fn for_rating(glyph: Icon) -> Self {
        match glyph {
            Icon::FlatRectangle => cf::RATING_BAR,
            other => Self::for_icon(other),
        }
    }
}

/// Icon variants used by the glyph tests.
/// Add new variants here when updating the match in `GlyphDef::for_icon`.
#[cfg(test)]
pub(crate) const ALL_ICONS: [Icon; 20] = [
    Icon::ArrowUp,
    Icon::ArrowRight,
    Icon::ArrowDown,
    Icon::ArrowAngleUp,
    Icon::ArrowAngleDown,
    Icon::Circle,
    Icon::TriangleUp,
    Icon::TriangleDown,
    Icon::TriangleUpFilled,
    Icon::TriangleDownFilled,
    Icon::FlatRectangle,
    Icon::Rhombus,
    Icon::Flag,
    Icon::Check,
    Icon::Cross,
    Icon::Exclamation,
    Icon::Star,
    Icon::Heart,
    Icon::ThumbsUp,
    Icon::ThumbsDown,
];

impl CfRatingPaint {
    /// Return the filled fraction of a circle rating.
    ///
    /// For scales with at least two tiers, counts zero and one select an
    /// empty circle. Each later tier fills one more part of the circle.
    fn circle_fill_fraction(&self) -> Option<f64> {
        if self.max == 0 {
            return None;
        }
        if self.max == 1 {
            return Some(f64::from(self.count > 0));
        }
        let tier = self.count.saturating_sub(1).min(self.max - 1);
        Some(f64::from(tier) / f64::from(self.max - 1))
    }

    /// Paint the rating starting at `slot` and stop before `right`.
    fn paint(&self, painter: &mut SceneBuilder, slot: GlyphSlot, right: i32) {
        match &self.style {
            Icon::Circle => {
                if slot.left < right
                    && let Some(fraction) = self.circle_fill_fraction()
                {
                    self.paint_circle(painter, slot, fraction);
                }
            }
            glyph => {
                let def = GlyphDef::for_rating(glyph.clone());
                for i in 0..count_as_i32(self.count) {
                    let glyph_slot = slot.nth(i);
                    if glyph_slot.left >= right {
                        break;
                    }
                    def.paint(painter, glyph_slot, &self.color);
                }
            }
        }
    }

    /// Paint one circle rating as a filled sector inside a stroked circle.
    fn paint_circle(&self, painter: &mut SceneBuilder, slot: GlyphSlot, fraction: f64) {
        if slot.size <= 0 {
            return;
        }
        let center = PointF::new(
            f64::from(slot.left) + f64::from(slot.size) / 2.0,
            f64::from(slot.top) + f64::from(slot.size) / 2.0,
        );
        let radius = f64::from(slot.size) * CIRCLE_RADIUS_FACTOR;
        let start_angle = -FRAC_PI_2;
        let fill = &self.color;
        if fraction >= 1.0 {
            painter.fill_circle(center.x, center.y, radius, fill);
        } else if fraction > 0.0 {
            let arc = ArcSpec::new(
                center,
                radius,
                start_angle,
                std::f64::consts::TAU * fraction,
            );
            let start = arc.start_point();
            let sector = [
                PathCmd::Move(center),
                PathCmd::Line(start),
                PathCmd::Arc(arc),
                PathCmd::Close,
            ];
            painter.fill_path(&Path::new(&sector), fill);
        }

        let outline = ArcSpec::new(center, radius, 0.0, std::f64::consts::TAU);
        let circle = [
            PathCmd::Move(outline.start_point()),
            PathCmd::Arc(outline),
            PathCmd::Close,
        ];
        let style = StrokeStyle {
            width: (f64::from(slot.size) * CIRCLE_STROKE_FACTOR).max(1.0),
            cap: LineCap::Butt,
            join: LineJoin::Round,
            miter_limit: DEFAULT_MITER_LIMIT,
            dash: &[],
        };
        painter.stroke_path(&Path::new(&circle), fill, &style);
    }
}

impl CfIconPaint {
    /// Paint one glyph into the `size`×`size` box at `(left, top)`.
    ///
    /// The glyph box is square, so the uniform fit fills it. The definition's
    /// rotation turns the placed geometry around the box centre.
    fn paint(&self, painter: &mut SceneBuilder, slot: GlyphSlot) {
        GlyphDef::for_icon(self.glyph.clone()).paint(painter, slot, &self.color);
    }
}

impl GlyphDef {
    /// Place this definition into the `size`×`size` box at `(left, top)` and
    /// paint each part.
    fn paint(&self, painter: &mut SceneBuilder, slot: GlyphSlot, color: &str) {
        if slot.size <= 0 {
            return;
        }
        let size = f64::from(slot.size);
        let Some(place) = Placement::fit(
            f64::from(slot.left),
            f64::from(slot.top),
            size,
            size,
            self.rotation,
        ) else {
            return;
        };
        // One bounded stack buffer, reused by every part: no per-glyph `Vec`.
        let mut buf = [PathCmd::Close; cf::MAX_PART_CMDS];
        for part in self.parts {
            match part {
                GlyphPart::Poly(vertices) => {
                    let Some(n) = place.emit_poly(vertices, &mut buf) else {
                        debug_assert!(false, "a glyph part exceeds MAX_PART_CMDS");
                        continue;
                    };
                    painter.fill_path(&Path::new(&buf[..n]), color);
                }
                GlyphPart::Segment { from, to, half } => {
                    let a = place.point(PointF::new(from.0, from.1));
                    let b = place.point(PointF::new(to.0, to.1));
                    if (b.x - a.x).hypot(b.y - a.y) <= f64::EPSILON {
                        continue;
                    }
                    buf[0] = PathCmd::Move(a);
                    buf[1] = PathCmd::Line(b);
                    let style = StrokeStyle {
                        width: 2.0 * place.length(*half),
                        cap: LineCap::Butt,
                        join: LineJoin::Miter,
                        miter_limit: DEFAULT_MITER_LIMIT,
                        dash: &[],
                    };
                    painter.stroke_path(&Path::new(&buf[..2]), color, &style);
                }
                GlyphPart::Circle { radius } => {
                    let c = place.point(PointF::new(0.5, 0.5));
                    painter.fill_circle(c.x, c.y, place.length(*radius), color);
                }
                GlyphPart::Star { inner } => {
                    let vertices = star_vertices(*inner);
                    let Some(n) = place.emit_poly(&vertices, &mut buf) else {
                        debug_assert!(false, "the star exceeds MAX_PART_CMDS");
                        continue;
                    };
                    painter.fill_path(&Path::new(&buf[..n]), color);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_canvas_core::scene::Primitive;
    use ironcalc_base::{
        cf_types::{CfDataBar, CfIcon, CfRating},
        types::{Color, Style},
    };
    fn rect(width: i32) -> PixelRect {
        PixelRect {
            top_left: Point { x: 0, y: 0 },
            width,
            height: 24,
        }
    }
    fn model() -> UserModel<'static> {
        UserModel::new_empty("cf", "en", "UTC", "en").unwrap()
    }
    fn fraction(count: u32, max: u32) -> Option<f64> {
        CfRatingPaint {
            style: Icon::Circle,
            color: String::new(),
            count,
            max,
            show_value: true,
        }
        .circle_fill_fraction()
    }
    fn extended() -> ExtendedStyle {
        ExtendedStyle {
            style: Style::default(),
            icon: None,
            data_bar: None,
            rating: None,
        }
    }

    #[test]
    fn resolved_colors_preserve_engine_values_and_category_fallbacks() {
        let workbook = model();
        let theme_color = Color::Theme(4, 0.25);
        let theme_rgb = workbook.resolve_color(&theme_color);
        for (color, expected_glyph, expected_positive, expected_negative) in [
            (Color::None, "#000000", "#638ec6", "#ff0000"),
            (
                Color::Rgb("#12Ab34".into()),
                "#12Ab34",
                "#12Ab34",
                "#12Ab34",
            ),
            (
                theme_color,
                theme_rgb.as_str(),
                theme_rgb.as_str(),
                theme_rgb.as_str(),
            ),
        ] {
            let ext = ExtendedStyle {
                style: Style::default(),
                icon: Some(CfIcon {
                    icon: Icon::ArrowUp,
                    color: color.clone(),
                    show_value: true,
                }),
                data_bar: Some(CfDataBar {
                    positive_color: color.clone(),
                    negative_color: color.clone(),
                    is_gradient: true,
                    value: 1.0,
                    axis_position: 0.5,
                    show_value: true,
                }),
                rating: Some(CfRating {
                    icon: Icon::Star,
                    color: color.clone(),
                    count: 3,
                    max: 5,
                    show_value: true,
                }),
            };
            let resolved = CfDecorationPaint::resolve(&ext, &workbook);
            assert_eq!(resolved.icon.unwrap().color, expected_glyph);
            assert_eq!(resolved.rating.unwrap().color, expected_glyph);
            let bar = resolved.data_bar.unwrap();
            assert_eq!(bar.positive, expected_positive);
            assert_eq!(bar.negative, expected_negative);
        }
    }

    #[test]
    fn light_shades_preserve_gradient_colours() {
        assert_eq!(light_color("#ff0000").as_ref(), "#ff9999");
        assert_eq!(light_color("#000000").as_ref(), "#999999");
    }

    #[test]
    fn narrow_cells_without_glyphs_skip_the_glyph_clip() {
        let workbook = model();
        let mut ext = extended();
        let narrow_cell = rect(5);
        let mut builder = SceneBuilder::default();
        CfDecorationPaint::resolve(&ext, &workbook).paint(&mut builder, narrow_cell);
        assert!(builder.finish().is_empty());

        ext.data_bar = Some(CfDataBar {
            positive_color: Color::Rgb("#3366cc".into()),
            negative_color: Color::None,
            is_gradient: false,
            value: 1.0,
            axis_position: 0.0,
            show_value: true,
        });
        let mut builder = SceneBuilder::default();
        CfDecorationPaint::resolve(&ext, &workbook).paint(&mut builder, narrow_cell);
        assert!(matches!(
            builder.finish().as_ref(),
            [Primitive::RectFill { color, .. }] if color.as_ref() == "#3366cc"
        ));
        assert_eq!(text_inset(&ext, narrow_cell), Some(0));
    }

    #[test]
    fn decorations_accept_tiny_placements_at_max_coordinates() {
        let mut ext = extended();
        ext.icon = Some(CfIcon {
            icon: Icon::ArrowUp,
            color: Color::Rgb("#112233".into()),
            show_value: true,
        });
        ext.data_bar = Some(CfDataBar {
            positive_color: Color::Rgb("#3366cc".into()),
            negative_color: Color::Rgb("#ff0000".into()),
            is_gradient: false,
            value: 1.0,
            axis_position: 0.0,
            show_value: true,
        });
        let cf = CfDecorationPaint::resolve(&ext, &model());
        for size in 0..=8 {
            let rect = PixelRect {
                top_left: Point {
                    x: i32::MAX - size,
                    y: i32::MAX - size,
                },
                width: size,
                height: size,
            };
            assert!(text_inset(&ext, rect).is_some());
            cf.paint(&mut SceneBuilder::default(), rect);
        }
    }
    #[test]
    fn combined_categories_keep_order_hide_value_and_clip_indicators() {
        let mut ext = extended();
        ext.icon = Some(CfIcon {
            icon: Icon::ArrowUp,
            color: Color::Rgb("#112233".into()),
            show_value: true,
        });
        ext.data_bar = Some(CfDataBar {
            positive_color: Color::Rgb("#3366cc".into()),
            negative_color: Color::Rgb("#ff0000".into()),
            is_gradient: true,
            value: 0.0,
            axis_position: 0.5,
            show_value: false,
        });
        ext.rating = Some(CfRating {
            icon: Icon::Star,
            count: 3,
            max: 5,
            color: Color::Rgb("#ffd700".into()),
            show_value: true,
        });
        let cf = CfDecorationPaint::resolve(&ext, &model());
        assert_eq!(text_inset(&ext, rect(30)), None);
        let mut builder = SceneBuilder::default();
        cf.paint(&mut builder, rect(30));
        let ops = builder.finish();
        assert!(
            matches!(&ops[0], Primitive::Gradient { from, to, .. } if &**from == "#ff0000" && &**to == "#ff9999")
        );
        assert!(matches!(&ops[1], Primitive::Clip { .. }));
        assert!(matches!(ops.last(), Some(Primitive::EndClip)));
        ext.data_bar.as_mut().unwrap().show_value = true;
        assert_eq!(text_inset(&ext, rect(30)), Some(30));
    }
    #[test]
    fn every_engine_icon_lowers_to_geometry() {
        for icon in ALL_ICONS {
            let mut ext = extended();
            ext.icon = Some(CfIcon {
                icon,
                color: Color::None,
                show_value: true,
            });
            let mut builder = SceneBuilder::default();
            CfDecorationPaint::resolve(&ext, &model()).paint(&mut builder, rect(100));
            assert!(!builder.finish().is_empty());
        }
    }
    #[test]
    fn circle_rating_uses_threshold_quarters() {
        assert_eq!(fraction(1, 5), Some(0.0));
        assert_eq!(fraction(2, 5), Some(0.25));
        assert_eq!(fraction(5, 5), Some(1.0));
        assert_eq!(fraction(2, 0), None);
    }
}
