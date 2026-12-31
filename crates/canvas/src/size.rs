//! Another size for a drawing: cropping, scaling, turning, and putting a picture into it.

use std::ops::Range;
use std::sync::Arc;

use rayon::prelude::*;

use crate::document::{Document, SizeError};
use crate::lift::{Color, color};
use crate::tile::{TILE, Tile, Tiles};

/// What can be done with a whole drawing that leaves every pixel as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// By a quarter.
    Left,
    Right,
    /// Left becomes right.
    Over,
}

impl Document {
    /// Only this part: left, top, right and bottom. The last two are just outside. Nothing is
    /// selected afterwards.
    pub fn cropped(&self, [left, top, right, bottom]: [usize; 4]) -> Self {
        let (width, height) = (self.width() as usize, self.height() as usize);
        let (left, top) = (left.min(width - 1), top.min(height - 1));
        let (right, bottom) = (right.clamp(left + 1, width), bottom.clamp(top + 1, height));
        let size = [right - left, bottom - top];
        self.with_tiles(size, |tiles| {
            shifted(tiles, [width, height], size, [left as isize, top as isize])
        })
    }

    /// Everything bigger or smaller. Nothing is selected afterwards.
    pub fn resized(&self, width: u32, height: u32) -> Result<Self, SizeError> {
        Self::without_layers(width, height)?;
        let from = [self.width() as usize, self.height() as usize];
        let to = [width as usize, height as usize];
        let steps = [Steps::new(from[0], to[0]), Steps::new(from[1], to[1])];
        Ok(self.with_tiles(to, |tiles| scaled(tiles, to, &steps)))
    }

    /// All layers together. Nothing is selected afterwards.
    pub fn turned(&self, turn: Turn) -> Self {
        let [width, height] = self.size();
        let size = if turn == Turn::Over { [width, height] } else { [height, width] };
        self.with_tiles(size, |tiles| turned(tiles, [width, height], size, turn))
    }

    /// The lowest layer of another drawing becomes a new layer: with its middle at this place, or
    /// in the middle. If it is too big, it gets just as small as it has to. Nothing is selected
    /// afterwards, so that it can be moved as a whole.
    pub fn place(&mut self, picture: &Document, name: Option<String>, middle: Option<[f64; 2]>) {
        let [wide, high] = [self.width(), self.height()].map(f64::from);
        let [width, height] = [picture.width(), picture.height()].map(f64::from);
        let scale = (wide / width).min(high / height);
        let small = (scale < 1.0).then(|| {
            let side = |side: f64, most: f64| (side * scale).round().clamp(1.0, most) as u32;
            picture.resized(side(width, wide), side(height, high)).expect("smaller than this one")
        });
        let picture = small.as_ref().unwrap_or(picture);
        let (from, to) = (picture.size(), self.size());
        let start = [0, 1].map(|i| {
            let most = to[i] - from[i];
            let corner = middle.map_or(most / 2, |middle| {
                // All of it stays inside.
                (middle[i] - from[i] as f64 / 2.0).round().clamp(0.0, most as f64) as usize
            });
            -(corner as isize)
        });
        self.new_layer();
        let active = self.active;
        if let Some(name) = name {
            self.layers[active].info.name = name;
        }
        self.layers[active].tiles = shifted(&picture.layers[0].tiles, from, to, start);
        self.selection = None;
    }

    fn size(&self) -> [usize; 2] {
        [self.width() as usize, self.height() as usize]
    }

    fn with_tiles(&self, size: [usize; 2], change: impl Fn(&Tiles) -> Tiles) -> Self {
        let mut new = Self::without_layers(size[0] as u32, size[1] as u32).expect("a good size");
        (new.paper, new.active) = (self.paper, self.active);
        new.layers.clone_from(&self.layers);
        new.folders.clone_from(&self.folders);
        for layer in &mut new.layers {
            layer.tiles = change(&layer.tiles);
        }
        new
    }
}

/// Every tile of a new size. `make` gets its column and row.
fn all_tiles(size: [usize; 2], make: impl Fn(usize, usize) -> Option<Arc<Tile>> + Sync) -> Tiles {
    let mut tiles = Tiles::new(size[0], size[1]);
    let made: Vec<_> = (0..tiles.len())
        .into_par_iter()
        .map(|index| {
            let (column, row) = tiles.place(index);
            make(column, row)
        })
        .collect();
    for (index, tile) in made.into_iter().enumerate() {
        tiles.set(index, tile);
    }
    tiles
}

