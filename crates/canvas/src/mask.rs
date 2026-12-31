//! Which pixels are meant: a selection, or what a fill reached.

use std::sync::Arc;

use rayon::prelude::*;

use crate::tile::{TILE, Tiles, pixel_parts};

const FULL: u8 = 255;

/// The part of a mask over one tile.
#[derive(Clone, Debug, PartialEq)]
pub enum Cover {
    Nothing,
    Full,
    /// For each pixel from 0 to 255.
    Part(Arc<[u8]>),
}

impl Cover {
    pub fn at(&self, pixel: usize) -> u8 {
        match self {
            Self::Nothing => 0,
            Self::Full => FULL,
            Self::Part(pixels) => pixels[pixel],
        }
    }

    fn new(pixels: Vec<u8>) -> Self {
        match pixels[0] {
            0 if pixels.iter().all(|&pixel| pixel == 0) => Self::Nothing,
            FULL if pixels.iter().all(|&pixel| pixel == FULL) => Self::Full,
            _ => Self::Part(pixels.into()),
        }
    }
}

/// How a new selection goes together with the one that was there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    Replace,
    Add,
    Remove,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mask {
    width: usize,
    height: usize,
    tiles: Vec<Cover>,
}

impl Mask {
    pub fn everything(width: u32, height: u32) -> Self {
        let [width, height] = [width, height].map(|side| side as usize);
        let count = width.div_ceil(TILE) * height.div_ceil(TILE);
        Self { width, height, tiles: vec![Cover::Full; count] }
    }

    pub fn nothing(width: u32, height: u32) -> Self {
        let mut mask = Self::everything(width, height);
        mask.tiles.fill(Cover::Nothing);
        mask
    }

    /// What is on a layer, as strongly as it is painted there.
    pub fn painted(width: u32, height: u32, tiles: &Tiles) -> Self {
        let mut mask = Self::nothing(width, height);
        mask.tiles.par_iter_mut().enumerate().for_each(|(index, cover)| {
            if let Some(tile) = tiles.get(index) {
                let strong = tile.pixels().iter().map(|&pixel| pixel_parts(pixel)[3]);
                *cover = Cover::new(strong.collect());
            }
        });
        mask
    }

    /// `row` gets the number of a row, and writes what is covered in it.
    fn from_rows(
        width: u32,
        height: u32,
        rows: std::ops::Range<usize>,
        mut row: impl FnMut(usize, &mut [u8]),
    ) -> Self {
        let mut mask = Self::nothing(width, height);
        let across = mask.across();
        // One row of tiles at a time, so that a huge drawing needs little memory.
        for down in rows.start / TILE..rows.end.div_ceil(TILE) {
            let mut band = vec![0; across * TILE * TILE];
            for y in rows.start.max(down * TILE)..rows.end.min((down + 1) * TILE) {
                row(y, &mut band[(y - down * TILE) * across * TILE..][..across * TILE]);
            }
            for column in 0..across {
                let part = (0..TILE)
                    .flat_map(|y| &band[y * across * TILE + column * TILE..][..TILE])
                    .copied();
                mask.tiles[down * across + column] = Cover::new(part.collect());
            }
        }
        mask
    }

