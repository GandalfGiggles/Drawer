//! One stroke, from pressing the button to letting go.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::sync::Arc;

use canvas::{Around, Change, Cover, Document, Mask, Patch, TILE, Tile, pixel};
use input::StrokePoint;
use rayon::prelude::*;

use crate::build_up::{cover_softly, cover_with_bristles, cover_with_pencil};
use crate::ink::{Part, cover_with_ink, put_on_paint, put_over, take_away};
use crate::line::{Line, Mark};
use crate::own::{Recipe, cover_with_own};
use crate::smudge::{Paper, Smudge, Touch};
use crate::texture::{bristles, fine_paper, rough_paper};

/// How far the edge between two marks may be from a perfect line, in pixels.
const EDGE_ERROR: f32 = 0.05;
/// How wide the lightest touch is, compared with full pressure.
const LEAST_WIDTH: f32 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A hard edge, the same everywhere.
    Ink,
    /// Fades towards the edge and builds up.
    Soft,
    /// Bristles over rough paper.
    Textured,
    /// Graphite on fine paper.
    Pencil,
    /// Made by the user. How it is comes from the recipe of the brush.
    Own,
}

impl Kind {
    /// The ones that come with Drawer.
    pub const ALL: [Self; 4] = [Self::Ink, Self::Soft, Self::Textured, Self::Pencil];

    /// The name in files. Never change one: old files have them.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ink => "ink",
            Self::Soft => "soft",
            Self::Textured => "textured",
            Self::Pencil => "pencil",
            Self::Own => "own",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().chain([Self::Own]).find(|kind| kind.name() == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    pub kind: Kind,
    /// The width of a line at full pressure, in pixels of the canvas.
    pub size: f32,
    /// Of the whole stroke, from 0 to 1. Crossing it once more makes it no stronger.
    pub opacity: f32,
    /// Red, green, blue.
    pub color: [u8; 3],
    /// Takes paint away instead of leaving some.
    pub erases: bool,
    /// Pulls along what is there already, instead of leaving some paint. The opacity says how far.
    pub smudges: bool,
    /// Only counts for `Kind::Own`.
    pub recipe: Recipe,
}

impl Brush {
    pub const fn ink(size: f32, color: [u8; 3]) -> Self {
        let recipe = Recipe::NEW;
        Self { kind: Kind::Ink, size, opacity: 1.0, color, erases: false, smudges: false, recipe }
    }

    /// `number` counts the marks of a stroke.
    fn mark(&self, point: &StrokePoint, number: u32) -> Mark {
        let pressure = point.pressure.clamp(0.0, 1.0);
        if self.kind == Kind::Own {
            return self.recipe.mark([point.x, point.y], pressure, self.size, number);
        }
        // A pencil gets lighter rather than thinner.
        let least = if self.kind == Kind::Pencil { 0.6 } else { LEAST_WIDTH };
        let width = least + (1.0 - least) * pressure;
        let flow = match self.kind {
            Kind::Ink | Kind::Own => 1.0,
            Kind::Soft => 0.05 + 0.35 * pressure,
            Kind::Textured => 0.7 + 0.3 * pressure,
            Kind::Pencil => 0.2 + 0.7 * pressure,
        };
        let turn = if self.kind == Kind::Textured { some_turn(number) } else { [1.0, 0.0] };
        Mark { x: point.x, y: point.y, radius: self.size * width / 2.0, flow, turn }
    }

    /// How far it is to the next mark.
    fn spacing(&self, mark: &Mark) -> f32 {
        if self.smudges {
            return (mark.radius * 0.12).max(1.0);
        }
        match self.kind {
            // As far as possible while the edge still looks like one line.
            Kind::Ink => (8.0 * mark.radius * EDGE_ERROR).sqrt().max(0.5),
            Kind::Soft => (mark.radius * 0.16).max(0.5),
            Kind::Textured => (mark.radius * 0.24).max(1.0),
            Kind::Pencil => (mark.radius * 0.3).max(0.5),
            Kind::Own => (mark.radius * 2.0 * self.recipe.step()).max(0.5),
        }
    }

