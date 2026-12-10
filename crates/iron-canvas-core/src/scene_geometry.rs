//! Grid geometry for a model-independent viewport.

mod axis;
mod fragment;
mod range;
mod viewport;

pub use axis::{
    Axis, AxisBand, AxisBandOptions, AxisCell, AxisError, sample_axis, sample_bands,
    sample_viewport_bands,
};
pub use fragment::{RangeFragment, RefCorner, RefZone};
pub use range::{CellCoord, GridRange};
pub use viewport::{GridGeometry, GridHit, GridPane, GridResize};