    /// Everything inside of a line around it, in pixels of the drawing. The edge is soft by one
    /// pixel.
    pub fn polygon(width: u32, height: u32, corners: &[[f64; 2]]) -> Self {
        /// Each row of pixels is looked at so many times.
        const FINE: usize = 4;
        let top = corners.iter().map(|corner| corner[1]).fold(f64::MAX, f64::min);
        let bottom = corners.iter().map(|corner| corner[1]).fold(f64::MIN, f64::max);
        let rows = top.floor().clamp(0.0, height.into()) as usize
            ..bottom.ceil().clamp(0.0, height.into()) as usize;
        if corners.len() < 3 || rows.is_empty() {
            return Self::nothing(width, height);
        }
        // Where the line crosses the middle of each fine row, and whether it goes down there.
        let mut crossings: Vec<Vec<(f64, i32)>> = vec![Vec::new(); rows.len() * FINE];
        for (i, &from) in corners.iter().enumerate() {
            let to = corners[(i + 1) % corners.len()];
            let (high, low, down) = if from[1] < to[1] { (from, to, 1) } else { (to, from, -1) };
            let fine = |y: f64| {
                let row = ((y - rows.start as f64) * FINE as f64 - 0.5).ceil();
                row.clamp(0.0, crossings.len() as f64) as usize
            };
            let (first, end) = (fine(high[1]), fine(low[1]));
            for (row, crossings) in (first..end).zip(&mut crossings[first..end]) {
                let y = rows.start as f64 + (row as f64 + 0.5) / FINE as f64;
                let x = high[0] + (low[0] - high[0]) * (y - high[1]) / (low[1] - high[1]);
                crossings.push((x, down));
            }
        }
        let most = f64::from(width);
        let mut sums = vec![0.0f32; width as usize];
        Self::from_rows(width, height, rows.clone(), |y, row| {
            sums.fill(0.0);
            for crossings in &mut crossings[(y - rows.start) * FINE..][..FINE] {
                crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut around = 0;
                for two in crossings.windows(2) {
                    around += two[0].1;
                    if around != 0 {
                        let [from, to] = [two[0].0, two[1].0].map(|x| x.clamp(0.0, most));
                        add_span(&mut sums, from, to);
                    }
                }
            }
            for (to, sum) in row.iter_mut().zip(&sums) {
                *to = (sum * (255.0 / FINE as f32)).round().min(255.0) as u8;
            }
        })
    }