/// The same pixels at other places. `start` is the old place of the new upper left corner.
fn shifted(old: &Tiles, from: [usize; 2], to: [usize; 2], start: [isize; 2]) -> Tiles {
    all_tiles(to, |column, row| {
        // Which pixels of the new tile come from the old drawing.
        let part = |i: usize, tile: usize| -> Range<isize> {
            let corner = (tile * TILE) as isize;
            let least = corner.max(-start[i]);
            let most =
                (corner + TILE as isize).min(to[i] as isize).min(from[i] as isize - start[i]);
            least..most.max(least)
        };
        let (across, down) = (part(0, column), part(1, row));
        let whole = across.len() == TILE && down.len() == TILE;
        if whole && start.iter().all(|start| start.rem_euclid(TILE as isize) == 0) {
            let place = |start: isize, tile: usize| (start / TILE as isize) as usize + tile;
            // The same tile, so it costs no memory.
            return old.get(old.index(place(start[0], column), place(start[1], row))?).cloned();
        }
        let mut new = None;
        for y in down {
            let from_y = (y + start[1]) as usize;
            let mut x = across.start;
            while x < across.end {
                let from_x = (x + start[0]) as usize;
                let count = (TILE - from_x % TILE).min((across.end - x) as usize);
                let tile = old.index(from_x / TILE, from_y / TILE).and_then(|i| old.get(i));
                if let Some(tile) = tile {
                    let at = from_y % TILE * TILE + from_x % TILE;
                    let to = y as usize % TILE * TILE + x as usize % TILE;
                    let new = Arc::make_mut(new.get_or_insert_with(Tile::empty)).pixels_mut();
                    new[to..to + count].copy_from_slice(&tile.pixels()[at..at + count]);
                }
                x += count as isize;
            }
        }
        new.filter(|tile| !tile.is_empty())
    })
}

/// The same pixels, turned or flipped.
fn turned(old: &Tiles, from: [usize; 2], to: [usize; 2], turn: Turn) -> Tiles {
    // Where a new pixel comes from.
    let source = |x: usize, y: usize| match turn {
        Turn::Left => [from[0] - 1 - y, x],
        Turn::Right => [y, from[1] - 1 - x],
        Turn::Over => [from[0] - 1 - x, y],
    };
    let tile_of = |place: [usize; 2]| old.get(old.index(place[0], place[1])?);
    all_tiles(to, |column, row| {
        let along = |tile: usize, side: usize| tile * TILE..((tile + 1) * TILE).min(side);
        let (across, down) = (along(column, to[0]), along(row, to[1]));
        // It is made of four old tiles at most, and its corners are in all of them.
        let mut corners = [across.start, across.end - 1]
            .into_iter()
            .flat_map(|x| [source(x, down.start), source(x, down.end - 1)]);
        if corners.all(|place| tile_of(place.map(|v| v / TILE)).is_none()) {
            return None;
        }
        let mut new = Tile::empty();
        let pixels = Arc::make_mut(&mut new).pixels_mut();
        for y in down {
            // The pixels of a row come from a row or a column, so the tile seldom changes.
            let (mut place, mut tile) = ([usize::MAX; 2], None);
            for x in across.clone() {
                let from = source(x, y);
                if place != from.map(|v| v / TILE) {
                    place = from.map(|v| v / TILE);
                    tile = tile_of(place).map(|tile| tile.pixels());
                }
                if let Some(tile) = tile {
                    let [from_x, from_y] = from.map(|v| v % TILE);
                    pixels[y % TILE * TILE + x % TILE] = tile[from_y * TILE + from_x];
                }
            }
        }
        Some(new).filter(|tile| !tile.is_empty())
    })
}

/// For each new pixel along one direction: which old ones it is made of, and how much of each.
struct Steps {
    /// The first old pixel, and where its weights begin.
    steps: Vec<(usize, usize)>,
    weights: Vec<f32>,
}

impl Steps {
    /// Catmull-Rom. Smaller, it is as wide as what becomes one pixel, so fine lines stay whole.
    fn new(from: usize, to: usize) -> Self {
        let ratio = from as f64 / to as f64;
        let wide = ratio.max(1.0);
        let mut steps = Vec::with_capacity(to + 1);
        let mut weights = Vec::new();
        for i in 0..to {
            let middle = (i as f64 + 0.5) * ratio - 0.5;
            let (first, last) = ((middle - 2.0 * wide).ceil(), (middle + 2.0 * wide).floor());
            let inside = |place: f64| (place.max(0.0) as usize).min(from - 1);
            let (low, high) = (inside(first), inside(last));
            let begin = weights.len();
            steps.push((low, begin));
            weights.resize(begin + high - low + 1, 0.0);
            let mut sum = 0.0;
            for place in first as i64..=last as i64 {
                let weight = catmull_rom((place as f64 - middle) / wide) as f32;
                // The pixels at the edge go on outside.
                weights[begin + inside(place as f64) - low] += weight;
                sum += weight;
            }
            weights[begin..].iter_mut().for_each(|weight| *weight /= sum);
        }
        steps.push((0, weights.len()));
        Self { steps, weights }
    }

