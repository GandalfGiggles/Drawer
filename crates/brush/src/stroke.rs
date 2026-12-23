//! One stroke, from pressing the button to letting go.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::sync::Arc;

use canvas::{Change, Document, Patch, TILE, Tile};
use input::StrokePoint;
use rayon::prelude::*;

use crate::ink::{Part, cover_with_ink, put_over};
use crate::line::{Line, Mark};

/// How far the edge between two marks may be from a perfect line, in pixels.
const EDGE_ERROR: f32 = 0.05;
/// How wide the lightest touch is, compared with full pressure.
const LEAST_WIDTH: f32 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    /// The width of a line at full pressure, in pixels of the canvas.
    pub size: f32,
    /// Red, green, blue.
    pub color: [u8; 3],
}

impl Brush {
    fn mark(&self, point: &StrokePoint) -> Mark {
        let width = LEAST_WIDTH + (1.0 - LEAST_WIDTH) * point.pressure.clamp(0.0, 1.0);
        Mark { x: point.x, y: point.y, radius: self.size * width / 2.0 }
    }
}

/// How far apart marks can be while the edge still looks like one line.
fn spacing(mark: &Mark) -> f32 {
    (8.0 * mark.radius * EDGE_ERROR).sqrt().max(0.5)
}

/// What a stroke did to one tile. The covering of the whole stroke is kept, not only the pixels,
/// so a line that crosses itself has no darker spot and no rounding adds up.
struct Under {
    index: usize,
    before: Option<Arc<Tile>>,
    now: Option<Arc<Tile>>,
    cover: Box<[f32]>,
    /// Covered completely. More ink changes nothing here.
    solid: bool,
}

pub struct Stroke {
    layer: u32,
    brush: Brush,
    line: Line,
    /// Not drawn yet.
    marks: Vec<Mark>,
    tiles: HashMap<usize, Under>,
}

impl Stroke {
    /// `scale` is how many pixels of the canvas are one pixel of the screen.
    pub fn new(document: &Document, brush: Brush, first: StrokePoint, scale: f32) -> Self {
        let mut marks = Vec::new();
        let line = Line::new(first, scale, &mut tip(brush, &mut marks));
        let layer = document.layers[document.active].id;
        Self { layer, brush, line, marks, tiles: HashMap::new() }
    }

    pub fn add(&mut self, point: StrokePoint) {
        self.line.add(point, &mut tip(self.brush, &mut self.marks));
    }

    /// The button went up. Has to be drawn once more after this.
    pub fn finish(&mut self) {
        self.line.finish(&mut tip(self.brush, &mut self.marks));
    }

    /// Draws everything that was added since the last time. Returns the changed tiles.
    pub fn draw(&mut self, document: &mut Document) -> Vec<(usize, Patch)> {
        let marks = std::mem::take(&mut self.marks);
        if marks.is_empty() {
            return Vec::new();
        }
        let size = [document.width() as usize, document.height() as usize];
        let tiles = &mut document.layer_mut(self.layer).expect("the layer is still there").tiles;

        let touched: BTreeSet<usize> = marks
            .iter()
            .flat_map(|mark| {
                let columns = tiles_under(mark.x, mark.radius, tiles.across());
                let rows = tiles_under(mark.y, mark.radius, tiles.down());
                rows.flat_map(move |row| columns.clone().map(move |column| (column, row)))
            })
            .filter_map(|(column, row)| tiles.index(column, row))
            .collect();
        // Taken out of the layer, so that each tile can be drawn on by itself.
        let mut work: Vec<Under> = touched
            .into_iter()
            .map(|index| {
                let mut under = self.tiles.remove(&index).unwrap_or_else(|| Under {
                    index,
                    before: tiles.get(index).cloned(),
                    now: None,
                    cover: vec![0.0; TILE * TILE].into(),
                    solid: false,
                });
                under.now = tiles.set(index, None);
                under
            })
            .collect();

        let color = self.brush.color.map(f32::from);
        let across = tiles.across();
        let patches: Vec<_> = work
            .par_iter_mut()
            .filter_map(|under| {
                let place = (under.index % across, under.index / across);
                draw_tile(under, &marks, place, size, color).map(|patch| (under.index, patch))
            })
            .collect();
        for mut under in work {
            tiles.set(under.index, under.now.take());
            self.tiles.insert(under.index, under);
        }
        patches
    }

    /// What the stroke changed, for undo. Nothing, if it was drawn beside the paper.
    pub fn into_change(self, document: &mut Document) -> Option<Change> {
        let tiles = &mut document.layer_mut(self.layer).expect("the layer is still there").tiles;
        let mut before = Vec::with_capacity(self.tiles.len());
        for (index, under) in self.tiles {
            // The corner of a mark can reach into a tile without colouring anything.
            let same = match (&under.before, tiles.get(index)) {
                (Some(before), Some(now)) => before.pixels() == now.pixels(),
                (None, Some(now)) => now.is_empty(),
                (_, None) => true,
            };
            if same {
                tiles.set(index, under.before);
            } else {
                before.push((index, under.before));
            }
        }
        (!before.is_empty()).then_some(Change { layer: self.layer, before })
    }
}

