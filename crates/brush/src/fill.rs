//! Fills and empties whole areas.

use std::sync::Arc;

use canvas::{Cover, Document, Mask, TILE, Tile};
use rayon::prelude::*;

use crate::ink::{put_on_paint, put_over, take_away};

/// Puts a color over everything in `area`. Around it, up to `edge`, the color goes behind what is
/// there: a filled shape reaches under the soft edge of its outline, and the outline stays.
pub fn fill(document: &mut Document, area: &Mask, edge: &Mask, color: [u8; 3], opacity: f32) {
    let color = color.map(f32::from);
    each_tile(document, edge, |old, new, within, locked| {
        let covers = covers(area.tile(within.index), within.cover);
        if locked {
            return put_on_paint(new, old, &covers.0, opacity, color);
        }
        let mut behind = vec![0; TILE * TILE];
        put_behind(&mut behind, old, &covers.1, opacity, color);
        put_over(new, &behind, &covers.0, opacity, color);
    });
}

/// Takes everything in `area` away.
pub fn clear(document: &mut Document, area: &Mask) {
    each_tile(document, area, |old, new, within, _| {
        take_away(new, old, &covers(within.cover, within.cover).0, 1.0);
    });
}

struct Within<'a> {
    index: usize,
    cover: &'a Cover,
}

/// How much each pixel is covered, and how much of it only at the edge.
fn covers(area: &Cover, edge: &Cover) -> (Vec<f32>, Vec<f32>) {
    let part = |cover: &Cover, i| f32::from(cover.at(i)) / 255.0;
    let all = 0..TILE * TILE;
    (
        all.clone().map(|i| part(area, i)).collect(),
        all.map(|i| (part(edge, i) - part(area, i)).max(0.0)).collect(),
    )
}

/// Changes the active layer wherever `area` is. `change` gets the old pixels, the new ones, which
/// tile it is, and whether the shape of the layer is locked.
fn each_tile(
    document: &mut Document,
    area: &Mask,
    change: impl Fn(&[u32], &mut [u32], Within, bool) + Sync,
) {
    const NOTHING: &[u32] = &[0; TILE * TILE];
    let active = document.active;
    let layer = &document.layers[active];
    let (tiles, locked) = (&layer.tiles, layer.info.locked);
    let size = [document.width() as usize, document.height() as usize];
    let new: Vec<_> = (0..tiles.len())
        .into_par_iter()
        .filter(|&index| area.tile(index) != &Cover::Nothing)
        .filter_map(|index| {
            let old: Option<&Arc<Tile>> = tiles.get(index);
            let mut tile = Tile::empty();
            let pixels = Tile::change(&mut tile);
            let before = old.map_or(NOTHING, |old| old.pixels());
            change(before, pixels, Within { index, cover: area.tile(index) }, locked);
            // Beyond the edge of the drawing stays nothing.
            let (column, row) = tiles.place(index);
            let [wide, high] = [size[0] - column * TILE, size[1] - row * TILE];
            for (y, row) in pixels.as_chunks_mut::<TILE>().0.iter_mut().enumerate() {
                row[if y < high { wide.min(TILE) } else { 0 }..].fill(0);
            }
            (pixels[..] != before[..]).then(|| (index, (!tile.is_empty()).then_some(tile)))
        })
        .collect();
    for (index, tile) in new {
        document.layers[active].tiles.set(index, tile);
    }
}

/// The color goes under old pixels.
fn put_behind(new: &mut [u32], old: &[u32], cover: &[f32], opacity: f32, color: [f32; 3]) {
    let part = |pixel: u32, at: u32| ((pixel >> at) & 255) as f32;
    for ((new, &old), &cover) in new.iter_mut().zip(old).zip(cover) {
        let there = part(old, 24) / 255.0;
        let alpha = there + cover * opacity * (1.0 - there);
        let much = there / alpha.max(1e-9);
        let one = |at, color: f32| ((color + (part(old, at) - color) * much).round() as u32) << at;
        let alpha = (alpha * 255.0).round() as u32;
        *new = if alpha == part(old, 24) as u32 {
            old
        } else {
            one(0, color[0]) | one(8, color[1]) | one(16, color[2]) | alpha << 24
        };
    }
}

#[cfg(test)]
mod tests {
    use canvas::{Alike, Around, flood, pixel_parts};
    use input::StrokePoint;

    use super::*;
    use crate::stroke::{Brush, Stroke};

