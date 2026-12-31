//! Pulls paint that is there already along with the brush, like a finger does.

use std::collections::{BTreeSet, HashMap};

use canvas::{Cover, TILE, Tile, Tiles};
use rayon::prelude::*;

use crate::ink::Part;
use crate::line::Mark;

/// Red, green, blue and alpha. The colors are multiplied with alpha.
type Paint = [f32; 4];
/// A tile in finer steps than its pixels have, so that nothing gets lost from mark to mark.
type Fine = Box<[[u16; 4]]>;

/// What is the most in such a pixel: 255 times 255.
const MOST: f32 = 65_025.0;

pub(crate) struct Smudge {
    /// What the brush takes along: a square around the middle of the last mark.
    carried: Vec<Paint>,
    /// It reaches so far to each side of the pixel in the middle.
    reach: i32,
    /// The tiles as they are now.
    fine: HashMap<usize, Fine>,
    begun: bool,
}

/// What stays the same during a stroke.
#[derive(Clone, Copy)]
pub(crate) struct Paper<'a> {
    pub tiles: &'a Tiles,
    /// Of the drawing, in pixels.
    pub size: [usize; 2],
    pub locked: bool,
}

/// One mark, and the tiles that it reaches.
pub(crate) struct Touch<'a> {
    pub mark: Mark,
    /// The number of a tile, its corner, the part that is reached, and how much may change there.
    pub places: Vec<(usize, [usize; 2], Part, &'a Cover)>,
}

impl Smudge {
    pub fn new(reach: f32) -> Self {
        let reach = reach.ceil() as i32 + 1;
        let side = (2 * reach + 1) as usize;
        Self { carried: vec![[0.0; 4]; side * side], reach, fine: HashMap::new(), begun: false }
    }

    /// `strength` is from 0 to 1. `cover` says how much of a tile a mark covers. Returns which
    /// tiles were changed.
    pub fn draw(
        &mut self,
        paper: Paper,
        touches: &[Touch],
        strength: f32,
        cover: impl Fn(&mut [f32], &Mark, Part, [usize; 2]) + Sync,
    ) -> BTreeSet<usize> {
        let mut changed = BTreeSet::new();
        for touch in touches {
            let middle = [touch.mark.x, touch.mark.y].map(|side| side.floor() as i32);
            self.take_up(paper, middle, if self.begun { strength } else { 0.0 });
            if !self.begun {
                // The first one has nothing with it that could be left somewhere.
                self.begun = true;
                continue;
            }
            let mut work: Vec<_> = touch
                .places
                .iter()
                .map(|place| {
                    let fine = self.fine.remove(&place.0);
                    (place, fine.unwrap_or_else(|| finer(paper.tiles.get(place.0).map(|t| &**t))))
                })
                .collect();
            let (carried, reach) = (&self.carried, self.reach);
            work.par_iter_mut().for_each(|((_, corner, part, selected), fine)| {
                let mut covered = [0.0; TILE * TILE];
                cover(&mut covered, &touch.mark, *part, *corner);
                let side = 2 * reach + 1;
                for y in part.top..part.bottom {
                    let row = (corner[1] + y) as i32 - middle[1] + reach;
                    if !(0..side).contains(&row) {
                        continue;
                    }
                    for x in part.left..part.right {
                        let column = (corner[0] + x) as i32 - middle[0] + reach;
                        let i = y * TILE + x;
                        let selected = match selected {
                            Cover::Part(selected) => f32::from(selected[i]) / 255.0,
                            Cover::Full => 1.0,
                            Cover::Nothing => 0.0,
                        };
                        let much = covered[i] * selected;
                        if much > 0.0 && (0..side).contains(&column) {
                            let carried = carried[(row * side + column) as usize];
                            fine[i] = mixed(fine[i], carried, much, paper.locked);
                        }
                    }
                }
            });
            for ((index, ..), fine) in work {
                self.fine.insert(*index, fine);
                changed.insert(*index);
            }
        }
        changed
    }

