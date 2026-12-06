//! Built-in vector glyphs. Coordinates run from 0 to 1 in both directions.
//! Positive rotation turns a glyph clockwise on the canvas.

use crate::{
    PixelRect,
    geometry::path::{Path, PathCmd, PointF},
    painter::{DEFAULT_MITER_LIMIT, LineCap, LineJoin, StrokeStyle},
    scene::SceneBuilder,
    shape::{place::Placement, star_vertices},
};

/// One drawing part of a glyph, in unit-box coordinates.
#[derive(Debug, Clone, Copy)]
enum GlyphPart {
    /// Closed filled polygon.
    Poly(&'static [(f64, f64)]),
    /// Stroked open segment with a unit-space half-thickness.
    Segment {
        from: (f64, f64),
        to: (f64, f64),
        half: f64,
    },
    /// A filled circle with a radius in unit-box coordinates.
    Circle { radius: f64 },
    /// Five-pointed star inscribed in the unit box.
    Star { inner: f64 },
}

/// The outline or fill used to draw a triangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriangleStyle {
    /// Open chevron made from two strokes.
    Chevron,
    /// Solid triangle.
    Filled,
}

#[cfg(test)]
impl GlyphPart {
    /// Number of path commands for this part. A circle uses a scene primitive.
    const fn cmd_count(&self) -> usize {
        match self {
            GlyphPart::Poly(v) => v.len() + 1,
            GlyphPart::Segment { .. } => 2,
            GlyphPart::Star { .. } => 11,
            GlyphPart::Circle { .. } => 0,
        }
    }
}

/// A vector drawing with a clockwise rotation about its center.
#[derive(Debug, Clone, Copy)]
pub struct GlyphDef {
    parts: &'static [GlyphPart],
    rotation: f64,
}

/// Maximum number of path commands in a built-in glyph part.
const MAX_PART_CMDS: usize = 11;

const fn rectangle(left: f64, top: f64, right: f64, bottom: f64) -> [(f64, f64); 4] {
    [(left, top), (right, top), (right, bottom), (left, bottom)]
}

// The arrow points right. All five directions use the same head and shaft.
const ARROW_HEAD: [(f64, f64); 3] = [(0.98, 0.5), (0.48, 0.02), (0.48, 0.98)];
const ARROW_SHAFT: [(f64, f64); 4] = rectangle(0.02, 0.38, 0.58, 0.62);
static ARROW_PARTS: [GlyphPart; 2] = [GlyphPart::Poly(&ARROW_HEAD), GlyphPart::Poly(&ARROW_SHAFT)];

const TRIANGLE_UP_FILLED_VERTS: [(f64, f64); 3] = [(0.5, 0.02), (0.98, 0.98), (0.02, 0.98)];
static TRIANGLE_CHEVRON_PARTS: [GlyphPart; 2] = [
    GlyphPart::Segment {
        from: (0.20, 0.65),
        to: (0.50, 0.35),
        half: 0.05,
    },
    GlyphPart::Segment {
        from: (0.50, 0.35),
        to: (0.80, 0.65),
        half: 0.05,
    },
];
static TRIANGLE_FILLED_PARTS: [GlyphPart; 1] = [GlyphPart::Poly(&TRIANGLE_UP_FILLED_VERTS)];
const FLAT_RECTANGLE_VERTS: [(f64, f64); 4] = rectangle(0.02, 0.36, 0.98, 0.64);
// Adjacent rating bars need a gap. Each bar occupies 66 percent of its slot.
const RATING_BAR_VERTS: [(f64, f64); 4] = rectangle(0.17, 0.36, 0.83, 0.64);
const RHOMBUS_VERTS: [(f64, f64); 4] = [(0.5, 0.02), (0.98, 0.5), (0.5, 0.98), (0.02, 0.5)];
const FLAG_POLE: [(f64, f64); 4] = rectangle(0.12, 0.02, 0.24, 0.98);
const FLAG_BANNER: [(f64, f64); 5] = [
    (0.24, 0.06),
    (0.96, 0.18),
    (0.78, 0.42),
    (0.96, 0.66),
    (0.24, 0.66),
];
const EXCLAMATION_BAR: [(f64, f64); 4] = rectangle(0.42, 0.06, 0.58, 0.64);
const EXCLAMATION_DOT: [(f64, f64); 4] = rectangle(0.42, 0.76, 0.58, 0.94);
const HEART_VERTS: [(f64, f64); 10] = [
    (0.5, 0.94),
    (0.08, 0.52),
    (0.04, 0.30),
    (0.16, 0.10),
    (0.36, 0.08),
    (0.5, 0.26),
    (0.64, 0.08),
    (0.84, 0.10),
    (0.96, 0.30),
    (0.92, 0.52),
];
const THUMBS_UP_CUFF: [(f64, f64); 4] = rectangle(0.08, 0.36, 0.26, 0.94);
const THUMBS_UP_PALM: [(f64, f64); 4] = rectangle(0.32, 0.44, 0.74, 0.94);
const THUMBS_UP_FINGER: [(f64, f64); 4] = rectangle(0.44, 0.06, 0.62, 0.44);
const THUMBS_DOWN_CUFF: [(f64, f64); 4] = rectangle(0.08, 0.06, 0.26, 0.64);
const THUMBS_DOWN_PALM: [(f64, f64); 4] = rectangle(0.32, 0.06, 0.74, 0.56);
const THUMBS_DOWN_FINGER: [(f64, f64); 4] = rectangle(0.44, 0.56, 0.62, 0.94);

