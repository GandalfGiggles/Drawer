//! Moves, scales and turns what is on a layer.

use std::f64::consts::FRAC_PI_2;
use std::ops::Range;
use std::sync::Arc;

use rayon::prelude::*;

use crate::bend::{Bend, Unbend};
use crate::document::Document;
use crate::flat::Blend;
use crate::mask::{Cover, Mask};
use crate::tile::{TILE, Tile, TilePixels, Tiles, pixel_parts};

/// Where a piece is put.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The place in the drawing where the middle of the piece is.
    pub middle: [f64; 2],
    /// Below 0 it is flipped.
    pub scale: [f64; 2],
    /// Clockwise, in radians.
    pub angle: f64,
    /// It is bent before everything else.
    pub bend: Bend,
}

/// Left, top, right and bottom of a piece, in pixels of the drawing. The last two are outside.
pub type Bounds = [usize; 4];

fn middle([left, top, right, bottom]: Bounds) -> [f64; 2] {
    [(left + right) as f64 / 2.0, (top + bottom) as f64 / 2.0]
}

fn in_pixels([left, top, right, bottom]: Bounds, place: [f64; 2]) -> [f64; 2] {
    let along = |from: usize, to: usize, at: f64| from as f64 + at * (to - from) as f64;
    [along(left, right, place[0]), along(top, bottom, place[1])]
}

impl Placement {
    /// Where it was.
    pub fn at_home(bounds: Bounds) -> Self {
        Self { middle: middle(bounds), scale: [1.0; 2], angle: 0.0, bend: Bend::NONE }
    }

    /// Where a place of the drawing that was lifted is now, apart from the bend.
    pub fn put(&self, bounds: Bounds, place: [f64; 2]) -> [f64; 2] {
        let (sin, cos) = self.angle.sin_cos();
        let from = middle(bounds);
        let [x, y] = [0, 1].map(|i| (place[i] - from[i]) * self.scale[i]);
        [self.middle[0] + cos * x - sin * y, self.middle[1] + sin * x + cos * y]
    }

    /// The way back: which place was lifted to here.
    pub fn back(&self, bounds: Bounds, place: [f64; 2]) -> [f64; 2] {
        let (sin, cos) = self.angle.sin_cos();
        let [x, y] = [0, 1].map(|i| place[i] - self.middle[i]);
        let from = middle(bounds);
        [
            from[0] + (cos * x + sin * y) / self.scale[0],
            from[1] + (cos * y - sin * x) / self.scale[1],
        ]
    }

    /// The same with the bend. The place is counted in sizes of the piece.
    pub fn put_bent(&self, bounds: Bounds, place: [f64; 2]) -> [f64; 2] {
        self.put(bounds, in_pixels(bounds, self.bend.put(place)))
    }

    /// From the upper left corner clockwise.
    pub fn corners(&self, [left, top, right, bottom]: Bounds) -> [[f64; 2]; 4] {
        let corners = [[left, top], [right, top], [right, bottom], [left, bottom]];
        corners.map(|corner| self.put([left, top, right, bottom], corner.map(|v| v as f64)))
    }

    /// Only moved, flipped or turned by quarters. Then every pixel can stay as it is.
    pub fn is_exact(&self) -> bool {
        let quarters = self.angle / FRAC_PI_2;
        self.bend.is_none()
            && self.scale.iter().all(|scale| scale.abs() == 1.0)
            && (quarters - quarters.round()).abs() < 1e-9
    }

    /// Puts whole pixels on whole pixels where that is possible. Nothing gets blurred then.
    pub fn settled(mut self, bounds: Bounds) -> Self {
        if self.is_exact() {
            self.angle = (self.angle / FRAC_PI_2).round() * FRAC_PI_2;
            let corner = self.corners(bounds)[0];
            for i in 0..2 {
                self.middle[i] += corner[i].round() - corner[i];
            }
        }
        self
    }
}

/// Something that was lifted from a layer. The drawing itself stays as it is until it lands.
pub struct Piece {
    bounds: Bounds,
    /// What was lifted, at the places where it was.
    tiles: Tiles,
    /// What stays. Only for tiles from which something was lifted.
    rest: Vec<(usize, Option<Arc<Tile>>)>,
    selection: Option<Arc<Mask>>,
}

