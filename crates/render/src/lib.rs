//! Everything between a finished picture and the glass of the screen: the graphics chip, the
//! frame rate and the speed meter.

mod meter;
mod screen;

pub use meter::{FrameMeter, FrameStats, Summary, summarize};
pub use screen::{Frame, FrameRate, Screen, ScreenError};
