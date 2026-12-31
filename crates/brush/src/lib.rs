//! The brush engine: from the points of a hand to marks, and from marks to pixels.
//!
//! Marks are drawn on the processor. The trial in `trials/marks` compared that with the graphics
//! chip: up to 200 pixels both are as quick, and this way every computer gives the same pixels,
//! and undo and saving have them at hand.

mod build_up;
mod fill;
mod ink;
mod line;
mod own;
mod smudge;
mod stroke;
mod texture;

pub use fill::{clear, fill};
pub use own::{Grain, Recipe, Shape, Tip};
pub use stroke::{Brush, Kind, Stroke};