impl Piece {
    /// What is selected on the active layer, or all of it. `None` if there is nothing.
    pub fn lift(document: &Document) -> Option<Self> {
        Self::take(document, split)
    }

    /// The same for something that stays where it is and only gets other colors.
    pub fn lift_in_place(document: &Document) -> Option<Self> {
        let layer = &document.active_layer().info;
        let hides = layer.opacity == 1.0 && layer.blend == Blend::Normal;
        Self::take(document, |tile, cover| cover_up(tile, cover, layer.opacity, hides))
    }

    fn take(
        document: &Document,
        split: impl Fn(&Tile, &[u8]) -> (Arc<Tile>, Option<Arc<Tile>>) + Sync,
    ) -> Option<Self> {
        let from = &document.active_layer().tiles;
        let filled: Vec<_> = from.filled().collect();
        let parts: Vec<_> = filled
            .par_iter()
            .filter_map(|&(index, tile)| {
                let cover = document.selection.as_ref().map_or(&Cover::Full, |m| m.tile(index));
                let (lifted, rest) = match cover {
                    Cover::Nothing => return None,
                    Cover::Full => (Arc::clone(tile), None),
                    Cover::Part(cover) => split(tile, cover),
                };
                let (column, row) = from.place(index);
                let [left, top, right, bottom] = filled_part(lifted.pixels())?;
                let (x, y) = (column * TILE, row * TILE);
                Some((index, lifted, rest, [x + left, y + top, x + right, y + bottom]))
            })
            .collect();
        let bounds = parts
            .iter()
            .map(|part| part.3)
            .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
        let mut tiles = document.no_tiles();
        let mut rest = Vec::with_capacity(parts.len());
        for (index, lifted, left, _) in parts {
            tiles.set(index, Some(lifted));
            rest.push((index, left));
        }
        Some(Self { bounds, tiles, rest, selection: document.selection.clone() })
    }

    /// Something that is only shown. Nothing stays where it was.
    pub(crate) fn made_of(bounds: Bounds, tiles: Tiles, from: Vec<usize>) -> Self {
        let rest = from.into_iter().map(|index| (index, None)).collect();
        Self { bounds, tiles, rest, selection: None }
    }

    /// Goes the same way as others, that have these bounds together. Only one of them has to take
    /// the selection along.
    pub(crate) fn goes_with(&mut self, bounds: Bounds, with_selection: bool) {
        self.bounds = bounds;
        self.selection = self.selection.take().filter(|_| with_selection);
    }

    pub fn bounds(&self) -> Bounds {
        self.bounds
    }

    pub fn tiles(&self) -> &Tiles {
        &self.tiles
    }

    pub fn rest(&self) -> &[(usize, Option<Arc<Tile>>)] {
        &self.rest
    }

    /// Puts it into the drawing, on the layer that is active.
    pub fn land(&self, document: &mut Document, placement: Placement) {
        let placement = placement.settled(self.bounds);
        if placement == Placement::at_home(self.bounds)
            || placement.scale.iter().any(|scale| scale.abs() < 1e-6)
        {
            return;
        }
        let active = document.active;
        let mut rest = document.layers[active].tiles.clone();
        for (index, tile) in &self.rest {
            rest.set(*index, tile.clone());
        }
        let source = Source::new(self, placement);
        let there = around(&source.corners());
        let new: Vec<_> = (0..rest.len())
            .into_par_iter()
            .map(|index| {
                let (column, row) = rest.place(index);
                let corner = [column * TILE, row * TILE];
                let old = rest.get(index);
                let near = (0..2).all(|i| {
                    there[i].start < (corner[i] + TILE) as f64 + 1.0
                        && there[i].end > corner[i] as f64 - 1.0
                });
                if !near {
                    return old.cloned();
                }
                let size = [document.width() as usize, document.height() as usize];
                let mut new: Option<Arc<Tile>> = None;
                for y in 0..TILE.min(size[1].saturating_sub(corner[1])) {
                    for x in 0..TILE.min(size[0].saturating_sub(corner[0])) {
                        let at = [corner[0] + x, corner[1] + y].map(|v| v as f64 + 0.5);
                        let over = source.at(at);
                        if over[3] > 0.0 {
                            let tile = new.get_or_insert_with(|| {
                                let tile = old.map_or_else(Tile::empty, Arc::clone);
                                Tile::from_pixels(tile.pixels())
                            });
                            let pixel = &mut Arc::make_mut(tile).pixels_mut()[y * TILE + x];
                            *pixel = put_over(*pixel, over);
                        }
                    }
                }
                new.or_else(|| old.cloned())
            })
            .collect();
        let tiles = &mut document.layers[active].tiles;
        for (index, tile) in new.into_iter().enumerate() {
            tiles.set(index, tile);
        }
        // The selection comes along.
        if let Some(selection) = &self.selection {
            // What is selected can be more than what was painted there.
            let [left, top, right, bottom] = selection.bounds().unwrap_or(self.bounds);
            let corners = [[left, top], [right, top], [right, bottom], [left, bottom]]
                .map(|corner| placement.put(self.bounds, corner.map(|v| v as f64)));
            let corners = if source.unbend.is_some() { source.corners() } else { corners };
            let rows = around(&corners)[1].clone();
            let row = |y: f64| (y.max(0.0) as usize).min(document.height() as usize);
            let mask = Mask::from_covers(
                document.width(),
                document.height(),
                row(rows.start)..row(rows.end.ceil()),
                |x, y| {
                    let Some(at) = source.back([x as f64 + 0.5, y as f64 + 0.5]) else { return 0 };
                    if at.iter().any(|&at| at < 0.0) {
                        return 0;
                    }
                    selection.at(at[0] as usize, at[1] as usize)
                },
            );
            document.selection = (!mask.is_empty()).then(|| mask.into());
        }
    }
}

