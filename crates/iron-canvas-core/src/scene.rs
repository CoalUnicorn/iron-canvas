//! Owned, resolved drawing input. This module has no worksheet model or policy.
//!
//! Each paint pass shares its command buffer. Each command owns its path and
//! dash buffers. A scene clone shares complete passes and their contents.

use crate::geometry::path::{Path, PathCmd, PointF};
use crate::painter::{LineCap, LineJoin, Painter, StrokeStyle, TextAlign, TextBaseline};
use crate::{Line, PixelRect};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashSet;
use std::rc::Rc;

mod frame;
pub mod worker;

pub use frame::{FrameChange, FrameScene, RenderBackend};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneStroke {
    pub width: f64,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f64,
    /// Owned dash lengths. Cloning this style copies the slice.
    pub dash: Box<[f64]>,
}

impl SceneStroke {
    fn from_style(style: &StrokeStyle<'_>) -> Self {
        Self {
            width: style.width,
            cap: style.cap,
            join: style.join,
            miter_limit: style.miter_limit,
            dash: Box::from(style.dash),
        }
    }

    fn as_style(&self) -> StrokeStyle<'_> {
        StrokeStyle {
            width: self.width,
            cap: self.cap,
            join: self.join,
            miter_limit: self.miter_limit,
            dash: &self.dash,
        }
    }
}

/// One drawing command. A clone copies path and dash buffers.
/// Clone a complete scene to share its passes without these copies.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridScene {
    pub clip: PixelRect,
    pub passes: Vec<Rc<[Primitive]>>,
}

/// A scene cannot replay its clip commands safely.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SceneClipError {
    InvalidRectangle,
    UnmatchedEnd,
    UnclosedClip,
}

impl std::fmt::Display for SceneClipError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::InvalidRectangle => "A scene clip has an invalid rectangle.",
            Self::UnmatchedEnd => "A scene clip ends before it starts.",
            Self::UnclosedClip => "A scene clip has no end.",
        })
    }
}

impl std::error::Error for SceneClipError {}

impl GridScene {
    /// Check the viewport and clip commands. Return the maximum command depth.
    /// A clip can start in one pass and end in a later pass.
    pub fn validate_clips(&self) -> Result<usize, SceneClipError> {
        if !self.clip.is_valid() {
            return Err(SceneClipError::InvalidRectangle);
        }
        let mut depth = 0_usize;
        let mut maximum = 0;
        for primitive in self.passes.iter().flat_map(|pass| pass.iter()) {
            match primitive {
                Primitive::Clip { rect } => {
                    if !rect.is_valid() {
                        return Err(SceneClipError::InvalidRectangle);
                    }
                    depth += 1;
                    maximum = maximum.max(depth);
                }
                Primitive::EndClip => {
                    depth = depth.checked_sub(1).ok_or(SceneClipError::UnmatchedEnd)?;
                }
                Primitive::RectFill { .. }
                | Primitive::Gradient { .. }
                | Primitive::FillPath { .. }
                | Primitive::StrokePath { .. }
                | Primitive::Circle { .. }
                | Primitive::Line { .. }
                | Primitive::TextLine { .. }
                | Primitive::Text { .. } => {}
            }
        }
        if depth == 0 {
            Ok(maximum)
        } else {
            Err(SceneClipError::UnclosedClip)
        }
    }

    /// Execute prepared primitives without model reads or text measurement.
    /// Call [`Self::validate_clips`] before replaying commands from an external source.
    pub fn paint(&self, painter: &impl Painter) {
        painter.push_clip(self.clip);
        for pass in &self.passes {
            for op in pass.iter() {
                op.paint(painter);
            }
        }
        painter.pop_clip();
    }

    /// Append `above` passes after this scene's passes.
    /// Keep this scene's viewport and clip the added passes to their own bounds.
    pub fn stack(&self, above: &GridScene) -> GridScene {
        let above = above.with_viewport(self.clip);
        let mut passes = Vec::with_capacity(self.passes.len() + above.passes.len());
        passes.extend(self.passes.iter().cloned());
        passes.extend(above.passes.iter().cloned());
        GridScene {
            clip: self.clip,
            passes,
        }
    }

    /// Use `viewport` as the outer clip. Keep the original clip for these passes.
    pub fn with_viewport(&self, viewport: PixelRect) -> Cow<'_, Self> {
        if self.clip == viewport {
            return Cow::Borrowed(self);
        }

        let mut passes = Vec::new();
        if self.clip.is_valid()
            && viewport.is_valid()
            && self.passes.iter().any(|pass| !pass.is_empty())
            && let Some(clip) = self.clip.intersection(viewport)
        {
            // Use separate passes so the existing command buffers stay shared.
            passes.reserve(self.passes.len() + 2);
            passes.push(Rc::from([Primitive::Clip { rect: clip }]));
            passes.extend(self.passes.iter().cloned());
            passes.push(Rc::from([Primitive::EndClip]));
        }
        Cow::Owned(Self {
            clip: viewport,
            passes,
        })
    }

    /// An empty scene with the same clip as this one.
    pub fn empty_like(&self) -> GridScene {
        GridScene {
            clip: self.clip,
            passes: Vec::new(),
        }
    }
}

impl Primitive {
    fn paint(&self, painter: &impl Painter) {
        match self {
            Primitive::RectFill { rect, color } => painter.rect_fill(*rect, color),
            Primitive::Gradient { rect, from, to } => painter.rect_fill_hgradient(*rect, from, to),
            Primitive::FillPath { path, color } => painter.fill_path(&Path::new(path), color),
            Primitive::StrokePath { path, color, style } => {
                painter.stroke_path(&Path::new(path), color, &style.as_style());
            }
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
            style: SceneStroke::from_style(style),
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
