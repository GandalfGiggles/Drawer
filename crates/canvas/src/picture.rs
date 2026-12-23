//! What the graphics chip gets: tiles in all sizes, so that a drawing looks smooth from afar.

use rayon::prelude::*;

use crate::document::Document;
use crate::fast;
use crate::flat::on_paper;
use crate::tile::{TILE, TilePixels};

/// 128 pixels, 64, 32 and so on down to 1.
pub const LEVELS: usize = 8;

/// Graphics chips want rows that start every 256 bytes.
const LEAST_ROW: usize = 64;

/// Where a size starts in a patch, and how far apart its rows are. Both in pixels.
pub const fn level_place(level: usize) -> (usize, usize) {
    let mut start = 0;
    let mut above = 0;
    while above < level {
        start += row(above) * (TILE >> above);
        above += 1;
    }
    (start, row(level))
}

const fn row(level: usize) -> usize {
    if TILE >> level > LEAST_ROW { TILE >> level } else { LEAST_ROW }
}

/// A tile in all sizes, with the colours multiplied with alpha. Only so do they mix correctly
/// when the picture is made smaller.
pub struct Patch(Box<[u32]>);

impl Patch {
    /// In pixels, including the unused ends of the rows.
    pub const LENGTH: usize = level_place(LEVELS).0;

    pub fn empty() -> Self {
        Self(vec![0; Self::LENGTH].into())
    }

    pub fn new(pixels: &TilePixels) -> Self {
        let mut patch = Self::empty();
        patch.fill(pixels);
        patch
    }

    /// A tile that is everywhere like this pixel. Much quicker than looking at each one.
    pub fn plain(pixel: u32) -> Self {
        let mut one = [0];
        premultiply(&mut one, &[pixel]);
        Self(vec![one[0]; Self::LENGTH].into())
    }

    /// Pixels that are multiplied with alpha already.
    pub fn flat(pixels: &TilePixels) -> Self {
        Self::made_by(|to| to.copy_from_slice(pixels))
    }

    /// `make` writes the pixels, multiplied with alpha.
    pub(crate) fn made_by(make: impl FnOnce(&mut [u32])) -> Self {
        let mut patch = Self::empty();
        make(&mut patch.0[..TILE * TILE]);
        patch.make_smaller_ones();
        patch
    }

    pub fn fill(&mut self, pixels: &TilePixels) {
        premultiply(&mut self.0[..TILE * TILE], pixels);
        self.make_smaller_ones();
    }