/// From where to where these places are, for each direction.
fn around(places: &[[f64; 2]; 4]) -> [Range<f64>; 2] {
    [0, 1].map(|i| {
        let along = places.iter().map(|place| place[i]);
        along.clone().fold(f64::MAX, f64::min)..along.fold(f64::MIN, f64::max)
    })
}

/// Leaves so much below what is lifted that both together look as before, on a layer of this
/// opacity. `hides`: nothing is seen through an opaque pixel, so all of it stays below. Otherwise
/// the paper would shine through along the edge of the selection, where a small picture mixes
/// both sides.
fn cover_up(
    tile: &Tile,
    cover: &[u8],
    opacity: f32,
    hides: bool,
) -> (Arc<Tile>, Option<Arc<Tile>>) {
    let (lifted, _) = split(tile, cover);
    let mut rest = Tile::from_pixels(tile.pixels());
    let up = lifted.pixels().iter().map(|pixel| pixel >> 24);
    for (pixel, up) in Tile::change(&mut rest).iter_mut().zip(up) {
        let alpha = *pixel >> 24;
        if hides && alpha == 255 {
            continue;
        }
        *pixel = if up == alpha {
            0
        } else {
            let left = (alpha - up) as f32 / (1.0 - opacity * up as f32 / 255.0);
            (left.round() as u32) << 24 | *pixel & 0x00ff_ffff
        };
    }
    let rest = (!rest.is_empty()).then_some(rest);
    (lifted, rest)
}

/// Shares a tile between what is lifted and what stays.
fn split(tile: &Tile, cover: &[u8]) -> (Arc<Tile>, Option<Arc<Tile>>) {
    let (mut lifted, mut rest) = (Tile::empty(), Tile::empty());
    let to = (Tile::change(&mut lifted), Tile::change(&mut rest));
    for (i, (&pixel, &cover)) in tile.pixels().iter().zip(cover).enumerate() {
        let alpha = pixel >> 24;
        let up = (alpha * u32::from(cover) + 127) / 255;
        let with = |alpha: u32| if alpha == 0 { 0 } else { alpha << 24 | pixel & 0x00ff_ffff };
        (to.0[i], to.1[i]) = (with(up), with(alpha - up));
    }
    let rest = (!rest.is_empty()).then_some(rest);
    (lifted, rest)
}

fn filled_part(pixels: &TilePixels) -> Option<Bounds> {
    let mut part = [TILE, TILE, 0, 0];
    for (y, row) in pixels.as_chunks::<TILE>().0.iter().enumerate() {
        if let Some(first) = row.iter().position(|pixel| pixel >> 24 != 0) {
            let last = row.iter().rposition(|pixel| pixel >> 24 != 0).unwrap_or(first);
            part = [part[0].min(first), part[1].min(y), part[2].max(last + 1), y + 1];
        }
    }
    (part[2] > 0).then_some(part)
}

/// Red, green and blue multiplied with alpha, then alpha. All from 0 to 1.
pub(crate) type Color = [f32; 4];

