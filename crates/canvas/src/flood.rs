//! Finds everything of the same color around a place, for filling and for selecting.

use crate::document::Document;
use crate::flat::{alone, new_pixels, on_paper};
use crate::mask::Mask;
use crate::tile::{TILE, pixel_parts};

/// What counts as the same color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Alike {
    /// 0 is exactly the same, 1 is everything.
    pub tolerance: f32,
    /// Looks at the whole picture. Otherwise only at the layer that is drawn on.
    pub all_layers: bool,
}

const OTHER: u8 = 0;
const ALIKE: u8 = 1;
const REACHED: u8 = 2;

/// `None` beside the drawing.
pub fn flood(document: &Document, [x, y]: [f64; 2], alike: Alike) -> Option<Mask> {
    let (width, height) = (document.width() as usize, document.height() as usize);
    if !((0.0..width as f64).contains(&x) && (0.0..height as f64).contains(&y)) {
        return None;
    }
    let (x, y) = (x as usize, y as usize);
    let across = width.div_ceil(TILE);
    // The selection is a wall.
    let selected = |x, y| document.selection.as_ref().is_none_or(|mask| mask.at(x, y) > 0);
    let look = |index: usize| {
        if alike.all_layers {
            // Empty and painted like the paper look the same.
            return on_paper(document, index);
        }
        let tile = document.active_layer().tiles.get(index);
        tile.map_or_else(|| new_pixels(0), |tile| alone(tile.pixels()))
    };
    let index = |x: usize, y: usize| y / TILE * across + x / TILE;
    let within = |x: usize, y: usize| y % TILE * TILE + x % TILE;
    let wanted = pixel_parts(look(index(x, y))[within(x, y)]);
    let most = (alike.tolerance.clamp(0.0, 1.0) * 255.0).round() as u8;

    let make = |at: usize| -> Box<[u8]> {
        let [left, top] = [at % across * TILE, at / across * TILE];
        let same = |(i, &pixel): (usize, &u32)| {
            let (x, y) = (left + i % TILE, top + i / TILE);
            let near = pixel_parts(pixel).iter().zip(&wanted).all(|(a, b)| a.abs_diff(*b) <= most);
            if near && x < width && y < height && selected(x, y) { ALIKE } else { OTHER }
        };
        look(at).iter().enumerate().map(same).collect()
    };
    if !selected(x, y) {
        return Some(Mask::nothing(document.width(), document.height()));
    }
    let tiles = vec![None; across * height.div_ceil(TILE)];
    let mut found = Found { across, tiles, make };
    let mut todo = vec![(x, y)];
    while let Some((x, y)) = todo.pop() {
        if *found.at(x, y) != ALIKE {
            continue;
        }
        // As far as it goes to both sides.
        let mut from = x;
        while from > 0 && *found.at(from - 1, y) == ALIKE {
            from -= 1;
        }
        let mut to = from;
        while to < width && *found.at(to, y) == ALIKE {
            *found.at(to, y) = REACHED;
            to += 1;
        }
        // Then a start for each piece in the rows above and below.
        for next in [y.checked_sub(1), Some(y + 1).filter(|&y| y < height)].into_iter().flatten() {
            let mut before = false;
            for x in from..to {
                let alike = *found.at(x, next) == ALIKE;
                if alike && !before {
                    todo.push((x, next));
                }
                before = alike;
            }
        }
    }
    let reached =
        |x, y| found.tiles[index(x, y)].as_ref().is_some_and(|tile| tile[within(x, y)] == REACHED);
    Some(Mask::from_pixels(document.width(), document.height(), reached))
}

/// Only the tiles that are reached are looked at.
struct Found<Make: Fn(usize) -> Box<[u8]>> {
    across: usize,
    tiles: Vec<Option<Box<[u8]>>>,
    make: Make,
}

impl<Make: Fn(usize) -> Box<[u8]>> Found<Make> {
    fn at(&mut self, x: usize, y: usize) -> &mut u8 {
        let index = y / TILE * self.across + x / TILE;
        let tile = self.tiles[index].get_or_insert_with(|| (self.make)(index));
        &mut tile[y % TILE * TILE + x % TILE]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::{Tile, pixel};

    fn dot(document: &mut Document, layer: usize, x: usize, y: usize, color: [u8; 4]) {
        let tiles = &mut document.layers[layer].tiles;
        let at = tiles.index(x / TILE, y / TILE).unwrap();
        let mut tile = tiles.set(at, None).unwrap_or_else(Tile::empty);
        Tile::change(&mut tile)[y % TILE * TILE + x % TILE] = pixel(color);
        tiles.set(at, Some(tile));
    }

    const ALL: Alike = Alike { tolerance: 0.1, all_layers: true };

    #[test]
    fn a_fill_stays_inside_of_lines() {
        let mut document = Document::new(300, 200).unwrap();
        document.add_layer(2, String::new());
        // A box of ink over the corner of four tiles, on the lower layer.
        for i in 100..=160 {
            for (x, y) in [(i, 100), (i, 160), (100, i), (160, i)] {
                dot(&mut document, 0, x, y, [0, 0, 0, 255]);
            }
        }
        document.active = 1;
        let inside = flood(&document, [130.0, 130.0], ALL).unwrap();
        assert_eq!(inside.bounds(), Some([101, 101, 160, 160]));
        assert!(inside.at(128, 128) == 255 && inside.at(101, 159) == 255);
        let outside = flood(&document, [5.0, 5.0], ALL).unwrap();
        assert_eq!(outside.bounds(), Some([0, 0, 300, 200]));
        assert_eq!((outside.at(130, 130), outside.at(299, 199)), (0, 255));
        // The upper layer alone is empty.
        let alone = Alike { all_layers: false, ..ALL };
        assert_eq!(flood(&document, [130.0, 130.0], alone).unwrap().at(5, 5), 255);
        assert!(flood(&document, [-1.0, 5.0], ALL).is_none());
        // A selection is a wall too.
        let corners = [[110.0, 110.0], [120.0, 110.0], [120.0, 120.0], [110.0, 120.0]];
        document.selection = Some(Mask::polygon(300, 200, &corners).into());
        let inside = flood(&document, [115.0, 115.0], ALL).unwrap();
        assert_eq!(inside.bounds(), Some([110, 110, 120, 120]));
        assert!(flood(&document, [130.0, 130.0], ALL).unwrap().is_empty());
    }

    #[test]
    fn tolerance_decides_what_is_alike() {
        let mut document = Document::new(100, 100).unwrap();
        for y in 0..100 {
            dot(&mut document, 0, 50, y, [200, 200, 200, 255]);
        }
        let right_side = |tolerance| {
            let alike = Alike { tolerance, all_layers: true };
            flood(&document, [10.0, 10.0], alike).unwrap().at(90, 10)
        };
        assert_eq!([right_side(0.1), right_side(0.3)], [0, 255]);
    }
}
