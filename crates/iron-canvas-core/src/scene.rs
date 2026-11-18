//! Owned, resolved drawing input. This module has no worksheet model or policy.
//!
//! Each paint pass shares its command buffer. Each command owns its path and
//! dash buffers. A scene clone shares complete passes and their contents.

use crate::geometry::path::{Path, PathCmd, PointF};
use crate::painter::{LineCap, LineJoin, Painter, StrokeStyle, TextAlign, TextBaseline};
use crate::{Line, PixelRect};
use std::collections::HashSet;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
pub struct SceneStroke {
    pub width: f64,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f64,
    /// Owned dash lengths. Cloning this style copies the slice.
    pub dash: Box<[f64]>,
}

/// One drawing command. A clone copies path and dash buffers.
/// Clone a complete scene to share its passes without these copies.
#[derive(Debug, Clone, PartialEq)]
pub enum Primitive {
    RectFill {
        rect: PixelRect,
        color: Rc<str>,
    },
    Gradient {
        rect: PixelRect,
        from: Rc<str>,
        to: Rc<str>,
    },
    FillPath {
        path: Box<[PathCmd]>,
        color: Rc<str>,
    },
    StrokePath {
        path: Box<[PathCmd]>,
        color: Rc<str>,
        style: SceneStroke,
    },
    Circle {
        cx: f64,
        cy: f64,
        radius: f64,
        color: Rc<str>,
    },
    Line {
        line: Line,
        color: Rc<str>,
        width: f64,
    },
    TextLine {
        x1: f64,
        x2: f64,
        y: f64,
        color: Rc<str>,
        width: f64,
    },
    Clip {
        rect: PixelRect,
    },
    EndClip,
    Text {
        text: String,
        x: f64,
        y: f64,
        font_css: Rc<str>,
        color: Rc<str>,
        align: TextAlign,
        baseline: TextBaseline,
    },
}
/// Ordered drawing passes. The producer decides the meaning of each pass.
#[derive(Debug, Clone, PartialEq)]
pub struct GridScene {
    pub clip: PixelRect,
    pub passes: Vec<Rc<[Primitive]>>,
}
impl GridScene {
    /// Execute prepared primitives without model reads or text measurement.
    pub fn paint(&self, painter: &impl Painter) {
        painter.push_clip(self.clip);
        for pass in &self.passes {
            for op in pass.iter() {
                op.paint(painter);
            }
        }
        painter.pop_clip();
    }

    /// Append `above` passes after this scene's passes. Cloning a pass shares
    /// its command buffer, so the result is cheap to build.
    pub fn stack(&self, above: &GridScene) -> GridScene {
        let mut passes = Vec::with_capacity(self.passes.len() + above.passes.len());
        passes.extend(self.passes.iter().cloned());
        passes.extend(above.passes.iter().cloned());
        GridScene {
            clip: self.clip,
            passes,
        }
    }

    /// An empty scene with the same clip as this one.
    pub fn empty_like(&self) -> GridScene {
        GridScene {
            clip: self.clip,
            passes: Vec::new(),
        }
    }
}

/// The two resolved layers of one frame.
///
/// The grid layer holds persistent worksheet content. The overlay layer holds
/// transient interaction paint above it. The overlay layer is empty when the
/// request has no overlay input.
#[derive(Debug, Clone, Copy)]
pub struct FrameScene<'a> {
    pub grid: &'a GridScene,
    pub overlay: &'a GridScene,
}
impl FrameScene<'_> {
    /// One scene with the overlay passes after the grid passes.
    pub fn combined(&self) -> GridScene {
        self.grid.stack(self.overlay)
    }
}

/// Which layers a staged frame replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameChange {
    /// The grid and overlay layers were both resolved again.
    Full,
    /// Only overlay paint changed. A backend that keeps grid pixels keeps
    /// them and redraws only the overlay layer.
    OverlayOnly,
}
impl Primitive {
    fn paint(&self, painter: &impl Painter) {
        match self {
            Primitive::RectFill { rect, color } => painter.rect_fill(*rect, color),
            Primitive::Gradient { rect, from, to } => painter.rect_fill_hgradient(*rect, from, to),
            Primitive::FillPath { path, color } => painter.fill_path(&Path::new(path), color),
            Primitive::StrokePath { path, color, style } => painter.stroke_path(
                &Path::new(path),
                color,
                &StrokeStyle {
                    width: style.width,
                    cap: style.cap,
                    join: style.join,
                    miter_limit: style.miter_limit,
                    dash: &style.dash,
                },
            ),
            Primitive::Circle {
                cx,
                cy,
                radius,
                color,
            } => painter.fill_circle(*cx, *cy, *radius, color),
            Primitive::Line { line, color, width } => painter.stroke_line(*line, color, *width),
            Primitive::TextLine {
                x1,
                x2,
                y,
                color,
                width,
            } => painter.stroke_text_hline(*x1, *x2, *y, color, *width),
            Primitive::Clip { rect } => painter.push_clip(*rect),
            Primitive::EndClip => painter.pop_clip(),
            Primitive::Text {
                text,
                x,
                y,
                font_css,
                color,
                align,
                baseline,
            } => painter.fill_text(
                text,
                PointF::new(*x, *y),
                font_css,
                color,
                *align,
                *baseline,
            ),
        }
    }
}