    /// The brush keeps a part of what it has, and takes the rest from what is under it.
    fn take_up(&mut self, paper: Paper, middle: [i32; 2], keeps: f32) {
        let (reach, side) = (self.reach, (2 * self.reach + 1) as usize);
        let fine = &self.fine;
        let last = paper.size.map(|side| side as i32 - 1);
        let across = paper.tiles.across();
        self.carried.par_chunks_mut(side).enumerate().for_each(|(row, carried)| {
            // Beside the paper it goes on like at its edge.
            let y = (middle[1] - reach + row as i32).clamp(0, last[1]) as usize;
            let at = |column: usize| (middle[0] - reach + column as i32).clamp(0, last[0]) as usize;
            let mut column = 0;
            while column < side {
                let tile = at(column) / TILE;
                let index = y / TILE * across + tile;
                let (fine, plain) = (fine.get(&index), paper.tiles.get(index));
                while column < side && at(column) / TILE == tile {
                    let i = y % TILE * TILE + at(column) % TILE;
                    let here = match (fine, plain) {
                        (Some(fine), _) => fine[i],
                        (None, Some(tile)) => finer_pixel(tile.pixels()[i]),
                        (None, None) => [0; 4],
                    };
                    for (carried, here) in carried[column].iter_mut().zip(here) {
                        *carried = *carried * keeps + f32::from(here) * (1.0 - keeps);
                    }
                    column += 1;
                }
            }
        });
    }

    /// The pixels of a tile that was changed. What was not changed is exactly as before.
    pub fn pixels(&self, index: usize, before: Option<&Tile>, new: &mut [u32]) {
        for (i, (new, &fine)) in new.iter_mut().zip(self.fine[&index].iter()).enumerate() {
            let before = before.map_or(0, |tile| tile.pixels()[i]);
            *new = if finer_pixel(before) == fine { before } else { plain_pixel(fine) };
        }
    }
}

fn mixed(old: [u16; 4], carried: Paint, much: f32, locked: bool) -> [u16; 4] {
    let old = old.map(f32::from);
    let mut new: Paint = std::array::from_fn(|i| old[i] + (carried[i] - old[i]) * much);
    if locked {
        // The shape of what is there has to stay.
        if new[3] < 1.0 {
            // Nothing that has a color was carried there.
            return old.map(|part| part as u16);
        }
        let whole = old[3] / new[3];
        new = [new[0] * whole, new[1] * whole, new[2] * whole, old[3]];
    }
    new.map(|part| (part.clamp(0.0, MOST) + 0.5) as u16)
}

fn finer(tile: Option<&Tile>) -> Fine {
    tile.map_or_else(
        || vec![[0; 4]; TILE * TILE].into(),
        |tile| tile.pixels().iter().map(|&pixel| finer_pixel(pixel)).collect(),
    )
}

fn finer_pixel(pixel: u32) -> [u16; 4] {
    let [r, g, b, a] = pixel.to_le_bytes().map(u16::from);
    [r * a, g * a, b * a, 255 * a]
}