/// Ratio of the inner radius to the outer radius of the built-in star.
const STAR_INNER: f64 = 0.382;

impl GlyphDef {
    /// Build the shared +x arrow with a clockwise rotation in Y-down space.
    ///
    /// Placement applies the angle to the shared parts. This avoids one static
    /// shape definition for each arrow direction.
    pub const fn arrow(rotation: f64) -> Self {
        Self {
            parts: &ARROW_PARTS,
            rotation,
        }
    }

    /// Build an up- or down-facing triangle icon from shared geometry.
    ///
    /// `rotation` is clockwise in Y-down space. Use a half turn for down-facing
    /// variants.
    pub const fn triangle(style: TriangleStyle, rotation: f64) -> Self {
        let parts: &'static [GlyphPart] = match style {
            TriangleStyle::Chevron => &TRIANGLE_CHEVRON_PARTS,
            TriangleStyle::Filled => &TRIANGLE_FILLED_PARTS,
        };
        Self { parts, rotation }
    }
}

pub const CIRCLE: GlyphDef = GlyphDef {
    parts: &[GlyphPart::Circle { radius: 0.5 }],
    rotation: 0.0,
};
pub const FLAT_RECTANGLE: GlyphDef = GlyphDef {
    parts: &[GlyphPart::Poly(&FLAT_RECTANGLE_VERTS)],
    rotation: 0.0,
};