    fn draw(document: &mut Document, brush: Brush, places: &[[f32; 2]]) {
        let around = Around::new(document);
        let point = |[x, y]: [f32; 2]| StrokePoint::mouse(x, y, 0.0);
        let mut stroke = Stroke::new(document, brush, point(places[0]));
        places[1..].iter().for_each(|&place| stroke.add(point(place)));
        stroke.finish();
        stroke.draw(document, &around);
    }

    fn pixel_at(document: &Document, x: usize, y: usize) -> [u8; 4] {
        pixel_parts(document.active_layer().tiles.pixel(x, y))
    }

    const RING: [[f32; 2]; 5] =
        [[60.0, 60.0], [200.0, 70.0], [190.0, 180.0], [70.0, 190.0], [60.0, 60.0]];

    #[test]
    fn a_fill_leaves_no_gap_and_keeps_the_line() {
        let mut document = Document::new(300, 250).unwrap();
        draw(&mut document, Brush::ink(5.0, [0, 0, 0]), &RING);
        let before = document.clone();
        let alike = Alike { tolerance: 0.1, all_layers: true, gap: 0 };
        let area = flood(&document, [130.0, 130.0], alike).unwrap();
        fill(&mut document, &area, &area.grown(2), [255, 200, 0], 1.0);
        assert_eq!(pixel_at(&document, 130, 130), [255, 200, 0, 255]);
        assert_eq!(pixel_at(&document, 20, 20), [0; 4]);
        // From inside through the line: the color gets darker, but never see-through or white.
        let mut last = 255;
        for x in 130..196 {
            let [red, _, blue, alpha] = pixel_at(&document, x, 125);
            assert!(alpha == 255 && red <= last && blue == 0, "{x}: {red}, {alpha}");
            last = red;
        }
        for (x, y) in [(196, 125), (130, 65), (65, 125)] {
            if pixel_at(&before, x, y)[3] == 255 {
                assert_eq!(pixel_at(&document, x, y), [0, 0, 0, 255]);
            }
        }
    }

    #[test]
    fn a_locked_layer_keeps_its_shape() {
        let mut document = Document::new(300, 250).unwrap();
        draw(&mut document, Brush::ink(30.0, [0, 0, 0]), &RING);
        document.layers[0].info.locked = true;
        let alphas = |document: &Document| -> Vec<u8> {
            (0..300 * 250).map(|i| pixel_at(document, i % 300, i / 300)[3]).collect()
        };
        let before = alphas(&document);
        draw(&mut document, Brush::ink(40.0, [200, 0, 0]), &[[20.0, 60.0], [250.0, 60.0]]);
        assert_eq!(alphas(&document), before);
        assert_eq!(pixel_at(&document, 100, 62), [200, 0, 0, 255]);
        let eraser = Brush { erases: true, ..Brush::ink(40.0, [0; 3]) };
        draw(&mut document, eraser, &[[20.0, 60.0], [250.0, 60.0]]);
        let all = Mask::everything(300, 250);
        fill(&mut document, &all, &all, [0, 0, 250], 1.0);
        assert_eq!(alphas(&document), before);
        assert_eq!(pixel_at(&document, 190, 180), [0, 0, 250, 255]);
    }

    #[test]
    fn nothing_happens_beside_the_selection() {
        let mut document = Document::new(300, 250).unwrap();
        let corners = [[100.5, 100.0], [150.0, 100.0], [150.0, 150.0], [100.5, 150.0]];
        let mask = Mask::polygon(300, 250, &corners);
        document.selection = Some(mask.clone().into());
        draw(&mut document, Brush::ink(90.0, [0, 90, 0]), &[[20.0, 125.0], [280.0, 125.0]]);
        let alpha = |document: &Document, x, y| pixel_at(document, x, y)[3];
        let row = |document: &Document| [99, 100, 101, 149, 150].map(|x| alpha(document, x, 125));
        assert_eq!(row(&document), [0, 128, 255, 255, 0]);
        assert_eq!([99, 100, 149, 150].map(|y| alpha(&document, 120, y)), [0, 255, 255, 0]);
        let before = document.clone();
        clear(&mut document, &mask);
        assert_eq!(row(&document), [0, 64, 0, 0, 0]);
        document = before;
        document.selection = None;
        draw(&mut document, Brush::ink(9.0, [0; 3]), &[[20.0, 20.0], [40.0, 20.0]]);
        clear(&mut document, &Mask::everything(300, 250));
        assert!(document.layers[0].tiles.is_empty());
    }
}