    fn make_smaller_ones(&mut self) {
        for level in 1..LEVELS {
            let (above, above_row) = level_place(level - 1);
            let (start, row) = level_place(level);
            let (from, to) = self.0.split_at_mut(start);
            for y in 0..TILE >> level {
                let from = &from[above + 2 * y * above_row..];
                let to = &mut to[y * row..][..TILE >> level];
                halve(to, &from[..2 * to.len()], &from[above_row..][..2 * to.len()]);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn pixels(&self) -> &[u32] {
        &self.0[..TILE * TILE]
    }

    pub fn bytes(&self) -> &[u8] {
        bytemuck::cast_slice(&self.0)
    }

    fn row(&self, level: usize, y: usize) -> &[u32] {
        let (start, row) = level_place(level);
        &self.0[start + y * row..][..TILE >> level]
    }
}

/// Two of the four parts of a pixel, with room for calculating between them.
const PAIR: u32 = 0x00ff_00ff;

fast! {
    fn premultiply(to: &mut [u32], from: &[u32]) {
        for (to, &from) in to.iter_mut().zip(from) {
            let alpha = from >> 24;
            let times_alpha = |pair: u32| {
                let product = pair * alpha + 0x0080_0080;
                ((product + ((product >> 8) & PAIR)) >> 8) & PAIR
            };
            // 255 in place of alpha comes out as alpha.
            *to = times_alpha(from & PAIR) | times_alpha(((from >> 8) & 255) | 0x00ff_0000) << 8;
        }
    }
}

fast! {
    /// Each pixel becomes the average of four.
    fn halve(to: &mut [u32], top: &[u32], low: &[u32]) {
        let pairs = top.as_chunks::<2>().0.iter().zip(low.as_chunks::<2>().0);
        for (to, (top, low)) in to.iter_mut().zip(pairs) {
            let four = [top[0], top[1], low[0], low[1]];
            let average = |shift: u32| {
                let sum: u32 = four.iter().map(|pixel| (pixel >> shift) & PAIR).sum();
                ((sum + 0x0002_0002) >> 2) & PAIR
            };
            *to = average(0) | average(8) << 8;
        }
    }
}

/// The whole drawing, small: width, height and red, green, blue for each pixel.
pub fn preview(document: &Document, longest_side: u32) -> (u32, u32, Vec<u8>) {
    let level = (0..LEVELS as u32 - 1)
        .find(|level| document.width().max(document.height()) >> level <= longest_side)
        .unwrap_or(LEVELS as u32 - 1);
    let [width, height] = [document.width(), document.height()].map(|side| (side >> level).max(1));
    let mut picture = document.paper.repeat((width * height) as usize);
    let Some(tiles) = document.layers.first().map(|layer| &layer.tiles) else {
        return (width, height, picture);
    };
    let filled = |&index: &usize| document.layers.iter().any(|l| l.tiles.get(index).is_some());
    let small: Vec<_> = (0..tiles.len())
        .into_par_iter()
        .filter(filled)
        .map(|index| (index, Patch::flat(&on_paper(document, index))))
        .collect();
    let side = TILE >> level;
    for (index, patch) in small {
        let (column, row) = tiles.place(index);
        for y in 0..side.min((height as usize).saturating_sub(row * side)) {
            let start = ((row * side + y) * width as usize + column * side) * 3;
            let space = side.min((width as usize).saturating_sub(column * side));
            let pixels = picture[start..start + space * 3].as_chunks_mut::<3>().0;
            for (to, &pixel) in pixels.iter_mut().zip(patch.row(level as usize, y)) {
                let [r, g, b, _] = pixel.to_le_bytes();
                *to = [r, g, b];
            }
        }
    }
    (width, height, picture)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::{Tile, pixel, pixel_parts};

    #[test]
    fn every_size_fits_the_graphics_chip() {
        let mut end = 0;
        for level in 0..LEVELS {
            let (start, row) = level_place(level);
            assert_eq!(start, end);
            assert_eq!((start * 4 % 512, row * 4 % 256), (0, 0), "size {level}");
            end = start + row * (TILE >> level);
        }
        assert_eq!(end, Patch::LENGTH);
    }

    #[test]
    fn colors_are_multiplied_exactly() {
        let mut pixels = [0; TILE * TILE];
        for (i, value) in pixels.iter_mut().enumerate() {
            let color = (i % 256) as u8;
            *value = pixel([color, 255 - color, 77, (i / 64) as u8]);
        }
        let patch = Patch::new(&pixels);
        for (&from, &to) in pixels.iter().zip(&patch.0[..TILE * TILE]) {
            let [r, g, b, a] = pixel_parts(from);
            let times = |c: u8| ((f64::from(c) * f64::from(a)) / 255.0).round() as u8;
            assert_eq!(pixel_parts(to), [times(r), times(g), times(b), a]);
        }
    }

    #[test]
    fn a_plain_tile_is_like_any_other() {
        for color in [[200, 30, 40, 255], [200, 30, 40, 77], [0; 4]].map(pixel) {
            let (quick, slow) = (Patch::plain(color), Patch::new(&[color; TILE * TILE]));
            for level in 0..LEVELS {
                for y in 0..TILE >> level {
                    assert_eq!(quick.row(level, y), slow.row(level, y));
                }
            }
        }
    }

    #[test]
    fn smaller_sizes_are_averages() {
        let mut pixels = [pixel([0, 0, 0, 255]); TILE * TILE];
        pixels[..TILE * TILE / 2].fill(pixel([200, 100, 50, 255]));
        let patch = Patch::new(&pixels);
        assert_eq!(pixel_parts(patch.row(5, 0)[3]), [200, 100, 50, 255]);
        assert_eq!(pixel_parts(patch.row(5, 3)[3]), [0, 0, 0, 255]);
        assert_eq!(pixel_parts(patch.row(7, 0)[0]), [100, 50, 25, 255]);
    }

    #[test]
    fn a_preview_shows_paper_and_ink() {
        let mut document = Document::new(1000, 700).unwrap();
        document.paper = [10, 20, 30];
        let mut tile = Tile::empty();
        Tile::change(&mut tile).fill(pixel([255, 0, 0, 255]));
        document.layers[0].tiles.set(9, Some(tile)); // Second column, second row.
        let (width, height, picture) = preview(&document, 512);
        assert_eq!((width, height, picture.len()), (500, 350, 500 * 350 * 3));
        let at = |x: usize, y: usize| &picture[(y * 500 + x) * 3..][..3];
        assert_eq!(at(63, 64), [10, 20, 30]);
        assert_eq!(at(64, 64), [255, 0, 0]);
        assert_eq!(at(127, 127), [255, 0, 0]);
        assert_eq!(at(128, 127), [10, 20, 30]);
        // Wide or odd sizes reach over the edge of the last tiles.
        for (width, height) in [(1, 1), (129, 16384), (16384, 3)] {
            let mut document = Document::new(width, height).unwrap();
            let last = document.layers[0].tiles.len() - 1;
            document.layers[0].tiles.set(last, Some(Tile::empty()));
            let (width, height, picture) = preview(&document, 512);
            assert_eq!(picture.len(), (width * height * 3) as usize);
            assert!(width.max(height) <= 512);
        }
    }
}