/// A horizontal bar with space at each end for adjacent copies.
pub const RATING_BAR: GlyphDef = GlyphDef {
    parts: &[GlyphPart::Poly(&RATING_BAR_VERTS)],
    rotation: 0.0,
};
pub const RHOMBUS: GlyphDef = GlyphDef {
    parts: &[GlyphPart::Poly(&RHOMBUS_VERTS)],
    rotation: 0.0,
};
pub const FLAG: GlyphDef = GlyphDef {
    parts: &[GlyphPart::Poly(&FLAG_POLE), GlyphPart::Poly(&FLAG_BANNER)],
    rotation: 0.0,
};
pub const CHECK: GlyphDef = GlyphDef {
    parts: &[
        GlyphPart::Segment {
            from: (0.12, 0.55),
            to: (0.40, 0.85),
            half: 0.11,
        },
        GlyphPart::Segment {
            from: (0.40, 0.85),
            to: (0.90, 0.16),
            half: 0.11,
        },
    ],
    rotation: 0.0,
};
pub const CROSS: GlyphDef = GlyphDef {
    parts: &[
        GlyphPart::Segment {
            from: (0.16, 0.16),
            to: (0.84, 0.84),
            half: 0.12,
        },
        GlyphPart::Segment {
            from: (0.84, 0.16),
            to: (0.16, 0.84),
            half: 0.12,
        },
    ],
    rotation: 0.0,
};
pub const EXCLAMATION: GlyphDef = GlyphDef {
    parts: &[
        GlyphPart::Poly(&EXCLAMATION_BAR),
        GlyphPart::Poly(&EXCLAMATION_DOT),
    ],
    rotation: 0.0,
};
pub const STAR: GlyphDef = GlyphDef {
    parts: &[GlyphPart::Star { inner: STAR_INNER }],
    rotation: 0.0,
};
pub const HEART: GlyphDef = GlyphDef {
    parts: &[GlyphPart::Poly(&HEART_VERTS)],
    rotation: 0.0,
};
pub const THUMBS_UP: GlyphDef = GlyphDef {
    parts: &[
        GlyphPart::Poly(&THUMBS_UP_CUFF),
        GlyphPart::Poly(&THUMBS_UP_PALM),
        GlyphPart::Poly(&THUMBS_UP_FINGER),
    ],
    rotation: 0.0,
};
pub const THUMBS_DOWN: GlyphDef = GlyphDef {
    parts: &[
        GlyphPart::Poly(&THUMBS_DOWN_CUFF),
        GlyphPart::Poly(&THUMBS_DOWN_PALM),
        GlyphPart::Poly(&THUMBS_DOWN_FINGER),
    ],
    rotation: 0.0,
};

impl GlyphDef {
    /// Draw the glyph in the center of the rectangle.
    /// The shorter side sets the scale so the glyph keeps its proportions.
    pub fn paint(&self, painter: &mut SceneBuilder, rect: PixelRect, color: &str) {
        let Some(place) = Placement::fit(
            f64::from(rect.left()),
            f64::from(rect.top()),
            f64::from(rect.width),
            f64::from(rect.height),
            self.rotation,
        ) else {
            return;
        };
        for part in self.parts {
            match part {
                GlyphPart::Poly(vertices) => fill_polygon(painter, &place, vertices, color),
                GlyphPart::Star { inner } => {
                    fill_polygon(painter, &place, &star_vertices(*inner), color)
                }
                GlyphPart::Segment { from, to, half } => {
                    let a = place.transform_point(PointF::new(from.0, from.1));
                    let b = place.transform_point(PointF::new(to.0, to.1));
                    if (b.x - a.x).hypot(b.y - a.y) <= f64::EPSILON {
                        continue;
                    }
                    let line = [PathCmd::Move(a), PathCmd::Line(b)];
                    let style = StrokeStyle {
                        width: 2.0 * place.transform_length(*half),
                        cap: LineCap::Butt,
                        join: LineJoin::Miter,
                        miter_limit: DEFAULT_MITER_LIMIT,
                        dash: &[],
                    };
                    painter.stroke_path(&Path::new(&line), color, &style);
                }
                GlyphPart::Circle { radius } => {
                    painter.fill_circle(
                        place.center.x,
                        place.center.y,
                        place.transform_length(*radius),
                        color,
                    );
                }
            }
        }
    }
}