    fn get(&self, i: usize) -> (usize, &[f32]) {
        (self.steps[i].0, &self.weights[self.steps[i].1..self.steps[i + 1].1])
    }

    /// All old pixels that these new ones need.
    fn needs(&self, new: Range<usize>) -> Range<usize> {
        let (last, weights) = self.get(new.end - 1);
        self.get(new.start).0..last + weights.len()
    }
}

fn catmull_rom(x: f64) -> f64 {
    let x = x.abs();
    if x < 1.0 {
        (1.5 * x - 2.5) * x * x + 1.0
    } else if x < 2.0 {
        ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
    } else {
        0.0
    }
}

fn sum_up(colors: &[Color], weights: &[f32]) -> Color {
    let mut sum = [0.0; 4];
    for (color, weight) in colors.iter().zip(weights) {
        for (sum, part) in sum.iter_mut().zip(color) {
            *sum += part * weight;
        }
    }
    sum
}

fn scaled(old: &Tiles, size: [usize; 2], [across, down]: &[Steps; 2]) -> Tiles {
    all_tiles(size, |column, row| {
        let part = |tile: usize, side: usize| tile * TILE..((tile + 1) * TILE).min(side);
        let (new_x, new_y) = (part(column, size[0]), part(row, size[1]));
        let (old_x, old_y) = (across.needs(new_x.clone()), down.needs(new_y.clone()));
        let columns = old_x.start / TILE..old_x.end.div_ceil(TILE);
        let any = (old_y.start / TILE..old_y.end.div_ceil(TILE)).any(|row| {
            columns.clone().any(|c| old.index(c, row).is_some_and(|i| old.get(i).is_some()))
        });
        if !any {
            return None;
        }
        // First sideways, then upright.
        let mut line = vec![[0.0; 4]; old_x.len()];
        let mut lines = Vec::with_capacity(old_y.len() * TILE);
        for y in old_y.clone() {
            line.fill([0.0; 4]);
            for column in columns.clone() {
                let tile = old.index(column, y / TILE).and_then(|index| old.get(index));
                let Some(tile) = tile else { continue };
                let first = (column * TILE).max(old_x.start);
                let end = ((column + 1) * TILE).min(old_x.end);
                let pixels = &tile.pixels()[y % TILE * TILE..][first % TILE..];
                for (to, &pixel) in
                    line[first - old_x.start..end - old_x.start].iter_mut().zip(pixels)
                {
                    *to = color(pixel);
                }
            }
            for x in new_x.clone() {
                let (first, weights) = across.get(x);
                lines.push(sum_up(&line[first - old_x.start..], weights));
            }
            lines.resize(lines.len().next_multiple_of(TILE), [0.0; 4]);
        }
        let mut new = Tile::empty();
        let pixels = Arc::make_mut(&mut new).pixels_mut();
        let mut sums = [[0.0; 4]; TILE];
        for y in new_y {
            let (first, weights) = down.get(y);
            sums.fill([0.0; 4]);
            for (line, weight) in lines.chunks(TILE).skip(first - old_y.start).zip(weights) {
                for (sum, color) in sums.iter_mut().zip(line) {
                    for (sum, part) in sum.iter_mut().zip(color) {
                        *sum += part * weight;
                    }
                }
            }
            for (pixel, sum) in pixels[y % TILE * TILE..].iter_mut().zip(&sums) {
                *pixel = back(*sum);
            }
        }
        (!new.is_empty()).then_some(new)
    })
}

