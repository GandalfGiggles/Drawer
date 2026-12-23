//! The drawing itself: tiles, layers and undo. Knows nothing about windows or files.

mod document;
mod fast;
mod history;
mod pack;
mod picture;
mod tile;
mod view;

pub use document::{Document, Layer, MAX_SIDE, SizeError};
pub use history::{Change, History};
pub use pack::{BadTile, pack, unpack};
pub use picture::{LEVELS, Patch, level_place, preview};
pub use tile::{TILE, Tile, TilePixels, Tiles, pixel, pixel_parts};
pub use view::View;