fn fill_polygon(
    painter: &mut SceneBuilder,
    place: &Placement,
    vertices: &[(f64, f64)],
    color: &str,
) {
    // The built-in shapes have fixed sizes. A stack buffer holds the largest closed path.
    let mut commands = [PathCmd::Close; MAX_PART_CMDS];
    let count = place
        .write_polygon(vertices, &mut commands)
        .expect("built-in glyph fits the path buffer");
    painter.fill_path(&Path::new(&commands[..count]), color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

    // Rotation preserves the number of path commands.
    fn all_glyphs() -> [GlyphDef; 15] {
        [
            GlyphDef::arrow(0.0),
            GlyphDef::triangle(TriangleStyle::Chevron, 0.0),
            GlyphDef::triangle(TriangleStyle::Filled, 0.0),
            CIRCLE,
            FLAT_RECTANGLE,
            RATING_BAR,
            RHOMBUS,
            FLAG,
            CHECK,
            CROSS,
            EXCLAMATION,
            STAR,
            HEART,
            THUMBS_UP,
            THUMBS_DOWN,
        ]
    }

    #[test]
    fn every_glyph_fits_the_placement_buffer() {
        for def in all_glyphs() {
            for part in def.parts {
                assert!(
                    part.cmd_count() <= MAX_PART_CMDS,
                    "a part needs {} slots, capacity is {MAX_PART_CMDS}",
                    part.cmd_count(),
                );
            }
        }
    }

    #[test]
    fn the_largest_definition_matches_the_buffer_capacity() {
        let largest = all_glyphs()
            .iter()
            .flat_map(|def| def.parts.iter())
            .map(GlyphPart::cmd_count)
            .max()
            .expect("at least one glyph");
        assert_eq!(
            largest, MAX_PART_CMDS,
            "capacity must equal the largest definition; raise it only with the definitions",
        );
    }

    #[test]
    fn every_glyph_has_at_least_one_part() {
        for def in all_glyphs() {
            assert!(!def.parts.is_empty());
        }
    }

    #[test]
    fn the_five_arrow_variants_share_one_definition() {
        let arrows = [
            GlyphDef::arrow(-FRAC_PI_2),
            GlyphDef::arrow(0.0),
            GlyphDef::arrow(FRAC_PI_2),
            GlyphDef::arrow(-FRAC_PI_4),
            GlyphDef::arrow(FRAC_PI_4),
        ];
        for def in &arrows {
            assert!(std::ptr::eq(def.parts.as_ptr(), ARROW_PARTS.as_ptr()));
            assert_eq!(def.parts.len(), ARROW_PARTS.len());
        }
        assert_eq!(arrows[0].rotation, -FRAC_PI_2);
        assert_eq!(arrows[1].rotation, 0.0);
        assert_eq!(arrows[2].rotation, FRAC_PI_2);
        assert_eq!(arrows[3].rotation, -FRAC_PI_4);
        assert_eq!(arrows[4].rotation, FRAC_PI_4);
    }

    #[test]
    fn triangle_variants_share_geometry_and_rotate_for_down() {
        let chevron_up = GlyphDef::triangle(TriangleStyle::Chevron, 0.0);
        let chevron_down = GlyphDef::triangle(TriangleStyle::Chevron, std::f64::consts::PI);
        let filled_up = GlyphDef::triangle(TriangleStyle::Filled, 0.0);
        let filled_down = GlyphDef::triangle(TriangleStyle::Filled, std::f64::consts::PI);

        assert_eq!(chevron_up.parts.as_ptr(), chevron_down.parts.as_ptr());
        assert_eq!(chevron_up.parts.len(), 2);
        assert_eq!(filled_up.parts.as_ptr(), filled_down.parts.as_ptr());
        assert_eq!(filled_up.parts.len(), 1);
        assert_eq!(chevron_down.rotation, std::f64::consts::PI);
        assert_eq!(filled_down.rotation, std::f64::consts::PI);
    }

    #[test]
    fn each_rotation_points_the_arrow_the_expected_way() {
        // The unrotated tip is the +x point.
        let tip = PointF::new(0.98, 0.5);
        let place = |def: &GlyphDef| Placement::fit(0.0, 0.0, 1.0, 1.0, def.rotation).unwrap();
        let p = |def: &GlyphDef| place(def).point(tip);

        let right = p(&GlyphDef::arrow(0.0));
        assert!(right.x > 0.9 && (right.y - 0.5).abs() < 1e-9);
        let down = p(&GlyphDef::arrow(FRAC_PI_2));
        assert!((down.x - 0.5).abs() < 1e-9 && down.y > 0.9);
        let up = p(&GlyphDef::arrow(-FRAC_PI_2));
        assert!((up.x - 0.5).abs() < 1e-9 && up.y < 0.1);
        let angle_down = p(&GlyphDef::arrow(FRAC_PI_4));
        assert!(angle_down.x > 0.7 && angle_down.y > 0.7);
        let angle_up = p(&GlyphDef::arrow(-FRAC_PI_4));
        assert!(angle_up.x > 0.7 && angle_up.y < 0.3);
    }
}