    /// Everything that a round brush touches on its way along these places. The edge is soft by one
    /// pixel.
    pub fn swept(width: u32, height: u32, places: &[[f64; 2]], radius: f64) -> Self {
        let radius = radius.max(0.5);
        // Places that are closer together than anybody can see only cost time.
        let mut path: Vec<[f64; 2]> = Vec::with_capacity(places.len());
        for (i, &place) in places.iter().enumerate() {
            let near = path
                .last()
                .is_some_and(|last| (place[0] - last[0]).hypot(place[1] - last[1]) < radius / 16.0);
            if !near || i + 1 == places.len() {
                path.push(place);
            }
        }
        let Some(&end) = path.last() else { return Self::nothing(width, height) };
        path.push(end);
        let far = radius + 1.0;
        let side = |low: f64, high: f64, most: u32| {
            let [low, high] = [(low - far).floor(), (high + far).ceil()]
                .map(|v| v.clamp(0.0, most.into()) as usize);
            low..high
        };
        let pieces: Vec<_> = path
            .windows(2)
            .map(|two| {
                let [from, to] = [two[0], two[1]];
                let across = side(from[0].min(to[0]), from[0].max(to[0]), width);
                let down = side(from[1].min(to[1]), from[1].max(to[1]), height);
                (from, to, across, down)
            })
            .collect();
        let first = pieces.iter().map(|piece| piece.3.start).min().unwrap_or(0);
        let end = pieces.iter().map(|piece| piece.3.end).max().unwrap_or(0).max(first);
        Self::from_rows(width, height, first..end, |y, row| {
            let down = y as f64 + 0.5;
            for (from, to, across, _) in pieces.iter().filter(|piece| piece.3.contains(&y)) {
                let way = [to[0] - from[0], to[1] - from[1]];
                let long = way[0] * way[0] + way[1] * way[1];
                let up = down - from[1];
                for (x, cover) in across.clone().zip(&mut row[across.clone()]) {
                    if *cover == FULL {
                        continue;
                    }
                    let aside = x as f64 + 0.5 - from[0];
                    let part = if long > 0.0 {
                        ((aside * way[0] + up * way[1]) / long).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let away = (aside - way[0] * part).hypot(up - way[1] * part);
                    let here = ((radius + 0.5 - away).clamp(0.0, 1.0) * 255.0).round() as u8;
                    *cover = here.max(*cover);
                }
            }
        })
    }

    /// `cover` says for every pixel in these rows how much it belongs to the mask.
    pub(crate) fn from_covers(
        width: u32,
        height: u32,
        rows: std::ops::Range<usize>,
        cover: impl Fn(usize, usize) -> u8,
    ) -> Self {
        Self::from_rows(width, height, rows, |y, row| {
            for (x, to) in row[..width as usize].iter_mut().enumerate() {
                *to = cover(x, y);
            }
        })
    }

    /// `inside` says for every pixel whether it belongs to the mask. It is asked row by row.
    pub fn from_pixels(width: u32, height: u32, inside: impl Fn(usize, usize) -> bool) -> Self {
        let all = 0..height as usize;
        Self::from_covers(width, height, all, |x, y| if inside(x, y) { FULL } else { 0 })
    }

    pub fn across(&self) -> usize {
        self.width.div_ceil(TILE)
    }

    pub(crate) fn size(&self) -> [usize; 2] {
        [self.width, self.height]
    }

    /// Puts another tile there and returns the old one.
    pub(crate) fn exchange(&mut self, index: usize, cover: Cover) -> Cover {
        std::mem::replace(&mut self.tiles[index], cover)
    }

    pub(crate) fn tiles(&self) -> &[Cover] {
        &self.tiles
    }

    /// The tiles have the same numbers as those of the drawing.
    pub fn tile(&self, index: usize) -> &Cover {
        &self.tiles[index]
    }

    pub fn at(&self, x: usize, y: usize) -> u8 {
        if x >= self.width || y >= self.height {
            return 0;
        }
        self.tiles[y / TILE * self.across() + x / TILE].at(y % TILE * TILE + x % TILE)
    }

    pub fn is_empty(&self) -> bool {
        self.bounds().is_none()
    }

    /// Whether a line around it can be seen. It is where half of a pixel is covered.
    pub fn has_outline(&self) -> bool {
        let half = |pixel: u8| if pixel > FULL / 2 { FULL } else { 0 };
        !self.with(self, |pixel, _| half(pixel)).is_empty()
    }

    /// Left, top, right and bottom of what is covered. The last two are just outside.
    pub fn bounds(&self) -> Option<[usize; 4]> {
        let mut bounds: Option<[usize; 4]> = None;
        for (index, cover) in self.tiles.iter().enumerate() {
            let [left, top] = [index % self.across() * TILE, index / self.across() * TILE];
            let [mut l, mut t, mut r, mut b] = [TILE, TILE, 0, 0];
            match cover {
                Cover::Nothing => continue,
                Cover::Full => [l, t, r, b] = [0, 0, TILE, TILE],
                Cover::Part(pixels) => {
                    // The last tiles are partly beside the drawing.
                    let [wide, high] = [self.width - left, self.height - top];
                    for (i, _) in pixels.iter().enumerate().filter(|(_, pixel)| **pixel != 0) {
                        let (x, y) = (i % TILE, i / TILE);
                        if x < wide && y < high {
                            (l, t, r, b) = (l.min(x), t.min(y), r.max(x + 1), b.max(y + 1));
                        }
                    }
                }
            }
            let [r, b] = [(left + r).min(self.width), (top + b).min(self.height)];
            let part = [left + l, top + t, r, b];
            // Beyond the edge of the drawing is nothing.
            if part[0] < r && part[1] < b {
                bounds = Some(bounds.map_or(part, |old| {
                    [old[0].min(part[0]), old[1].min(part[1]), old[2].max(r), old[3].max(b)]
                }));
            }
        }
        bounds
    }

    fn with(&self, other: &Self, one: impl Fn(u8, u8) -> u8) -> Self {
        let tiles = self.tiles.iter().zip(&other.tiles).map(|(a, b)| {
            match (a, b) {
                (Cover::Part(_), _) | (_, Cover::Part(_)) => {
                    Cover::new((0..TILE * TILE).map(|i| one(a.at(i), b.at(i))).collect())
                }
                // Both are the same everywhere.
                _ => match one(a.at(0), b.at(0)) {
                    0 => Cover::Nothing,
                    _ => Cover::Full,
                },
            }
        });
        Self { tiles: tiles.collect(), ..*self }
    }

    pub fn joined(old: Option<&Self>, new: Self, join: Join) -> Self {
        match (old, join) {
            (Some(old), Join::Add) => old.with(&new, u8::max),
            (Some(old), Join::Remove) => old.with(&new, |old, new| old.min(FULL - new)),
            (None, Join::Remove) => new.with(&new, |_, _| 0),
            _ => new,
        }
    }

    /// Only what is in both.
    pub fn within(&self, other: &Self) -> Self {
        self.with(other, |a, b| (u32::from(a) * u32::from(b)).div_ceil(255) as u8)
    }

    pub fn inverted(&self) -> Self {
        self.with(self, |old, _| FULL - old)
    }

    /// Bigger by so many pixels to every side.
    pub fn grown(&self, by: usize) -> Self {
        let Some([left, top, right, bottom]) = self.bounds() else { return self.clone() };
        if by == 0 {
            return self.clone();
        }
        let [left, top] = [left, top].map(|side| side.saturating_sub(by));
        let (right, bottom) = ((right + by).min(self.width), (bottom + by).min(self.height));
        let (wide, high) = (right - left, bottom - top);
        // First to the sides, then up and down.
        let mut sideways = vec![0u8; wide * high];
        for y in 0..high {
            let row = &mut sideways[y * wide..][..wide];
            let old: Vec<u8> = (0..wide).map(|x| self.at(left + x, top + y)).collect();
            for (x, to) in row.iter_mut().enumerate() {
                let near = &old[x.saturating_sub(by)..(x + by + 1).min(wide)];
                *to = near.iter().copied().max().unwrap_or(0);
            }
        }
        let [width, height] = [self.width, self.height].map(|side| side as u32);
        Self::from_rows(width, height, top..bottom, |y, row| {
            let y = y - top;
            for near in y.saturating_sub(by)..(y + by + 1).min(high) {
                let near = &sideways[near * wide..][..wide];
                for (to, near) in row[left..right].iter_mut().zip(near) {
                    *to = (*to).max(*near);
                }
            }
        })
    }

    /// For the graphics chip: a picture with a byte for each pixel, made smaller by a power of
    /// two if a side is longer than `most`. Returns width, height and how often it was halved.
    pub fn picture(&self, most: usize) -> (u32, u32, u32, Vec<u8>) {
        let halved = (0..).find(|n| self.width.max(self.height) >> n <= most).unwrap_or(0);
        let (step, half) = (1 << halved, (1 << halved) / 2);
        let [width, height] = [self.width, self.height].map(|side| side.div_ceil(step));
        let mut picture = vec![0; width * height];
        picture.par_chunks_mut(width).enumerate().for_each(|(y, row)| {
            let y = (y * step + half).min(self.height - 1);
            for (x, to) in row.iter_mut().enumerate() {
                *to = self.at((x * step + half).min(self.width - 1), y);
            }
        });
        (width as u32, height as u32, halved, picture)
    }
}

/// Covers a row from one place to another, with parts of pixels at the ends.
fn add_span(row: &mut [f32], from: f64, to: f64) {
    if to <= from {
        return;
    }
    let (first, last) = (from as usize, (to.ceil() as usize).min(row.len()));
    for (x, sum) in row.iter_mut().enumerate().take(last).skip(first) {
        *sum += (to.min(x as f64 + 1.0) - from.max(x as f64)) as f32;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square([left, top, right, bottom]: [f64; 4]) -> Mask {
        let corners = [[left, top], [right, top], [right, bottom], [left, bottom]];
        Mask::polygon(300, 200, &corners)
    }

    fn area(mask: &Mask) -> f64 {
        let pixels = (0..200).flat_map(|y| (0..300).map(move |x| (x, y)));
        pixels.map(|(x, y)| f64::from(mask.at(x, y)) / 255.0).sum()
    }

    #[test]
    fn a_swept_mask_is_a_line_with_round_ends() {
        let mask = Mask::swept(600, 400, &[[100.0, 200.0], [101.0, 200.0], [400.0, 200.0]], 50.0);
        let inside = [[100, 200], [55, 200], [250, 155], [250, 245], [445, 200]];
        assert!(inside.iter().all(|&[x, y]| mask.at(x, y) == 255));
        // The corners of its box, and what is beside it.
        let outside = [[60, 160], [440, 240], [250, 145], [250, 255], [40, 200]];
        assert!(outside.iter().all(|&[x, y]| mask.at(x, y) == 0));
        // A single touch is a circle, also where the drawing ends.
        let dot = Mask::swept(600, 400, &[[0.0, 0.0]], 20.0);
        assert!(dot.at(5, 5) == 255 && dot.at(18, 18) == 0);
        assert!(Mask::swept(600, 400, &[], 20.0).is_empty());
        assert!(Mask::swept(600, 400, &[[-500.0, -500.0]], 20.0).is_empty());
    }

    #[test]
    fn squares_are_exact() {
        let mask = square([10.0, 20.0, 150.0, 140.0]);
        assert_eq!(mask.bounds(), Some([10, 20, 150, 140]));
        assert_eq!(area(&mask), 140.0 * 120.0);
        assert_eq!([mask.at(10, 20), mask.at(9, 20), mask.at(149, 139)], [255, 0, 255]);
        // Half pixels are half covered. Beside the drawing is nothing.
        assert_eq!(square([10.5, 20.0, 20.0, 30.0]).at(10, 25), 128);
        assert_eq!(
            square([-50.0, -50.0, 900.0, 900.0]),
            Mask::everything(300, 200).within(&square([0.0, 0.0, 300.0, 200.0]))
        );
        assert!(square([400.0, 20.0, 500.0, 30.0]).is_empty());
        assert!(Mask::polygon(300, 200, &[[1.0, 1.0], [50.0, 50.0]]).is_empty());
    }

    #[test]
    fn any_direction_and_crossing_lines_work() {
        let triangle = [[20.0, 20.0], [120.0, 20.0], [20.0, 120.0]];
        let there = Mask::polygon(300, 200, &triangle);
        assert!((area(&there) - 5000.0).abs() < 10.0);
        let back: Vec<_> = triangle.into_iter().rev().collect();
        assert_eq!(there, Mask::polygon(300, 200, &back));
        // Twice around is still inside.
        let twice: Vec<_> = triangle.iter().chain(&triangle).copied().collect();
        assert_eq!(there, Mask::polygon(300, 200, &twice));
    }

    #[test]
    fn selections_go_together() {
        let (a, b) = (square([10.0, 10.0, 60.0, 60.0]), square([40.0, 10.0, 90.0, 60.0]));
        let join = |how| area(&Mask::joined(Some(&a), b.clone(), how));
        assert_eq!(join(Join::Replace), 2500.0);
        assert_eq!(join(Join::Add), 4000.0);
        assert_eq!(join(Join::Remove), 1500.0);
        assert!(Mask::joined(None, b.clone(), Join::Remove).is_empty());
        assert_eq!(area(&a.within(&b)), 1000.0);
        assert_eq!(area(&a.inverted()), 300.0 * 200.0 - 2500.0);
        assert_eq!(a.inverted().inverted(), a);
    }

    #[test]
    fn what_is_beside_the_drawing_never_counts() {
        // The tile at the corner is half outside, and there the rest of all is something.
        let all = square([-9.0, -9.0, 900.0, 900.0]);
        assert!(!all.is_empty() && all.inverted().is_empty());
        let rest = square([0.0, 0.0, 200.0, 900.0]).inverted();
        assert_eq!(rest.bounds(), Some([200, 0, 300, 200]));
        assert_eq!(rest.inverted().bounds(), Some([0, 0, 200, 200]));
    }

    #[test]
    fn masks_grow() {
        let mask = square([126.0, 0.0, 130.0, 5.0]).grown(3);
        assert_eq!((mask.bounds(), area(&mask)), (Some([123, 0, 133, 8]), 80.0));
        assert!(Mask::nothing(300, 200).grown(5).is_empty());
    }

    #[test]
    fn pictures_get_smaller() {
        let mask = square([0.0, 0.0, 150.0, 200.0]);
        let (width, height, halved, picture) = mask.picture(300);
        assert_eq!((width, height, halved, picture.len()), (300, 200, 0, 60_000));
        let (width, height, halved, picture) = mask.picture(100);
        assert_eq!((width, height, halved), (75, 50, 2));
        assert_eq!((picture[0], picture[74]), (255, 0));
    }
}
