//! A canvas is cut into square tiles, so that a line only touches the few tiles under it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Pixels along one side of a tile.
pub const TILE: usize = 128;

/// A pixel is one number: red, green, blue and alpha, from the lowest byte up. The colour is
/// not multiplied with alpha, as in Photoshop, so that nothing gets lost.
pub type TilePixels = [u32; TILE * TILE];

pub fn pixel([r, g, b, a]: [u8; 4]) -> u32 {
    u32::from_le_bytes([r, g, b, a])
}

pub fn pixel_parts(pixel: u32) -> [u8; 4] {
    pixel.to_le_bytes()
}

#[derive(Clone)]
pub struct Tile {
    /// Every content ever made gets its own number. Two tiles with the same one are the same,
    /// which tells a save what has changed.
    stamp: u64,
    pixels: TilePixels,
}

impl Tile {
    pub fn empty() -> Arc<Self> {
        Self::from_pixels(&[0; TILE * TILE])
    }

    pub fn from_pixels(pixels: &TilePixels) -> Arc<Self> {
        // In place, because so much doesn't fit well on the stack.
        let mut tile = Arc::new_uninit();
        let space: &mut std::mem::MaybeUninit<Self> = Arc::get_mut(&mut tile).unwrap();
        space.write(Self { stamp: new_stamp(), pixels: *pixels });
        // SAFETY: it was just written.
        unsafe { tile.assume_init() }
    }

    pub(crate) fn with_stamp(pixels: &TilePixels, stamp: u64) -> Arc<Self> {
        let mut tile = Self::from_pixels(pixels);
        Arc::make_mut(&mut tile).stamp = stamp;
        tile
    }

    pub fn stamp(&self) -> u64 {
        self.stamp
    }

    pub fn pixels(&self) -> &TilePixels {
        &self.pixels
    }

    /// To change the pixels. Whoever else has this tile, such as a save that is running, keeps
    /// the old ones.
    pub fn change(tile: &mut Arc<Self>) -> &mut TilePixels {
        let tile = Arc::make_mut(tile);
        tile.stamp = new_stamp();
        &mut tile.pixels
    }

    /// While a new one is made that nobody has seen. Its stamp stays.
    pub(crate) fn pixels_mut(&mut self) -> &mut TilePixels {
        &mut self.pixels
    }

    pub fn is_empty(&self) -> bool {
        self.pixels.iter().all(|&pixel| pixel == 0)
    }
}

fn new_stamp() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The tiles of one layer, row by row. `None` is a tile without anything on it.
///
/// A copy is quick and shares the pixels. That is how a save gets hold of a drawing while the
/// drawing goes on.
#[derive(Clone)]
pub struct Tiles {
    across: usize,
    down: usize,
    tiles: Vec<Option<Arc<Tile>>>,
}

impl Tiles {
    /// Enough for so many pixels.
    pub fn new(width: usize, height: usize) -> Self {
        let (across, down) = (width.div_ceil(TILE), height.div_ceil(TILE));
        Self { across, down, tiles: vec![None; across * down] }
    }

    pub fn across(&self) -> usize {
        self.across
    }

    pub fn down(&self) -> usize {
        self.down
    }

    /// The column and the row of a tile.
    pub fn place(&self, index: usize) -> (usize, usize) {
        (index % self.across, index / self.across)
    }

    pub fn index(&self, column: usize, row: usize) -> Option<usize> {
        (column < self.across && row < self.down).then(|| row * self.across + column)
    }

    pub fn len(&self) -> usize {
        self.tiles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.iter().all(Option::is_none)
    }

    pub fn get(&self, index: usize) -> Option<&Arc<Tile>> {
        self.tiles[index].as_ref()
    }

    /// Puts a tile in, and gives back what was there.
    pub fn set(&mut self, index: usize, tile: Option<Arc<Tile>>) -> Option<Arc<Tile>> {
        std::mem::replace(&mut self.tiles[index], tile)
    }

    /// The tiles that have something on them.
    pub fn filled(&self) -> impl Iterator<Item = (usize, &Arc<Tile>)> {
        self.tiles.iter().enumerate().filter_map(|(i, tile)| Some((i, tile.as_ref()?)))
    }

    pub fn pixel(&self, x: usize, y: usize) -> u32 {
        let tile = self.index(x / TILE, y / TILE).and_then(|index| self.get(index));
        tile.map_or(0, |tile| tile.pixels[y % TILE * TILE + x % TILE])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_keeps_the_old_pixels() {
        let mut tiles = Tiles::new(300, 200);
        assert_eq!((tiles.across(), tiles.down()), (3, 2));
        tiles.set(4, Some(Tile::empty()));
        let copy = tiles.clone();
        let mut tile = tiles.set(4, None).unwrap();
        Tile::change(&mut tile)[0] = pixel([1, 2, 3, 255]);
        tiles.set(4, Some(tile));
        assert_eq!(pixel_parts(tiles.pixel(128, 128)), [1, 2, 3, 255]);
        assert_eq!(copy.pixel(128, 128), 0);
        assert_ne!(tiles.get(4).unwrap().stamp(), copy.get(4).unwrap().stamp());
    }

    #[test]
    fn outside_there_is_nothing() {
        let tiles = Tiles::new(300, 200);
        assert_eq!(tiles.pixel(5000, 5000), 0);
        assert_eq!(tiles.index(3, 0), None);
    }
}
