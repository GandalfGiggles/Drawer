//! The drawing itself: tiles, layers and undo. Knows nothing about windows or files.

mod adjust;
mod bend;
mod copied;
mod document;
mod edge;
mod fast;
mod flat;
mod flood;
mod folder;
mod history;
mod lift;
mod mask;
mod pack;
mod picture;
mod several;
mod size;
mod tile;
mod view;

pub use adjust::{Adjust, Recolor, adjust};
pub use bend::{Bend, GUESSES, Unbend};
pub use copied::Copied;
pub use document::{Document, Layer, LayerInfo, MAX_SIDE, SizeError};
pub use edge::Edge;
pub use flat::{Above, Around, Blend, on_paper, see_through};
pub use flood::{Alike, flood};
pub use folder::Folder;
pub use history::{Change, History, look_changes};
pub use lift::{Piece, Placement};
pub use mask::{Cover, Join, Mask};
pub use pack::{BadTile, pack, unpack};
pub use picture::{LEVELS, Patch, preview};
pub use several::Load;
pub use size::Turn;
pub use tile::{TILE, Tile, TilePixels, Tiles, pixel, pixel_parts};
pub use view::View;