pub(crate) fn color(pixel: u32) -> Color {
    let [r, g, b, alpha] = pixel_parts(pixel).map(|part| f32::from(part) / 255.0);
    [r * alpha, g * alpha, b * alpha, alpha]
}

fn put_over(old: u32, new: Color) -> u32 {
    let old = color(old);
    let left = 1.0 - new[3];
    let alpha = new[3] + old[3] * left;
    let round = |value: f32| (value * 255.0).round().clamp(0.0, 255.0) as u32;
    if round(alpha) == 0 {
        return 0;
    }
    let one = |i: usize| round((new[i] + old[i] * left) / alpha);
    one(0) | one(1) << 8 | one(2) << 16 | round(alpha) << 24
}

/// Finds the color of a piece for any place of the drawing.
struct Source<'a> {
    piece: &'a Piece,
    placement: Placement,
    /// For everything that is not exact: the pixels, made smaller if the piece gets smaller.
    /// Otherwise fine lines would break up.
    small: Option<Small>,
    /// If it is bent.
    unbend: Option<Unbend>,
}

/// How long something is on a bent piece that was one long before, sideways and down.
fn usual_length(bend: &Bend) -> [f64; 2] {
    let ends = |i: usize| {
        let at = i as f64 / 4.0;
        [([0.0, at], [1.0, at]), ([at, 0.0], [at, 1.0])]
    };
    let mut sums = [0.0; 2];
    for (sum, (from, to)) in (0..5).flat_map(|i| (0..2).zip(ends(i))) {
        let [from, to] = [from, to].map(|place| bend.put(place));
        sums[sum] += (to[0] - from[0]).hypot(to[1] - from[1]) / 5.0;
    }
    sums
}

struct Small {
    pixels: Vec<Color>,
    size: [usize; 2],
    /// How many pixels of the drawing one of these is.
    step: [f64; 2],
}

impl<'a> Source<'a> {
    fn new(piece: &'a Piece, placement: Placement) -> Self {
        let small = (!placement.is_exact()).then(|| {
            let [left, top, right, bottom] = piece.bounds;
            let size = [right - left, bottom - top];
            let [across, down] = usual_length(&placement.bend);
            let step = [placement.scale[0] * across, placement.scale[1] * down].map(|scale| {
                let mut step = 1;
                while step < 256 && scale.abs() * 2.0 * step as f64 <= 1.0 {
                    step *= 2;
                }
                step
            });
            let small = [0, 1].map(|i| size[i].div_ceil(step[i]));
            let rows = (0..small[1]).into_par_iter().flat_map_iter(|y| {
                (0..small[0]).map(move |x| {
                    let mut sum = [0.0; 4];
                    for v in 0..step[1] {
                        for u in 0..step[0] {
                            let at = [left + x * step[0] + u, top + y * step[1] + v];
                            let color = color(piece.tiles.pixel(at[0], at[1]));
                            (0..4).for_each(|i| sum[i] += color[i]);
                        }
                    }
                    sum.map(|sum| sum / (step[0] * step[1]) as f32)
                })
            });
            Small { pixels: rows.collect(), size: small, step: step.map(|step| step as f64) }
        });
        let unbend = (!placement.bend.is_none()).then(|| placement.bend.back());
        Self { piece, placement, small, unbend }
    }

