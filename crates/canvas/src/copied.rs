//! A part of a drawing that is copied.

use rayon::prelude::*;

use crate::document::Document;
use crate::flat::on_paper;
use crate::lift::Piece;
use crate::mask::Cover;
use crate::tile::Tile;

/// Something that can be pasted: a part of a drawing, or a picture of another program.
#[derive(Clone)]
pub struct Copied {
    /// It has one layer, and is just as big as what is on it.
    pub picture: Document,
    /// Where its middle was, and how big that drawing was. Other programs don't say.
    pub home: Option<([f64; 2], [u32; 2])>,
}

impl Document {
    /// What is selected on the active layer, or all of it. `None` if there is nothing.
    pub fn copied(&self) -> Option<Copied> {
        let piece = Piece::lift(self)?;
        let mut whole = self.empty_copy();
        whole.add_layer(1, String::new()).tiles = piece.tiles().clone();
        let [left, top, ..] = piece.bounds();
        let picture = whole.cropped(piece.bounds());
        // Something could be beside the drawing, where nobody sees it.
        picture.layers[0].tiles.filled().next()?;
        let half = [picture.width(), picture.height()].map(|side| f64::from(side) / 2.0);
        let middle = [left as f64 + half[0], top as f64 + half[1]];
        Some(Copied { picture, home: Some((middle, [self.width(), self.height()])) })
    }

    /// The same with everything that is seen: all layers, and the paper.
    pub fn copied_as_seen(&self) -> Option<Copied> {
        let mut flat = self.empty_copy();
        flat.selection.clone_from(&self.selection);
        let layer = flat.add_layer(1, String::new());
        let wanted = |index| {
            let selection = self.selection.as_ref();
            selection.is_none_or(|mask| !matches!(mask.tile(index), Cover::Nothing))
        };
        let tiles: Vec<_> = (0..layer.tiles.len())
            .into_par_iter()
            .map(|index| wanted(index).then(|| Tile::from_pixels(&on_paper(self, index))))
            .collect();
        for (index, tile) in tiles.into_iter().enumerate() {
            layer.tiles.set(index, tile);
        }
        flat.copied()
    }

    /// Just as big, but without layers.
    fn empty_copy(&self) -> Self {
        Self::without_layers(self.width(), self.height()).expect("a size that is there already")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mask::Mask;
    use crate::tile::{TILE, TilePixels, pixel, pixel_parts};

    const RED: [u8; 4] = [255, 0, 0, 255];

    /// A box of one color on the active layer. The last two places are just outside.
    fn paint(document: &mut Document, [left, top, right, bottom]: [usize; 4], color: [u8; 4]) {
        let active = document.active;
        let tiles = &mut document.layers[active].tiles;
        for index in 0..tiles.len() {
            let (column, row) = tiles.place(index);
            let old = tiles.get(index);
            let mut pixels: TilePixels = old.map_or([0; TILE * TILE], |tile| *tile.pixels());
            for (i, pixel_there) in pixels.iter_mut().enumerate() {
                let (x, y) = (column * TILE + i % TILE, row * TILE + i / TILE);
                if (left..right).contains(&x) && (top..bottom).contains(&y) {
                    *pixel_there = pixel(color);
                }
            }
            let tile = Some(Tile::from_pixels(&pixels)).filter(|tile| !tile.is_empty());
            tiles.set(index, tile);
        }
    }

    fn select([left, top, right, bottom]: [f64; 4], document: &mut Document) {
        let corners = [[left, top], [right, top], [right, bottom], [left, bottom]];
        let mask = Mask::polygon(document.width(), document.height(), &corners);
        document.selection = Some(mask.into());
    }

    fn look(copied: &Copied, x: usize, y: usize) -> [u8; 4] {
        pixel_parts(copied.picture.layers[0].tiles.pixel(x, y))
    }

    #[test]
    fn a_part_is_copied_with_its_place() {
        let mut document = Document::new(400, 300).unwrap();
        assert!(document.copied().is_none());
        paint(&mut document, [150, 100, 251, 140], RED);
        document.new_layer();
        assert!(document.copied().is_none());
        document.active = 0;

        // Without a selection it is all of the layer.
        let all = document.copied().unwrap();
        assert_eq!([all.picture.width(), all.picture.height()], [101, 40]);
        assert_eq!(all.home, Some(([200.5, 120.0], [400, 300])));
        assert_eq!([look(&all, 0, 0), look(&all, 100, 39)], [RED; 2]);

        // Only as big as what is on it, even if more is selected.
        select([170.0, 50.0, 190.0, 300.0], &mut document);
        let part = document.copied().unwrap();
        assert_eq!([part.picture.width(), part.picture.height()], [20, 40]);
        assert_eq!(part.home, Some(([180.0, 120.0], [400, 300])));
        assert!(part.picture.selection.is_none());

        select([0.0, 0.0, 20.0, 20.0], &mut document);
        assert!(document.copied().is_none());
    }

    #[test]
    fn everything_that_is_seen_is_copied_with_the_paper() {
        let mut document = Document::new(400, 300).unwrap();
        document.paper = [10, 20, 30];
        paint(&mut document, [0, 0, 100, 300], RED);
        document.new_layer();
        paint(&mut document, [0, 0, 400, 50], [0, 0, 255, 255]);
        let all = document.copied_as_seen().unwrap();
        assert_eq!([all.picture.width(), all.picture.height()], [400, 300]);
        assert_eq!(look(&all, 5, 5), [0, 0, 255, 255]);
        assert_eq!(look(&all, 5, 200), RED);
        assert_eq!(look(&all, 399, 299), [10, 20, 30, 255]);

        select([90.0, 40.0, 110.0, 60.0], &mut document);
        let part = document.copied_as_seen().unwrap();
        assert_eq!([part.picture.width(), part.picture.height()], [20, 20]);
        assert_eq!(part.home, Some(([100.0, 50.0], [400, 300])));
        assert_eq!(look(&part, 0, 15), RED);
        assert_eq!(look(&part, 15, 15), [10, 20, 30, 255]);
        // Nothing else has changed.
        assert_eq!((document.layers.len(), document.active), (2, 1));
    }
}