/// A pixel of a color that is multiplied with alpha. It can be a bit too bright or dark, because
/// this way of scaling makes edges a little stronger.
fn back([r, g, b, alpha]: Color) -> u32 {
    let round = |value: f32| (value * 255.0).round().clamp(0.0, 255.0) as u32;
    let whole = round(alpha);
    if whole == 0 {
        return 0;
    }
    round(r / alpha) | round(g / alpha) << 8 | round(b / alpha) << 16 | whole << 24
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::{pixel, pixel_parts};

    /// Another color at every place, and nothing in some of them.
    fn at(x: usize, y: usize) -> u32 {
        if (x / 40 + y / 30).is_multiple_of(5) {
            return 0;
        }
        pixel([(x * 3) as u8, (y * 5) as u8, (x + y) as u8, 1 + (x * y % 255) as u8])
    }

    fn painted(width: u32, height: u32, at: impl Fn(usize, usize) -> u32) -> Document {
        let mut document = Document::new(width, height).unwrap();
        let tiles = &mut document.layers[0].tiles;
        for index in 0..tiles.len() {
            let (column, row) = tiles.place(index);
            let mut tile = Tile::empty();
            for (i, pixel) in Tile::change(&mut tile).iter_mut().enumerate() {
                let (x, y) = (column * TILE + i % TILE, row * TILE + i / TILE);
                if x < width as usize && y < height as usize {
                    *pixel = at(x, y);
                }
            }
            tiles.set(index, Some(tile));
        }
        document
    }

    #[test]
    fn turning_keeps_every_pixel() {
        for [width, height] in [[700, 500], [256, 128], [129, 1], [1, 300], [128, 384]] {
            let mut document = painted(width, height, at);
            document.new_layer();
            document.selection = Some(crate::Mask::everything(width, height).into());
            let [w, h] = [width, height].map(|side| side as usize);
            for (turn, size) in [(Turn::Left, [h, w]), (Turn::Right, [h, w]), (Turn::Over, [w, h])]
            {
                let new = document.turned(turn);
                assert_eq!(new.size(), size);
                assert!(new.selection.is_none() && new.layers.len() == 2);
                let tiles = &new.layers[0].tiles;
                for y in 0..tiles.down() * TILE {
                    for x in 0..tiles.across() * TILE {
                        let wanted = if x >= size[0] || y >= size[1] {
                            0
                        } else {
                            match turn {
                                Turn::Left => at(w - 1 - y, x),
                                Turn::Right => at(y, h - 1 - x),
                                Turn::Over => at(w - 1 - x, y),
                            }
                        };
                        assert_eq!(tiles.pixel(x, y), wanted, "{turn:?} {size:?} {x} {y}");
                    }
                }
                // Nothing is kept where nothing is.
                assert_eq!(new.layers[1].tiles.filled().count(), 0);
                assert!(tiles.filled().all(|(_, tile)| !tile.is_empty()));
            }
            // What is at the upper left goes to the upper right with a turn to the right.
            let right = document.turned(Turn::Right);
            assert_eq!(right.layers[0].tiles.pixel(h - 1, 0), at(0, 0));
            let back = right.turned(Turn::Left);
            for index in 0..document.layers[0].tiles.len() {
                let [old, new] = [&document, &back].map(|document| {
                    let tile = document.layers[0].tiles.get(index);
                    tile.filter(|tile| !tile.is_empty()).map(|tile| tile.pixels())
                });
                assert!(old == new);
            }
        }
    }

    #[test]
    fn cropping_keeps_every_pixel() {
        let document = painted(700, 500, at);
        for part in [
            [0, 0, 700, 500],
            [0, 0, 300, 128],
            [128, 256, 700, 500],
            [128, 0, 384, 256],
            [37, 91, 680, 333],
            [699, 499, 700, 500],
            [5, 5, 9999, 9999],
        ] {
            let new = document.cropped(part);
            let [left, top, right, bottom] = part;
            let size = [right.min(700) - left, bottom.min(500) - top];
            assert_eq!([new.width() as usize, new.height() as usize], size);
            let tiles = &new.layers[0].tiles;
            for y in 0..tiles.down() * TILE {
                for x in 0..tiles.across() * TILE {
                    // Outside is nothing, or it would come back if the drawing gets bigger.
                    let inside = x < size[0] && y < size[1];
                    let wanted = if inside { at(left + x, top + y) } else { 0 };
                    assert_eq!(tiles.pixel(x, y), wanted, "{part:?} {x} {y}");
                }
            }
        }
        let same = document.cropped([128, 128, 700, 500]);
        assert!(Arc::ptr_eq(
            same.layers[0].tiles.get(0).unwrap(),
            document.layers[0].tiles.get(7).unwrap()
        ));
    }

    #[test]
    fn the_same_size_changes_nothing() {
        let document = painted(300, 200, at);
        let new = document.resized(300, 200).unwrap();
        for (x, y) in (0..300).flat_map(|x| (0..200).map(move |y| (x, y))) {
            let [old, new] = [&document, &new].map(|d| pixel_parts(d.layers[0].tiles.pixel(x, y)));
            assert_eq!(old[3], new[3]);
            // Hardly anything is seen of the others.
            if old[3] > 20 {
                assert!(old.iter().zip(new).all(|(a, b)| a.abs_diff(b) <= 1), "{old:?} {new:?}");
            }
        }
    }

    #[test]
    fn scaling_keeps_colors_and_places() {
        // One color everywhere stays exactly that color, up to the last pixel.
        let flat = painted(333, 257, |_, _| pixel([200, 40, 90, 255]));
        for (width, height) in [(1000, 800), (100, 90), (333, 20), (7, 3), (1, 1)] {
            let new = flat.resized(width, height).unwrap();
            assert_eq!([new.width(), new.height()], [width, height]);
            for (x, y) in [(0, 0), (width - 1, height - 1), (width / 2, height - 1)] {
                let pixel = new.layers[0].tiles.pixel(x as usize, y as usize);
                assert_eq!(pixel_parts(pixel), [200, 40, 90, 255], "{width} {height} {x} {y}");
            }
        }
        // A red half beside nothing: the edge is where it belongs, and never gets dark.
        let half = painted(400, 300, |x, _| if x < 200 { pixel([250, 0, 0, 255]) } else { 0 });
        for (width, edge) in [(1200, 600), (100, 50)] {
            let new = half.resized(width, 300).unwrap();
            let look = |x: usize| pixel_parts(new.layers[0].tiles.pixel(x, 150));
            assert_eq!((look(edge - 8), look(edge + 8)), ([250, 0, 0, 255], [0; 4]));
            assert!((edge - 8..edge + 8).map(look).all(|[r, .., a]| a == 0 || r == 250));
            let cover: u32 = (0..width as usize).map(|x| u32::from(look(x)[3])).sum();
            assert!(cover.abs_diff(edge as u32 * 255) < 400, "{cover}");
        }
        assert!(flat.resized(0, 5).is_err() && flat.resized(5, 99_999).is_err());
    }

    #[test]
    fn a_picture_gets_its_place() {
        let picture = painted(301, 201, |_, _| pixel([1, 2, 3, 255]));
        let mut document = Document::new(500, 401).unwrap();
        document.place(&picture, Some("Cat".to_owned()), None);
        assert_eq!((document.active, document.layers[1].info.name.as_str()), (1, "Cat"));
        let look = |document: &Document, x, y| document.layers[1].tiles.pixel(x, y) >> 24;
        assert_eq!([look(&document, 98, 200), look(&document, 99, 200)], [0, 255]);
        assert_eq!([look(&document, 399, 300), look(&document, 400, 300)], [255, 0]);
        // One that is too big fits exactly, and nothing of it is lost.
        let mut small = Document::new(100, 100).unwrap();
        small.place(&picture, None, None);
        assert_eq!([look(&small, 0, 50), look(&small, 99, 50)], [255, 255]);
        assert_eq!([look(&small, 50, 15), look(&small, 50, 18)], [0, 255]);
    }

    #[test]
    fn what_is_copied_comes_back_to_its_place() {
        let mut document = painted(700, 500, at);
        let corners = [[133.0, 90.0], [610.0, 90.0], [610.0, 401.0], [133.0, 401.0]];
        document.selection = Some(crate::Mask::polygon(700, 500, &corners).into());
        let copied = document.copied().unwrap();
        let Some((middle, _)) = copied.home else { panic!("it has a home") };
        document.place(&copied.picture, None, Some(middle));
        assert_eq!(document.layers[1].info.name, "Layer 2");
        for (x, y) in (0..700).flat_map(|x| (0..500).map(move |y| (x, y))) {
            let inside = (133..610).contains(&x) && (90..401).contains(&y);
            let wanted = if inside { at(x, y) } else { 0 };
            assert_eq!(document.layers[1].tiles.pixel(x, y), wanted, "{x} {y}");
        }
        // Everything of it stays in the drawing, wherever it should go.
        let picture = painted(100, 80, |_, _| pixel([1, 2, 3, 255]));
        for (middle, corner) in [
            ([-900.0, 9000.0], [0, 420]),
            ([690.0, 0.0], [600, 0]),
            ([200.4, 100.0], [150, 60]),
            ([f64::NAN; 2], [0, 0]),
        ] {
            let mut document = Document::new(700, 500).unwrap();
            document.place(&picture, None, Some(middle));
            let bounds = crate::Piece::lift(&document).unwrap().bounds();
            assert_eq!(bounds, [corner[0], corner[1], corner[0] + 100, corner[1] + 80]);
        }
    }
}