    /// How far a mark can reach, with its soft edge.
    fn reach(&self, mark: &Mark) -> f32 {
        let radius = mark.radius.max(1.0);
        let radius = if self.kind == Kind::Own { self.recipe.reach(radius) } else { radius };
        radius + 0.5
    }
}

/// Each mark is turned differently, so nobody sees that the bristles are always the same ones.
/// Without sine and cosine, which are not the same on every computer.
fn some_turn(number: u32) -> [f32; 2] {
    let mixed = (number ^ 0x5bd1_e995).wrapping_mul(0x9e37_79b1);
    let mixed = (mixed ^ (mixed >> 15)).wrapping_mul(0x85eb_ca77);
    let t = (mixed >> 12) as f32 / (1u32 << 20) as f32;
    let [cos, sin] = [1.0 - t * t, 2.0 * t].map(|side| side / (1.0 + t * t));
    match mixed & 3 {
        0 => [cos, sin],
        1 => [-sin, cos],
        2 => [-cos, -sin],
        _ => [sin, -cos],
    }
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
    /// How many marks there were.
    count: u32,
    /// Not drawn yet.
    marks: Vec<Mark>,
    tiles: HashMap<usize, Under>,
    /// Only for a brush that smudges.
    smudge: Option<Smudge>,
}

impl Stroke {
    pub fn new(document: &Document, brush: Brush, first: StrokePoint) -> Self {
        let (mut marks, mut count) = (Vec::new(), 0);
        let line = Line::new(first, &mut tip(brush, &mut marks, &mut count));
        let layer = document.active_layer().info.id;
        let widest = brush.mark(&StrokePoint { pressure: 1.0, ..first }, 0);
        let smudge = brush.smudges.then(|| Smudge::new(brush.reach(&widest)));
        Self { layer, brush, line, count, marks, tiles: HashMap::new(), smudge }
    }

    pub fn add(&mut self, point: StrokePoint) {
        self.line.add(point, &mut tip(self.brush, &mut self.marks, &mut self.count));
    }

    /// The button went up. Has to be drawn once more after this.
    pub fn finish(&mut self) {
        self.line.finish(&mut tip(self.brush, &mut self.marks, &mut self.count));
    }

    /// Draws everything that was added since the last time. Returns the changed tiles as they
    /// look with all layers. Nothing changes beside the selection.
    pub fn draw(&mut self, document: &mut Document, around: &Around) -> Vec<(usize, Patch)> {
        let marks = std::mem::take(&mut self.marks);
        if marks.is_empty() {
            return Vec::new();
        }
        if self.smudge.is_some() {
            return self.smudge(&marks, document, around);
        }
        let size = [document.width() as usize, document.height() as usize];
        let selection = document.selection.clone();
        let layer = document.layer_mut(self.layer).expect("the layer is still there");
        let (tiles, locked) = (&mut layer.tiles, layer.info.locked);

        let brush = self.brush;
        let touched: BTreeSet<usize> = marks
            .iter()
            .flat_map(|mark| {
                let columns = tiles_under(mark.x, brush.reach(mark), tiles.across());
                let rows = tiles_under(mark.y, brush.reach(mark), tiles.down());
                rows.flat_map(move |row| columns.clone().map(move |column| (column, row)))
            })
            .filter_map(|(column, row)| tiles.index(column, row))
            // Where nothing is, nothing can be erased.
            .filter(|&index| !(self.brush.erases || locked) || tiles.get(index).is_some())
            .filter(|&index| cover_of(&selection, index) != &Cover::Nothing)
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

        let across = tiles.across();
        let there = &*document;
        let patches: Vec<_> = work
            .par_iter_mut()
            .filter_map(|under| {
                let index = under.index;
                let place = (index % across, index / across);
                let selected = cover_of(&selection, index);
                let plain = draw_tile(under, &marks, place, size, &brush, selected, locked)?;
                let pixels = under.now.as_ref().map(|tile| tile.pixels());
                Some((index, around.patch(there, index, pixels, plain, true)))
            })
            .collect();
        let tiles = &mut document.layer_mut(self.layer).expect("it was there before").tiles;
        for mut under in work {
            tiles.set(under.index, under.now.take());
            self.tiles.insert(under.index, under);
        }
        patches
    }