fn plain_pixel([r, g, b, a]: [u16; 4]) -> u32 {
    let alpha = (u32::from(a) + 127) / 255;
    if alpha == 0 {
        return 0;
    }
    let color = |part: u16| ((u32::from(part) * 255 + u32::from(a) / 2) / u32::from(a)).min(255);
    color(r) | color(g) << 8 | color(b) << 16 | alpha << 24
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Brush, Kind, Stroke};
    use canvas::{Around, Document, History, pixel, pixel_parts};
    use input::StrokePoint;

    #[test]
    fn fine_pixels_come_back() {
        for alpha in 1..=255 {
            for color in 0..=255 {
                let pixel = pixel([color, 255 - color, 7, alpha]);
                assert_eq!(plain_pixel(finer_pixel(pixel)), pixel);
            }
        }
    }

    /// Red on the left, blue on the right, and nothing in the lowest part.
    fn halves() -> Document {
        let mut document = Document::new(500, 384).unwrap();
        for (i, index) in (0..8).enumerate() {
            let color = if i % 4 < 2 { [200, 30, 40, 255] } else { [20, 60, 210, 255] };
            let tile = Tile::from_pixels(&[pixel(color); TILE * TILE]);
            document.layers[0].tiles.set(index, Some(tile));
        }
        document
    }

    fn smudge(
        document: &mut Document,
        brush: Brush,
        places: &[[f32; 2]],
    ) -> Option<canvas::Change> {
        let around = Around::new(document);
        let mut points = places.iter().map(|&[x, y]| StrokePoint::mouse(x, y, 0.0));
        let mut stroke = Stroke::new(document, brush, points.next().unwrap());
        for point in points {
            stroke.add(point);
            stroke.draw(document, &around);
        }
        stroke.finish();
        stroke.draw(document, &around);
        stroke.into_change(document)
    }

    fn finger(kind: Kind, size: f32, strength: f32) -> Brush {
        Brush { kind, smudges: true, opacity: strength, ..Brush::ink(size, [0, 255, 0]) }
    }

    #[test]
    fn paint_is_pulled_along() {
        for kind in Kind::ALL {
            let mut document = halves();
            let mut history = History::default();
            let change =
                smudge(&mut document, finger(kind, 40.0, 0.7), &[[200.0, 60.0], [300.0, 60.0]]);
            history.push(change.unwrap());
            let at = |document: &Document, x, y| pixel_parts(document.layers[0].tiles.pixel(x, y));
            let [near, far] = [262, 295].map(|x| at(&document, x, 60)[0]);
            assert!(near > 60 && near > far, "{kind:?}: {near} {far}");
            // Nothing of the color of the brush, and nothing beside the line.
            for x in 180..320 {
                let [_, g, _, a] = at(&document, x, 60);
                assert!((29..=61).contains(&g) && a >= 254, "{kind:?} {x}: {g} {a}");
            }
            assert_eq!(at(&document, 262, 120), [20, 60, 210, 255]);
            history.undo(&mut document);
            assert_eq!(at(&document, 262, 60), [20, 60, 210, 255]);
        }
    }

    #[test]
    fn a_weak_one_pulls_less() {
        let [weak, strong] = [0.2, 1.0].map(|strength| {
            let mut document = halves();
            smudge(
                &mut document,
                finger(Kind::Soft, 40.0, strength),
                &[[200.0, 60.0], [300.0, 60.0]],
            );
            pixel_parts(document.layers[0].tiles.pixel(275, 60))[0]
        });
        assert!(weak < 40 && strong > weak + 40, "{weak} {strong}");
    }

    #[test]
    fn it_goes_over_edges_but_not_over_locks_and_selections() {
        let down = [[100.0, 200.0], [100.0, 300.0]];
        let brush = finger(Kind::Ink, 40.0, 1.0);
        let pulled = |document: &Document| pixel_parts(document.layers[0].tiles.pixel(100, 280));
        let mut document = halves();
        smudge(&mut document, brush, &down);
        assert_eq!(pulled(&document), [200, 30, 40, 255]);

        document = halves();
        document.layers[0].info.locked = true;
        // What has no paint gets none, and what has some keeps all of it.
        assert!(smudge(&mut document, brush, &down).is_none());
        smudge(&mut document, brush, &[[100.0, 300.0], [100.0, 200.0]]);
        let pixel = document.layers[0].tiles.pixel(100, 230);
        assert_eq!((pulled(&document), pixel_parts(pixel)), ([0; 4], [200, 30, 40, 255]));

        document = halves();
        let corners = [[0.0, 0.0], [90.0, 0.0], [90.0, 384.0], [0.0, 384.0]];
        document.selection = Some(canvas::Mask::polygon(500, 384, &corners).into());
        smudge(&mut document, brush, &down);
        assert_eq!(pulled(&document), [0; 4]);
        assert_eq!(pixel_parts(document.layers[0].tiles.pixel(85, 280)), [200, 30, 40, 255]);
    }

    #[test]
    fn at_the_edge_of_the_paper_nothing_is_lost() {
        let mut document = halves();
        smudge(&mut document, finger(Kind::Ink, 60.0, 1.0), &[[-40.0, 60.0], [150.0, 60.0]]);
        for x in 0..150 {
            assert_eq!(pixel_parts(document.layers[0].tiles.pixel(x, 60)), [200, 30, 40, 255]);
        }
    }
}
