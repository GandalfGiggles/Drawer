//! `.drawer` files. Each one is an SQLite database, which stays whole even if the power fails
//! in the middle of a save.

use brush::Brush;
use canvas::View;

mod error;
mod export;
#[cfg(target_os = "macos")]
mod mac_picture;
mod moved;
mod open;
mod picture;
mod save;

pub use error::{OpenError, SaveError};
pub use export::{ExportAs, copy, export, png};
pub use open::{Opened, open};
pub use picture::{PICTURES, is_drawing, open_picture, read_picture};
pub use save::{Saved, save};

/// Written into every file. A file with a higher number comes from a newer Drawer.
/// Raise it only when older versions could no longer read the file correctly.
/// 2: layers can be hidden, see-through, locked, and blend in several ways.
/// 3: layers can be clipped, and be in folders. Only drawings that have some are saved like that, so
/// all others still open in an older Drawer.
const FORMAT: i32 = 3;
/// For drawings without clipped layers and folders.
const PLAIN_FORMAT: i32 = 2;
/// "Drwr". Tells a drawing from any other SQLite file.
const APPLICATION: i32 = 0x4472_7772;
/// What the names of files end with.
pub const EXTENSION: &str = "drawer";

/// How the user left everything, to carry on in the same way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Desk {
    pub view: Option<View>,
    /// The one to draw with. It never erases or smudges.
    pub brush: Brush,
    /// Which brush of the user it is, or 0. The brush itself is not in the file.
    pub own: u64,
}