    /// Around everything that it covers now.
    fn corners(&self) -> [[f64; 2]; 4] {
        let bounds = self.piece.bounds;
        let Some(Unbend { start, size, .. }) = &self.unbend else {
            return self.placement.corners(bounds);
        };
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|corner| {
            let place = [0, 1].map(|i| f64::from(start[i] + size[i] * corner[i]));
            self.placement.put(bounds, in_pixels(bounds, place))
        })
    }

    /// Which place was lifted to here.
    fn back(&self, place: [f64; 2]) -> Option<[f64; 2]> {
        let bounds = self.piece.bounds;
        let from = self.placement.back(bounds, place);
        let Some(unbend) = &self.unbend else { return Some(from) };
        let at = |i: usize| (from[i] - bounds[i] as f64) / (bounds[i + 2] - bounds[i]) as f64;
        let (found, _) = unbend.at([at(0) as f32, at(1) as f32])?;
        Some(in_pixels(bounds, found.map(f64::from)))
    }

    fn at(&self, place: [f64; 2]) -> Color {
        let Some(from) = self.back(place) else { return [0.0; 4] };
        let [left, top, right, bottom] = self.piece.bounds.map(|side| side as f64);
        let Some(small) = &self.small else {
            let inside = from[0] >= left && from[0] < right && from[1] >= top && from[1] < bottom;
            let pixel = |[x, y]: [f64; 2]| self.piece.tiles.pixel(x as usize, y as usize);
            return if inside { color(pixel(from)) } else { [0.0; 4] };
        };
        let x = (from[0] - left) / small.step[0] - 0.5;
        let y = (from[1] - top) / small.step[1] - 0.5;
        let far = |at: f64, side: usize| !(-2.0..side as f64 + 1.0).contains(&at);
        if far(x, small.size[0]) || far(y, small.size[1]) {
            return [0.0; 4];
        }
        let (across, down) = (weights(x), weights(y));
        let mut sum = [0.0; 4];
        for (v, down) in (y.floor() as isize - 1..).zip(down) {
            if v < 0 || v as usize >= small.size[1] || down == 0.0 {
                continue;
            }
            for (u, across) in (x.floor() as isize - 1..).zip(across) {
                if u < 0 || u as usize >= small.size[0] {
                    continue;
                }
                let color = small.pixels[v as usize * small.size[0] + u as usize];
                (0..4).for_each(|i| sum[i] += color[i] * across * down);
            }
        }
        let alpha = sum[3].clamp(0.0, 1.0);
        [0, 1, 2, 3].map(|i| sum[i].clamp(0.0, alpha))
    }
}

/// How much the four nearest pixels count. Keeps edges crisper than a plain average.
fn weights(at: f64) -> [f32; 4] {
    let t = (at - at.floor()) as f32;
    let (t2, t3) = (t * t, t * t * t);
    [
        (-t3 + 2.0 * t2 - t) / 2.0,
        (3.0 * t3 - 5.0 * t2 + 2.0) / 2.0,
        (-3.0 * t3 + 4.0 * t2 + t) / 2.0,
        (t3 - t2) / 2.0,
    ]
}

#[cfg(test)]
mod tests {
    #[test]
    fn nothing_shines_through_where_colors_change() {
        let mut document = Document::new(128, 128).unwrap();
        let mut tile = Tile::empty();
        Tile::change(&mut tile).fill(0xff20_3040);
        Tile::change(&mut tile)[..TILE].fill(0x8020_3040);
        document.layers[0].tiles.set(0, Some(tile));
        let corners = [[0.0, 0.0], [60.5, 0.0], [60.5, 128.0], [0.0, 128.0]];
        document.selection = Some(Mask::polygon(128, 128, &corners).into());
        let piece = Piece::lift_in_place(&document).unwrap();
        let rest = piece.rest()[0].1.as_ref().unwrap().pixels();
        let lifted = piece.tiles().get(0).unwrap().pixels();
        let alpha = |pixels: &TilePixels, x: usize, y: usize| pixels[y * TILE + x] >> 24;
        assert_eq!([50, 60, 61].map(|x| alpha(rest, x, 5)), [255; 3]);
        assert_eq!([alpha(lifted, 50, 5), alpha(lifted, 61, 5)], [255, 0]);
        assert!((120..136).contains(&alpha(lifted, 60, 5)));
        // Half see-through paint is only once there.
        assert_eq!([alpha(rest, 50, 0), alpha(lifted, 50, 0)], [0, 128]);
        assert_eq!([alpha(rest, 61, 0), alpha(lifted, 61, 0)], [128, 0]);
    }

    #[test]
    fn what_changes_colors_is_seen_only_once() {
        // Every strength of paint under every strength of selection.
        for opacity in [1.0, 0.5, 0.1] {
            for part in 0..65536 / (TILE * TILE) {
                let number = |i: usize| part * TILE * TILE + i;
                let mut paint = Tile::empty();
                for (i, pixel) in Tile::change(&mut paint).iter_mut().enumerate() {
                    *pixel = (number(i) as u32 / 256) << 24 | 0x0020_3040;
                }
                let cover: Vec<u8> = (0..TILE * TILE).map(|i| number(i) as u8).collect();
                let (lifted, rest) = cover_up(&paint, &cover, opacity, opacity == 1.0);
                let rest = rest.unwrap_or_else(Tile::empty);
                for i in 0..TILE * TILE {
                    let [whole, up, below] = [&paint, &lifted, &rest]
                        .map(|tile| opacity * (tile.pixels()[i] >> 24) as f32);
                    let seen = up + below * (1.0 - up / 255.0);
                    let cover = cover[i];
                    assert!((seen - whole).abs() <= 1.0, "{whole} under {cover}: {seen}");
                }
            }
        }
    }

