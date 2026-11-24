//! Transfer resolved drawing commands between the page and a worker.

use serde::{Deserialize, Serialize};
use std::fmt;

use super::{GridScene, Primitive};
use crate::{CanvasMetrics, CanvasSize, PixelRect, Point};

const VERSION: u8 = 1;
const MAX_PAYLOAD: usize = 32 * 1024 * 1024;
const MAX_CLIP_DEPTH: usize = 128;

#[derive(Debug, Serialize, Deserialize)]
pub enum WorkerLayers {
    Full { grid: GridScene, overlay: GridScene },
    Overlay { overlay: GridScene },
}

/// Only pixel input crosses the worker boundary. The page keeps query data.
#[derive(Debug, Serialize, Deserialize)]
pub struct WorkerFrame {
    pub attempt: u32,
    pub grid_id: u32,
    pub size: CanvasSize,
    pub dpr: f64,
    pub layers: WorkerLayers,
}

#[derive(Debug)]
pub enum WorkerFrameError {
    Version,
    Size,
    Data(serde_json::Error),
    CanvasMetrics,
    Clip,
}

impl fmt::Display for WorkerFrameError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Version => formatter.write_str("Unsupported worker frame version."),
            Self::Size => formatter.write_str("Worker frame exceeds the byte limit."),
            Self::Data(error) => write!(formatter, "Invalid worker frame data: {error}"),
            Self::CanvasMetrics => formatter.write_str("Invalid worker canvas metrics."),
            Self::Clip => formatter.write_str("Invalid worker frame clip."),
        }
    }
}

impl std::error::Error for WorkerFrameError {}

impl WorkerFrame {
    pub fn encode(&self) -> Result<Vec<u8>, WorkerFrameError> {
        let mut bytes = vec![VERSION];
        serde_json::to_writer(&mut bytes, self).map_err(WorkerFrameError::Data)?;
        if bytes.len() > MAX_PAYLOAD {
            return Err(WorkerFrameError::Size);
        }
        Ok(bytes)
    }

    /// Decode and check clip nesting before commands can reach a painter.
    pub fn decode(bytes: &[u8]) -> Result<Self, WorkerFrameError> {
        if bytes.len() > MAX_PAYLOAD {
            return Err(WorkerFrameError::Size);
        }
        let Some((&VERSION, payload)) = bytes.split_first() else {
            return Err(WorkerFrameError::Version);
        };
        let frame: Self = serde_json::from_slice(payload).map_err(WorkerFrameError::Data)?;
        let (width, height) = frame.metrics()?.logical_extent();
        match &frame.layers {
            WorkerLayers::Full { grid, overlay } => {
                if grid.clip
                    != (PixelRect {
                        top_left: Point::default(),
                        width,
                        height,
                    })
                {
                    return Err(WorkerFrameError::Clip);
                }
                validate_clips(grid)?;
                validate_clips(overlay)?;
            }
            WorkerLayers::Overlay { overlay } => validate_clips(overlay)?,
        }
        Ok(frame)
    }

    pub fn metrics(&self) -> Result<CanvasMetrics, WorkerFrameError> {
        let metrics =
            CanvasMetrics::new(self.size, self.dpr).map_err(|_| WorkerFrameError::CanvasMetrics)?;
        let (width, height) = metrics.backing_size();
        if width == 0 || height == 0 {
            return Err(WorkerFrameError::CanvasMetrics);
        }
        Ok(metrics)
    }
}

fn validate_clips(scene: &GridScene) -> Result<(), WorkerFrameError> {
    if !scene.clip.is_valid() {
        return Err(WorkerFrameError::Clip);
    }
    // A command can open a clip in one pass and close it in another pass.
    // The painter adds a separate viewport clip around the complete scene.
    let mut depth = 0_u32;
    for primitive in scene.passes.iter().flat_map(|pass| pass.iter()) {
        match primitive {
            Primitive::Clip { rect } => {
                if !rect.is_valid() || depth as usize == MAX_CLIP_DEPTH {
                    return Err(WorkerFrameError::Clip);
                }
                depth += 1;
            }
            Primitive::EndClip => depth = depth.checked_sub(1).ok_or(WorkerFrameError::Clip)?,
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
        Ok(())
    } else {
        Err(WorkerFrameError::Clip)
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use crate::{
        geometry::PointF,
        painter::{TextAlign, TextBaseline},
        scene::SceneBuilder,
    };

    use super::{
        CanvasSize, GridScene, PixelRect, Point, Primitive, WorkerFrame, WorkerFrameError,
        WorkerLayers,
    };

    fn frame(overlay: GridScene) -> WorkerFrame {
        WorkerFrame {
            attempt: 7,
            grid_id: 2,
            size: CanvasSize { w: 40.0, h: 30.0 },
            dpr: 1.25,
            layers: WorkerLayers::Overlay { overlay },
        }
    }

    #[test]
    fn worker_commands_keep_float_coordinates_and_utf8_text() {
        let clip = PixelRect {
            top_left: Point::default(),
            width: 40,
            height: 30,
        };
        let mut paint = SceneBuilder::default();
        paint.push_clip(clip);
        paint.fill_text(
            "Á🦉",
            PointF::new(2.375, 11.123456789012345),
            "12px Arial",
            "#ff00aa",
            TextAlign::Center,
            TextBaseline::Alphabetic,
        );
        paint.pop_clip();
        let overlay = GridScene {
            clip,
            passes: vec![paint.finish()],
        };
        let encoded = frame(overlay.clone()).encode().unwrap();
        let decoded = WorkerFrame::decode(&encoded).unwrap();
        assert_eq!(decoded.attempt, 7);
        assert_eq!(decoded.grid_id, 2);
        assert_eq!(decoded.metrics().unwrap().backing_size(), (50, 37));
        let WorkerLayers::Overlay { overlay: decoded } = decoded.layers else {
            panic!("expected overlay");
        };
        assert_eq!(decoded, overlay);
    }

    #[test]
    fn worker_rejects_invalid_versions_and_clip_commands() {
        let clip = PixelRect {
            top_left: Point::default(),
            width: 40,
            height: 30,
        };
        for primitive in [Primitive::EndClip, Primitive::Clip { rect: clip }] {
            let frame = frame(GridScene {
                clip,
                passes: vec![Rc::from([primitive])],
            });
            let mut bytes = frame.encode().unwrap();
            assert!(matches!(
                WorkerFrame::decode(&bytes),
                Err(WorkerFrameError::Clip)
            ));
            bytes[0] = 0;
            assert!(matches!(
                WorkerFrame::decode(&bytes),
                Err(WorkerFrameError::Version)
            ));
        }
    }
}
