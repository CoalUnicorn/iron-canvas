//! Navigation intents and keyboard classification.

mod keyboard;

pub use keyboard::{BindingProfile, NavigationKey, NavigationModifiers};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraversalAxis {
    Rows,
    Columns,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraversalDirection {
    Forward,
    Backward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageDirection {
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavigationIntent {
    Step(Direction),
    ExtendStep(Direction),
    DataEdge(Direction),
    Traverse {
        axis: TraversalAxis,
        direction: TraversalDirection,
    },
    Page(PageDirection),
    RowStart,
    RowEnd,
    SheetStart,
    UsedEnd,
    SelectUsedRange,
    ExtendMode,
    AddMode,
    Cancel,
}
