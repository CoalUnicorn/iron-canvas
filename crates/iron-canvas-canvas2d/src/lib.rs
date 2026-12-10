//! Canvas 2D drawing for the iron-canvas grid renderer.
//!
//! [`CanvasPainter`] draws with the browser's HTML and offscreen contexts.
//! [`Canvas2dSceneBackend`] publishes frames to an HTML canvas.
//! [`OffscreenSceneBackend`] draws frames on an offscreen canvas.
//! [`theme_from_element`] reads theme values from the document.

mod backend;
mod painter;
pub mod theme_from_element;
mod worker;

pub use backend::{Canvas2dSceneBackend, OffscreenSceneBackend, OffscreenStagedFrame};
pub use painter::CanvasPainter;
pub use worker::WorkerRasterizer;