fn tip(brush: Brush, marks: &mut Vec<Mark>) -> impl FnMut(&StrokePoint) -> f32 {
    move |point| {
        let mark = brush.mark(point);
        marks.push(mark);
        spacing(&mark)
    }
}

/// How far a mark can reach, with its soft edge.
fn reach(radius: f32) -> f32 {
    radius.max(0.5) + 0.5
}

/// The columns, or the rows, of tiles that a mark can reach.
fn tiles_under(place: f32, radius: f32, count: usize) -> Range<usize> {
    let tile = |place: f32| (place / TILE as f32).floor().clamp(0.0, count as f32) as usize;
    tile(place - reach(radius))..(tile(place + reach(radius)) + 1).min(count)
}

/// The part of a tile, and of the drawing, that a mark can reach.
fn part_under(mark: &Mark, column: usize, row: usize, size: [usize; 2]) -> Part {
    let reach = reach(mark.radius);
    let side = |place: f32, tile: usize, size: usize| {
        let corner = tile * TILE;
        let most = TILE.min(size.saturating_sub(corner)) as f32;
        let place = place - corner as f32;
        let from = (place - reach).floor().clamp(0.0, most);
        let to = (place + reach).ceil().clamp(0.0, most);
        (from as usize, to as usize)
    };
    let (left, right) = side(mark.x, column, size[0]);
    let (top, bottom) = side(mark.y, row, size[1]);
    Part { left, top, right, bottom }
}

/// Returns the new picture of the tile, if it changed.
fn draw_tile(
    under: &mut Under,
    marks: &[Mark],
    (column, row): (usize, usize),
    size: [usize; 2],
    color: [f32; 3],
) -> Option<Patch> {
    if under.solid {
        return None;
    }
    let mut changed = Part::NOTHING;
    for mark in marks {
        let part = part_under(mark, column, row, size);
        if !part.is_empty() {
            let (x, y) = (mark.x - (column * TILE) as f32, mark.y - (row * TILE) as f32);
            cover_with_ink(&mut under.cover, &Mark { x, y, ..*mark }, part);
            changed = changed.with(part);
        }
    }
    if changed.is_empty() {
        return None;
    }
    under.solid = under.cover.iter().all(|&cover| cover == 1.0);

    const NOTHING: &[u32] = &[0; TILE * TILE];
    let before = under.before.as_ref().map_or(NOTHING, |tile| tile.pixels());
    let pixels = Tile::change(under.now.get_or_insert_with(Tile::empty));
    for y in changed.top..changed.bottom {
        let row = y * TILE + changed.left..y * TILE + changed.right;
        put_over(&mut pixels[row.clone()], &before[row.clone()], &under.cover[row], color);
    }
    Some(Patch::new(pixels))
}

#[cfg(test)]
mod tests {
    use super::*;
    use canvas::{History, pixel_parts};

    const RED: [u8; 3] = [200, 30, 40];

    fn wave() -> Vec<StrokePoint> {
        (0..=80)
            .map(|i| {
                // Only steps that every computer rounds the same way.
                let t = i as f32 / 80.0;
                let bend = t * (1.0 - t) * (0.5 - t) * 4000.0;
                let pressure = 0.2 + 3.2 * t * (1.0 - t);
                StrokePoint { pressure, ..StrokePoint::mouse(30.0 + 540.0 * t, 200.0 + bend, 0.0) }
            })
            .collect()
    }

    /// Draws a stroke, a few points at a time.
    fn draw(
        document: &mut Document,
        size: f32,
        points: &[StrokePoint],
        at_once: usize,
    ) -> Option<Change> {
        let brush = Brush { size, color: RED };
        let mut stroke = Stroke::new(document, brush, points[0], 1.0);
        for points in points[1..].chunks(at_once) {
            points.iter().for_each(|point| stroke.add(*point));
            for (index, patch) in stroke.draw(document) {
                let tile = document.layers[0].tiles.get(index).unwrap();
                assert!(patch.bytes() == Patch::new(tile.pixels()).bytes());
            }
        }
        stroke.finish();
        stroke.draw(document);
        stroke.into_change(document)
    }

    fn all_pixels(document: &Document) -> Vec<u32> {
        let tiles = &document.layers[0].tiles;
        let (width, height) = (tiles.across() * TILE, tiles.down() * TILE);
        (0..width * height).map(|i| tiles.pixel(i % width, i / width)).collect()
    }

    fn fingerprint(pixels: &[u32]) -> u64 {
        let mix = |sum: u64, pixel: &u32| (sum ^ u64::from(*pixel)).wrapping_mul(0x100_0000_01b3);
        pixels.iter().fold(0xcbf2_9ce4_8422_2325, mix)
    }