    fn smudge(
        &mut self,
        marks: &[Mark],
        document: &mut Document,
        around: &Around,
    ) -> Vec<(usize, Patch)> {
        let Some(smudge) = &mut self.smudge else { return Vec::new() };
        let size = [document.width() as usize, document.height() as usize];
        let selection = document.selection.clone();
        let layer = document.layer(self.layer).expect("the layer is still there");
        let paper = Paper { tiles: &layer.tiles, size, locked: layer.info.locked };
        let (brush, tiles) = (self.brush, &layer.tiles);
        let touches: Vec<_> = marks
            .iter()
            .map(|mark| {
                let reach = brush.reach(mark);
                let mut places = Vec::new();
                for row in tiles_under(mark.y, reach, tiles.down()) {
                    for column in tiles_under(mark.x, reach, tiles.across()) {
                        let Some(index) = tiles.index(column, row) else { continue };
                        let selected = cover_of(&selection, index);
                        let part = part_under(mark, reach, (column, row), size);
                        let some = !part.is_empty() && selected != &Cover::Nothing;
                        if some && !(paper.locked && tiles.get(index).is_none()) {
                            places.push((index, [column * TILE, row * TILE], part, selected));
                        }
                    }
                }
                Touch { mark: *mark, places }
            })
            .collect();
        let changed = smudge.draw(paper, &touches, brush.opacity, |cover, mark, part, corner| {
            let [x, y] = [mark.x - corner[0] as f32, mark.y - corner[1] as f32];
            cover_tile(cover, &Mark { x, y, ..*mark }, part, &brush, corner);
        });
        for &index in &changed {
            self.tiles.entry(index).or_insert_with(|| Under {
                index,
                before: tiles.get(index).cloned(),
                now: None,
                cover: [].into(),
                solid: false,
            });
        }
        let there = &*document;
        let work: Vec<_> = changed
            .into_par_iter()
            .map(|index| {
                let mut tile = Tile::empty();
                let pixels = Tile::change(&mut tile);
                smudge.pixels(index, self.tiles[&index].before.as_deref(), &mut pixels[..]);
                let patch = around.patch(there, index, Some(tile.pixels()), false, true);
                (index, tile, patch)
            })
            .collect();
        let tiles = &mut document.layer_mut(self.layer).expect("it was there before").tiles;
        let mut patches = Vec::with_capacity(work.len());
        for (index, tile, patch) in work {
            tiles.set(index, Some(tile));
            patches.push((index, patch));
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
        (!before.is_empty()).then(|| Change::on_layer(self.layer, before))
    }
}

fn cover_of(selection: &Option<Arc<Mask>>, index: usize) -> &Cover {
    selection.as_ref().map_or(&Cover::Full, |mask| mask.tile(index))
}

fn tip(brush: Brush, marks: &mut Vec<Mark>, count: &mut u32) -> impl FnMut(&StrokePoint) -> f32 {
    move |point| {
        let mark = brush.mark(point, *count);
        *count = count.wrapping_add(1);
        marks.push(mark);
        brush.spacing(&mark)
    }
}

/// The columns, or the rows, of tiles that a mark can reach.
fn tiles_under(place: f32, reach: f32, count: usize) -> Range<usize> {
    let tile = |place: f32| (place / TILE as f32).floor().clamp(0.0, count as f32) as usize;
    tile(place - reach)..(tile(place + reach) + 1).min(count)
}

/// The part of a tile, and of the drawing, that a mark can reach.
fn part_under(mark: &Mark, reach: f32, (column, row): (usize, usize), size: [usize; 2]) -> Part {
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

/// The place of the mark is counted from the corner of the tile, which is given too.
fn cover_tile(cover: &mut [f32], mark: &Mark, part: Part, brush: &Brush, corner: [usize; 2]) {
    match brush.kind {
        Kind::Ink => cover_with_ink(cover, mark, part),
        Kind::Soft => cover_softly(cover, mark, part),
        Kind::Textured => {
            let tip = bristles(mark.radius * 2.0);
            cover_with_bristles(cover, mark, part, tip, rough_paper(), corner);
        }
        Kind::Pencil => cover_with_pencil(cover, mark, part, fine_paper(), corner),
        Kind::Own => cover_with_own(cover, mark, part, &brush.recipe, corner),
    }
}

/// `None` if nothing changed. Otherwise whether all pixels are the same now.
fn draw_tile(
    under: &mut Under,
    marks: &[Mark],
    (column, row): (usize, usize),
    size: [usize; 2],
    brush: &Brush,
    selected: &Cover,
    locked: bool,
) -> Option<bool> {
    if under.solid {
        return None;
    }
    let mut changed = Part::NOTHING;
    for mark in marks {
        let part = part_under(mark, brush.reach(mark), (column, row), size);
        if !part.is_empty() {
            let (x, y) = (mark.x - (column * TILE) as f32, mark.y - (row * TILE) as f32);
            let corner = [column * TILE, row * TILE];
            cover_tile(&mut under.cover, &Mark { x, y, ..*mark }, part, brush, corner);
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
    if under.solid && brush.opacity == 1.0 && !locked && selected == &Cover::Full {
        // Everything that was there is hidden, or gone.
        let [r, g, b] = brush.color;
        let color = if brush.erases { 0 } else { pixel([r, g, b, 255]) };
        pixels.fill(color);
        return Some(true);
    }
    let mut part = [0.0; TILE];
    for y in changed.top..changed.bottom {
        let row = y * TILE + changed.left..y * TILE + changed.right;
        let (new, old) = (&mut pixels[row.clone()], &before[row.clone()]);
        let mut cover = &under.cover[row.clone()];
        if let Cover::Part(selected) = selected {
            for ((part, cover), &selected) in part.iter_mut().zip(cover).zip(&selected[row]) {
                *part = cover * (f32::from(selected) / 255.0);
            }
            cover = &part[..cover.len()];
        }
        let color = brush.color.map(f32::from);
        match (brush.erases, locked) {
            // The shape of what is there has to stay.
            (true, true) => new.copy_from_slice(old),
            (true, false) => take_away(new, old, cover, brush.opacity),
            (false, true) => put_on_paint(new, old, cover, brush.opacity, color),
            (false, false) => put_over(new, old, cover, brush.opacity, color),
        }
    }
    Some(false)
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
        draw_with(document, ink(size), points, at_once)
    }

    fn ink(size: f32) -> Brush {
        Brush::ink(size, RED)
    }

    fn draw_with(
        document: &mut Document,
        brush: Brush,
        points: &[StrokePoint],
        at_once: usize,
    ) -> Option<Change> {
        let around = Around::new(document);
        let mut stroke = Stroke::new(document, brush, points[0]);
        for points in points[1..].chunks(at_once) {
            points.iter().for_each(|point| stroke.add(*point));
            for (index, patch) in stroke.draw(document, &around) {
                let tile = document.layers[0].tiles.get(index).unwrap();
                assert!(patch.bytes() == Patch::new(tile.pixels()).bytes());
            }
        }
        stroke.finish();
        stroke.draw(document, &around);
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
        for (kind, size) in
            Kind::ALL.into_iter().flat_map(|kind| [1.5, 12.0, 150.0].map(|size| (kind, size)))
        {
            let mut pictures = [1, 7, 1000].map(|at_once| {
                let mut document = Document::new(600, 400).unwrap();
                draw_with(&mut document, Brush { kind, ..ink(size) }, &wave(), at_once).unwrap();
                all_pixels(&document)
            });
            assert!(pictures[0].iter().any(|&pixel| pixel != 0));
            pictures.sort();
            assert!(pictures[0] == pictures[2], "{kind:?}, size {size}");
        }
    }

    /// Own brushes that use everything there is.
    fn own_brushes() -> [Brush; 3] {
        use crate::own::{Grain, Shape, Tip};
        let leaf: Vec<u8> = (0..Tip::SIDE * Tip::SIDE)
            .map(|i| {
                let (x, y) = (i % Tip::SIDE, i / Tip::SIDE);
                if x.abs_diff(128) + 3 * y.abs_diff(128) < 120 { 250 } else { 0 }
            })
            .collect();
        let rough = Recipe {
            shape: Shape::Square,
            hardness: 0.3,
            height: 0.5,
            angle: 30.0,
            grain: Grain::Rough,
            depth: 0.7,
            flow: 0.4,
            fainter: 0.8,
            ..Recipe::NEW
        };
        let leaves = Recipe {
            shape: Shape::Drawn(Tip::new(&leaf).unwrap()),
            turning: 1.0,
            spacing: 0.7,
            scatter: 0.6,
            thinner: 0.5,
            ..Recipe::NEW
        };
        [Recipe::NEW, rough, leaves].map(|recipe| Brush { kind: Kind::Own, recipe, ..ink(24.0) })
    }

    #[test]
    fn own_brushes_do_not_depend_on_the_speed_either() {
        for brush in own_brushes() {
            for size in [1.5, 24.0, 150.0] {
                let pictures = [1, 7, 1000].map(|at_once| {
                    let mut document = Document::new(600, 400).unwrap();
                    draw_with(&mut document, Brush { size, ..brush }, &wave(), at_once).unwrap();
                    all_pixels(&document)
                });
                assert!(pictures[0].iter().any(|&pixel| pixel != 0));
                assert!(pictures[0] == pictures[1] && pictures[1] == pictures[2], "{brush:?}");
            }
        }
    }

    /// The same as below, for the parts of own brushes.
    #[test]
    fn own_brushes_look_as_they_did_before() {
        let looks = own_brushes().map(|brush| {
            let mut document = Document::new(600, 400).unwrap();
            draw_with(&mut document, brush, &wave(), 5).unwrap();
            fingerprint(&all_pixels(&document))
        });
        let wanted =
            [5_877_561_931_131_764_237, 10_544_646_691_592_751_333, 511_155_773_491_784_501];
        assert_eq!(looks, wanted);
    }

    /// A tile that is not looked at would cut a corner off.
    #[test]
    fn corners_are_never_cut_off() {
        for brush in own_brushes() {
            for angle in [0.0, 20.0, 45.0] {
                // The same dot, in the middle of a tile and where four of them meet.
                let dots = [320.0, 256.0].map(|middle| {
                    let mut document = Document::new(640, 640).unwrap();
                    let recipe =
                        Recipe { angle, turning: 0.0, scatter: 0.0, depth: 0.0, ..brush.recipe };
                    let dot = [StrokePoint::mouse(middle, middle, 0.0); 2];
                    let brush = Brush { recipe, size: 100.0, ..brush };
                    draw_with(&mut document, brush, &dot, 1).unwrap();
                    let at = |i| middle as usize - 100 + i;
                    let tiles = &document.layers[0].tiles;
                    (0..200 * 200)
                        .map(|i| tiles.pixel(at(i % 200), at(i / 200)))
                        .collect::<Vec<_>>()
                });
                assert!(dots[0] == dots[1], "{angle}: {brush:?}");
            }
        }
    }

    /// If this fails, lines look different than before. If that was the plan, look at them, then
    /// change the numbers. They have to be the same on Windows and on the Mac.
    #[test]
    fn strokes_look_as_they_did_before() {
        let looks = Kind::ALL.map(|kind| {
            let mut document = Document::new(600, 400).unwrap();
            draw_with(&mut document, Brush { kind, ..ink(24.0) }, &wave(), 5).unwrap();
            fingerprint(&all_pixels(&document))
        });
        let wanted = [
            7_367_179_113_937_783_765,
            15_909_323_381_548_723_637,
            6_162_516_239_732_897_693,
            8_900_804_992_820_324_445,
        ];
        assert_eq!(looks, wanted);
    }

    #[test]
    fn opacity_counts_once_for_a_stroke() {
        let there_and_back = [20.0, 380.0, 20.0].map(|x| StrokePoint::mouse(x, 50.0, 0.0));
        let mut document = Document::new(400, 100).unwrap();
        let brush = Brush { opacity: 0.4, ..ink(20.0) };
        draw_with(&mut document, brush, &there_and_back, 1).unwrap();
        let pixel = |document: &Document| pixel_parts(document.layers[0].tiles.pixel(200, 50));
        assert_eq!(pixel(&document), [200, 30, 40, 102]);
        // A second stroke comes on top.
        draw_with(&mut document, brush, &there_and_back, 1).unwrap();
        assert_eq!(pixel(&document), [200, 30, 40, 163]);
    }

    #[test]
    fn everything_can_be_erased_and_brought_back() {
        let mut document = Document::new(400, 300).unwrap();
        let mut history = History::default();
        history.push(draw(&mut document, 30.0, &wave(), 9).unwrap());
        let before = all_pixels(&document);
        let filled = document.layers[0].tiles.filled().count();
        let rubber = Brush { erases: true, ..ink(700.0) };
        let line = [StrokePoint::mouse(0.0, 150.0, 0.0), StrokePoint::mouse(400.0, 150.0, 0.0)];
        let change = draw_with(&mut document, rubber, &line, 1).unwrap();
        // Tiles without paint were left alone.
        assert_eq!(change.tile_count(), filled);
        history.push(change);
        assert!(all_pixels(&document).iter().all(|&pixel| pixel == 0));
        // There is nothing left to erase.
        assert!(draw_with(&mut document, rubber, &line, 1).is_none());
        assert!(history.undo(&mut document));
        assert!(all_pixels(&document) == before);
    }

    #[test]
    fn soft_fades_and_the_paper_shows_through() {
        let line = [StrokePoint::mouse(60.0, 100.0, 0.0), StrokePoint::mouse(540.0, 100.0, 0.0)];
        let alphas = |kind: Kind, y: usize| {
            let mut document = Document::new(600, 200).unwrap();
            draw_with(&mut document, Brush { kind, ..ink(80.0) }, &line, 1).unwrap();
            let pixel = |x| pixel_parts(document.layers[0].tiles.pixel(x, y))[3];
            (150..450).map(pixel).collect::<Vec<_>>()
        };
        let row = |y| alphas(Kind::Soft, y)[100];
        assert!(row(100) > 230 && (30..200).contains(&row(76)) && row(63) < 12);
        for kind in [Kind::Textured, Kind::Pencil] {
            let mut middle = alphas(kind, 100);
            middle.sort_unstable();
            // The lightest and the darkest tenth.
            let (light, dark) = (middle[30], middle[270]);
            assert!(light < 150 && dark > 220, "{kind:?}: from {light} to {dark}");
        }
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
            assert!(history.undo(&mut document));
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
        assert_eq!(change.tile_count(), document.layers[0].tiles.filled().count());
        assert_eq!(change.tile_count(), 3);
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
        let around = Around::new(&document);
        let mut stroke = Stroke::new(&document, ink(40.0), points[0]);
        points[1..40].iter().for_each(|point| stroke.add(*point));
        stroke.draw(&mut document, &around);
        let copy = document.clone();
        let look = all_pixels(&copy);
        points[40..].iter().for_each(|point| stroke.add(*point));
        stroke.draw(&mut document, &around);
        assert!(all_pixels(&copy) == look && all_pixels(&document) != look);
        let stamps = |document: &Document| {
            document.layers[0].tiles.filled().map(|(i, tile)| (i, tile.stamp())).collect::<Vec<_>>()
        };
        assert_ne!(stamps(&copy), stamps(&document));
    }
}