    use super::*;
    use crate::tile::pixel;

    /// A square with another color in one corner.
    fn drawing() -> Document {
        let mut document = Document::new(400, 300).unwrap();
        let tiles = &mut document.layers[0].tiles;
        for y in 100..140 {
            for x in 110..170 {
                let at = tiles.index(x / TILE, y / TILE).unwrap();
                let mut tile = tiles.set(at, None).unwrap_or_else(Tile::empty);
                let color = if x < 120 && y < 110 { [255, 0, 0, 255] } else { [0, 90, 180, 200] };
                Tile::change(&mut tile)[y % TILE * TILE + x % TILE] = pixel(color);
                tiles.set(at, Some(tile));
            }
        }
        document
    }

    fn look(document: &Document) -> Vec<u32> {
        let tiles = &document.layers[0].tiles;
        (0..300).flat_map(|y| (0..400).map(move |x| tiles.pixel(x, y))).collect()
    }

    fn weight(document: &Document) -> f64 {
        look(document).iter().map(|pixel| f64::from(pixel >> 24)).sum::<f64>() / 255.0
    }

    #[test]
    fn moving_and_quarter_turns_change_no_pixel() {
        let mut document = drawing();
        let before = look(&document);
        let piece = Piece::lift(&document).unwrap();
        assert_eq!(piece.bounds(), [110, 100, 170, 140]);
        let home = Placement::at_home(piece.bounds());
        piece.land(&mut document, home);
        assert_eq!(look(&document), before);
        // A little beside a whole pixel, as a hand does it.
        let moved = Placement { middle: [home.middle[0] + 50.2, home.middle[1] - 30.4], ..home };
        piece.land(&mut document, moved);
        let after = look(&document);
        for (i, &pixel) in before.iter().enumerate() {
            let (x, y) = (i % 400, i / 400);
            if (110..170).contains(&x) && (100..140).contains(&y) {
                assert_eq!(after[(y - 30) * 400 + x + 50], pixel);
            }
        }
        assert_eq!(
            weight(&document),
            before.iter().map(|p| f64::from(p >> 24)).sum::<f64>() / 255.0
        );

        // Four quarter turns, one after the other, and flipping twice.
        let mut document = drawing();
        for turn in 0..4 {
            let piece = Piece::lift(&document).unwrap();
            let home = Placement::at_home(piece.bounds());
            piece.land(&mut document, Placement { angle: FRAC_PI_2, ..home });
            if turn == 0 {
                // What was on the left is on top.
                let [left, top, right, _] = Piece::lift(&document).unwrap().bounds();
                assert_eq!(right - left, 40);
                let red = pixel([255, 0, 0, 255]);
                assert_eq!(document.layers[0].tiles.pixel(right - 1, top), red);
            }
        }
        let mut colors = look(&document);
        let mut wanted = before.clone();
        colors.sort_unstable();
        wanted.sort_unstable();
        assert_eq!(colors, wanted);
        let mut document = drawing();
        for _ in 0..2 {
            let piece = Piece::lift(&document).unwrap();
            let home = Placement::at_home(piece.bounds());
            piece.land(&mut document, Placement { scale: [-1.0, 1.0], ..home });
        }
        assert_eq!(look(&document), before);
    }

    #[test]
    fn scaling_and_turning_keep_the_shape() {
        for (scale, angle) in [([2.0, 0.5], 0.0), ([1.0, 1.0], 0.5), ([0.2, 0.2], 1.0)] {
            let mut document = drawing();
            let before = weight(&document);
            let piece = Piece::lift(&document).unwrap();
            let home = Placement::at_home(piece.bounds());
            piece.land(&mut document, Placement { scale, angle, ..home });
            let wanted = before * scale[0] * scale[1];
            let now = weight(&document);
            assert!((now - wanted).abs() < 0.02 * wanted + 2.0, "{now}, not {wanted}");
            let middle = document.layers[0].tiles.pixel(142, 121);
            let middle = pixel_parts(middle);
            let off = middle.iter().zip([0, 90, 180, 200]).map(|(a, b)| a.abs_diff(b)).max();
            assert!(off.unwrap() <= 2, "{middle:?}");
        }
    }

