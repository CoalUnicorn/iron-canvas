//! Canvas geometry in logical pixels.
//!
//! Every visible artifact composes from [`pixel_rect::PixelRect`] and
//! [`Line`]. The canvas extent lives in [`extent`], backend-shared
//! layout values in [`constants`], and stroke geometry in [`path`].

pub mod constants;
pub mod extent;
mod line;
pub mod path;
pub mod pixel_rect;
mod point;
pub mod prim;

pub use extent::{CanvasMetricError, CanvasMetrics, CanvasSize};
pub use line::{Line, Span};
pub use pixel_rect::{PixelRect, Side};
pub use point::{Point, PointF};