    #[test]
    fn it_does_not_matter_how_quickly_it_is_drawn() {
        for size in [1.5, 12.0, 150.0] {
            let mut pictures = [1, 7, 1000].map(|at_once| {
                let mut document = Document::new(600, 400).unwrap();
                draw(&mut document, size, &wave(), at_once).unwrap();
                all_pixels(&document)
            });
            assert!(pictures[0].iter().any(|&pixel| pixel != 0));
            pictures.sort();
            assert!(pictures[0] == pictures[2], "size {size}");
        }
    }

    /// If this fails, lines look different than before. If that was the plan, look at them, then
    /// change the numbers. They have to be the same on Windows and on the Mac.
    #[test]
    fn strokes_look_as_they_did_before() {
        let looks = [2.0, 24.0].map(|size| {
            let mut document = Document::new(600, 400).unwrap();
            draw(&mut document, size, &wave(), 5).unwrap();
            fingerprint(&all_pixels(&document))
        });
        assert_eq!(looks, [5549602837573139837, 5593990260849653349]);
    }

    #[test]
    fn undo_brings_every_pixel_back() {
        let mut document = Document::new(600, 400).unwrap();
        let mut history = History::default();
        let mut looks = vec![all_pixels(&document)];
        for size in [5.0, 30.0, 90.0] {
            history.push(draw(&mut document, size, &wave(), 9).unwrap());
            looks.push(all_pixels(&document));
        }
        for old in looks.iter().rev().skip(1) {
            history.undo(&mut document).unwrap();
            assert!(all_pixels(&document) == *old);
        }
    }

    #[test]
    fn nothing_is_drawn_beside_the_paper() {
        let mut document = Document::new(300, 200).unwrap();
        let line = [(-50.0, 20.0), (150.0, 190.0), (400.0, 260.0)];
        let line = line.map(|(x, y)| StrokePoint::mouse(x, y, 0.0));
        draw(&mut document, 60.0, &line, 1).unwrap();
        let tiles = &document.layers[0].tiles;
        for y in 0..tiles.down() * TILE {
            for x in 0..tiles.across() * TILE {
                assert!(tiles.pixel(x, y) == 0 || (x < 300 && y < 200), "{x}, {y}");
            }
        }
        let far = [StrokePoint::mouse(-500.0, 9000.0, 0.0), StrokePoint::mouse(-900.0, 0.0, 0.0)];
        assert!(draw(&mut document, 60.0, &far, 1).is_none());
    }

    #[test]
    fn a_tile_that_got_no_color_is_not_kept() {
        let mut document = Document::new(512, 512).unwrap();
        // The square around this dot reaches into four tiles, the dot itself only into three.
        let dot = [StrokePoint::mouse(121.0, 121.0, 0.0); 2];
        let change = draw(&mut document, 17.0, &dot, 1).unwrap();
        assert_eq!(change.before.len(), document.layers[0].tiles.filled().count());
        assert_eq!(change.before.len(), 3);
    }

    #[test]
    fn a_line_is_solid_and_has_a_crisp_edge() {
        let mut document = Document::new(400, 100).unwrap();
        let line = [StrokePoint::mouse(20.0, 50.0, 0.0), StrokePoint::mouse(380.0, 50.0, 0.0)];
        draw(&mut document, 20.0, &line, 1).unwrap();
        for x in 20..380 {
            let column = |y| pixel_parts(document.layers[0].tiles.pixel(x, y));
            assert_eq!([39, 60].map(|y| column(y)[3]), [0, 0], "beside, at {x}");
            for y in 41..59 {
                assert_eq!(column(y), [200, 30, 40, 255], "inside, at {x}, {y}");
            }
            // The bumps between two marks stay invisible.
            assert!(column(40)[3] >= 240 && column(59)[3] >= 240, "the edge, at {x}");
        }
    }

    #[test]
    fn a_save_in_the_middle_of_a_stroke_keeps_its_pixels() {
        let mut document = Document::new(600, 400).unwrap();
        let points = wave();
        let brush = Brush { size: 40.0, color: RED };
        let mut stroke = Stroke::new(&document, brush, points[0], 1.0);
        points[1..40].iter().for_each(|point| stroke.add(*point));
        stroke.draw(&mut document);
        let copy = document.clone();
        let look = all_pixels(&copy);
        points[40..].iter().for_each(|point| stroke.add(*point));
        stroke.draw(&mut document);
        assert!(all_pixels(&copy) == look && all_pixels(&document) != look);
        let stamps = |document: &Document| {
            document.layers[0].tiles.filled().map(|(i, tile)| (i, tile.stamp())).collect::<Vec<_>>()
        };
        assert_ne!(stamps(&copy), stamps(&document));
    }
}