    #[test]
    fn only_the_selection_moves() {
        let mut document = drawing();
        let corners = [[100.0, 90.0], [140.0, 90.0], [140.0, 200.0], [100.0, 200.0]];
        document.selection = Some(Mask::polygon(400, 300, &corners).into());
        let before = weight(&document);
        let piece = Piece::lift(&document).unwrap();
        assert_eq!(piece.bounds(), [110, 100, 140, 140]);
        let home = Placement::at_home(piece.bounds());
        let middle = [home.middle[0] + 200.0, home.middle[1] + 100.0];
        piece.land(&mut document, Placement { middle, ..home });
        let tiles = &document.layers[0].tiles;
        assert_eq!([tiles.pixel(130, 120), tiles.pixel(330, 220)].map(|p| p >> 24), [0, 200]);
        assert_eq!(tiles.pixel(150, 120) >> 24, 200);
        assert_eq!(document.selection.as_ref().unwrap().bounds(), Some([300, 190, 340, 300]));
        assert_eq!(weight(&document), before);
        // Outside of the drawing it is gone.
        let piece = Piece::lift(&document).unwrap();
        let home = Placement::at_home(piece.bounds());
        piece.land(&mut document, Placement { middle: [-500.0, 0.0], ..home });
        assert!(document.selection.is_none());
        assert!(Piece::lift(&Document::new(9, 9).unwrap()).is_none());
    }

    #[test]
    fn there_and_back_is_the_same_place() {
        let bounds = [10, 20, 110, 70];
        let placement =
            Placement { middle: [300.0, 200.0], scale: [-2.0, 0.5], angle: 0.7, bend: Bend::NONE };
        let back = placement.back(bounds, placement.put(bounds, [33.0, 44.0]));
        assert!((back[0] - 33.0).abs() < 1e-9 && (back[1] - 44.0).abs() < 1e-9);
    }

    #[test]
    fn a_bent_piece_lands_where_its_points_are() {
        let mut document = Document::new(600, 400).unwrap();
        let mask = Mask::polygon(
            600,
            400,
            &[[100.0, 100.0], [400.0, 100.0], [400.0, 250.0], [100.0, 250.0]],
        );
        // Every part of it has its own color.
        for index in 0..document.layers[0].tiles.len() {
            let (column, row) = document.layers[0].tiles.place(index);
            let mut tile = Tile::empty();
            for (i, pixel) in Tile::change(&mut tile).iter_mut().enumerate() {
                let (x, y) = (column * TILE + i % TILE, row * TILE + i / TILE);
                if x < 600 && y < 400 {
                    *pixel = 0xff00_0000 | (x as u32 * 255 / 600) | (y as u32 * 255 / 400) << 8;
                }
            }
            document.layers[0].tiles.set(index, Some(tile));
        }
        document.selection = Some(mask.into());
        let piece = Piece::lift(&document).unwrap();
        assert_eq!(piece.bounds(), [100, 100, 400, 250]);
        let mut placement = Placement::at_home(piece.bounds());
        placement.middle[1] += 60.0;
        placement.bend.0[5] = [0.1, 0.1];
        placement.bend.0[3] = [0.1, -0.2];
        piece.land(&mut document, placement);
        for i in 0..200 {
            let from = [i % 20, i / 20].map(|i| i as f64);
            let from = [0.02 + from[0] * 0.05, 0.05 + from[1] * 0.1];
            let [x, y] = placement.put_bent(piece.bounds(), from);
            let seen = document.layers[0].tiles.pixel(x as usize, y as usize);
            let wanted = [(100.0 + from[0] * 300.0) / 600.0, (100.0 + from[1] * 150.0) / 400.0];
            for side in 0..2 {
                let seen = f64::from(pixel_parts(seen)[side]);
                assert!((seen - wanted[side] * 255.0).abs() < 2.0, "{from:?}: {seen} {wanted:?}");
            }
            assert_eq!(document.selection.as_ref().unwrap().at(x as usize, y as usize), 255);
        }
        // Its old place is empty where nothing covers it now.
        assert_eq!(document.layers[0].tiles.pixel(110, 110), 0);
    }
}