/// FNV-1a for the short color and font strings in one pass.
/// The default SipHash costs more than the string copy it replaces.
struct StringHasher(u64);

impl Default for StringHasher {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl std::hash::Hasher for StringHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// Shares one `Rc<str>` for each distinct string in a scene pass.
#[derive(Default)]
struct Interner {
    values: HashSet<Rc<str>, std::hash::BuildHasherDefault<StringHasher>>,
}

impl Interner {
    fn intern(&mut self, value: &str) -> Rc<str> {
        if let Some(shared) = self.values.get(value) {
            return Rc::clone(shared);
        }
        let shared: Rc<str> = Rc::from(value);
        self.values.insert(Rc::clone(&shared));
        shared
    }
}

/// Builds one pass from already resolved primitive arguments.
///
/// Colors and fonts repeat across cells. Each distinct string is stored once
/// per pass, so a uniform sheet does not allocate one `Rc<str>` per primitive.
#[derive(Default)]
pub struct SceneBuilder {
    ops: Vec<Primitive>,
    colors: Interner,
    fonts: Interner,
}
impl SceneBuilder {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            ops: Vec::with_capacity(capacity),
            ..Self::default()
        }
    }

    pub fn finish(self) -> Rc<[Primitive]> {
        self.ops.into()
    }
    pub fn rect_fill(&mut self, rect: PixelRect, color: &str) {
        let color = self.colors.intern(color);
        self.ops.push(Primitive::RectFill { rect, color });
    }
    pub fn rect_fill_hgradient(&mut self, rect: PixelRect, from: &str, to: &str) {
        let from = self.colors.intern(from);
        let to = self.colors.intern(to);
        self.ops.push(Primitive::Gradient { rect, from, to });
    }
    pub fn fill_path(&mut self, path: &Path<'_>, color: &str) {
        let color = self.colors.intern(color);
        self.ops.push(Primitive::FillPath {
            path: Box::from(path.cmds()),
            color,
        });
    }
    pub fn stroke_path(&mut self, path: &Path<'_>, color: &str, style: &StrokeStyle<'_>) {
        let color = self.colors.intern(color);
        self.ops.push(Primitive::StrokePath {
            path: Box::from(path.cmds()),
            color,
            style: SceneStroke {
                width: style.width,
                cap: style.cap,
                join: style.join,
                miter_limit: style.miter_limit,
                dash: Box::from(style.dash),
            },
        });
    }
    pub fn fill_circle(&mut self, cx: f64, cy: f64, radius: f64, color: &str) {
        let color = self.colors.intern(color);
        self.ops.push(Primitive::Circle {
            cx,
            cy,
            radius,
            color,
        });
    }
    pub fn stroke_line(&mut self, line: Line, color: &str, width: f64) {
        let color = self.colors.intern(color);
        self.ops.push(Primitive::Line { line, color, width });
    }
    pub fn stroke_text_hline(&mut self, x1: f64, x2: f64, y: f64, color: &str, width: f64) {
        let color = self.colors.intern(color);
        self.ops.push(Primitive::TextLine {
            x1,
            x2,
            y,
            color,
            width,
        });
    }
    pub fn push_clip(&mut self, rect: PixelRect) {
        self.ops.push(Primitive::Clip { rect });
    }
    pub fn pop_clip(&mut self) {
        self.ops.push(Primitive::EndClip);
    }
    pub fn fill_text(
        &mut self,
        text: &str,
        position: PointF,
        font_css: &str,
        color: &str,
        align: TextAlign,
        baseline: TextBaseline,
    ) {
        let font_css = self.fonts.intern(font_css);
        let color = self.colors.intern(color);
        self.ops.push(Primitive::Text {
            text: text.to_owned(),
            x: position.x,
            y: position.y,
            font_css,
            color,
            align,
            baseline,
        });
    }
}

/// A backend stages drawing output without changing visible output.
/// A failed stage or commit preserves the previous visible frame.
/// A successful commit publishes the staged output in one operation.
pub trait RenderBackend {
    type StagedFrame;
    type Error;
    fn metrics(&self) -> &dyn crate::painter::TextMetrics;

    /// Draw a complete scene into staged output. Exports use this path.
    fn stage_frame(&mut self, scene: &GridScene) -> Result<Self::StagedFrame, Self::Error>;

    /// Stage one frame as a grid layer plus an overlay layer.
    ///
    /// A backend that keeps the grid pixels of the previous frame draws only
    /// the overlay layer when `change` is [`FrameChange::OverlayOnly`]. The
    /// default draws the combined scene again.
    fn stage_layers(
        &mut self,
        frame: &FrameScene<'_>,
        change: FrameChange,
    ) -> Result<Self::StagedFrame, Self::Error> {
        let _ = change;
        self.stage_frame(&frame.combined())
    }

    fn commit_frame(&mut self, staged: Self::StagedFrame) -> Result<(), Self::Error>;
}
