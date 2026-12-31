//! Finds everything of the same color around a place, for filling and for selecting.

use std::collections::HashSet;

use rayon::prelude::*;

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
    /// Holes in a line up to this wide are no way out, in pixels.
    pub gap: u32,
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
    let count = across * height.div_ceil(TILE);
    if alike.gap > 0 {
        let tiles: Vec<Box<[u8]>> = (0..count).into_par_iter().map(make).collect();
        let open = |x: usize, y: usize| tiles[index(x, y)][within(x, y)] == ALIKE;
        let mut radius = (alike.gap as usize).div_ceil(2);
        // Where it is narrower than such a hole, only smaller ones are closed.
        while radius > 0 {
            if let Some(reached) = past_no_gap([width, height], open, (x, y), radius) {
                let at = |x: usize, y: usize| reached[y * width + x];
                return Some(Mask::from_pixels(document.width(), document.height(), at));
            }
            radius /= 2;
        }
    }
    let tiles = vec![None; count];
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

/// What can be reached from a place by something round that is as wide as the hole, so it does not
/// fit through. The corners where it doesn't fit either go to it if nothing else is closer.
/// `None`: there is no space for it.
fn past_no_gap(
    [width, height]: [usize; 2],
    open: impl Fn(usize, usize) -> bool + Sync,
    start: (usize, usize),
    radius: usize,
) -> Option<Vec<bool>> {
    const WALL: u8 = 0;
    const NARROW: u8 = 1;
    const ROOM: u8 = 2;
    /// Belongs to what was clicked, or to something else.
    const MINE: u8 = 3;
    const OTHERS: u8 = 4;

    // How far the next wall is above or below. What is beside the drawing is a wall too.
    let far = u16::try_from(radius + 1).unwrap_or(u16::MAX);
    let mut up = vec![0u16; width * height];
    up.par_chunks_mut(width).enumerate().for_each(|(y, row)| {
        for (x, away) in row.iter_mut().enumerate() {
            *away = if open(x, y) { far } else { 0 };
        }
    });
    let next = |rows: &mut [u16], from: Option<usize>, to: usize| {
        for x in 0..width {
            let before = from.map_or(0, |from| rows[from * width + x]);
            rows[to * width + x] = rows[to * width + x].min(before + 1);
        }
    };
    (0..height).for_each(|y| next(&mut up, y.checked_sub(1), y));
    (0..height).rev().for_each(|y| next(&mut up, Some(y + 1).filter(|&y| y < height), y));

    let mut kinds = vec![WALL; width * height];
    kinds.par_chunks_mut(width).zip(up.par_chunks(width)).for_each(|(kinds, up)| {
        // A wall that is so far above or below covers so much of the row to both sides.
        let mut covered = vec![0i32; width + 1];
        for (x, &away) in up.iter().enumerate().filter(|(_, away)| **away < far) {
            let aside = (radius * radius - usize::from(away) * usize::from(away)).isqrt();
            covered[x.saturating_sub(aside)] += 1;
            covered[(x + aside + 1).min(width)] -= 1;
        }
        let mut now = 0;
        for (x, kind) in kinds.iter_mut().enumerate() {
            now += covered[x];
            let aside = x < radius || x + radius >= width;
            *kind = match up[x] {
                0 => WALL,
                _ if now > 0 || aside => NARROW,
                _ => ROOM,
            };
        }
    });

    let beside = |at: usize, slanted: bool| {
        let (x, y) = ((at % width) as isize, (at / width) as isize);
        let ways: &[(isize, isize)] = if slanted {
            &[(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)]
        } else {
            &[(-1, 0), (1, 0), (0, -1), (0, 1)]
        };
        ways.iter().filter_map(move |(right, down)| {
            let (x, y) = (x + right, y + down);
            let there = x >= 0 && y >= 0 && x < width as isize && y < height as isize;
            there.then(|| y as usize * width + x as usize)
        })
    };

    // Whoever clicks beside a line means the room next to it.
    let start = start.1 * width + start.0;
    let mut seen = HashSet::from([start]);
    let mut edge = vec![start];
    let mut room = None;
    for _ in 0..=radius * 2 + 1 {
        room = edge.iter().copied().find(|&at| kinds[at] == ROOM);
        if room.is_some() {
            break;
        }
        let near: Vec<_> = edge.iter().flat_map(|&at| beside(at, false)).collect();
        edge = near.into_iter().filter(|&at| kinds[at] != WALL && seen.insert(at)).collect();
    }
    let mut todo = vec![room?];
    let mut edge = Vec::new();
    kinds[todo[0]] = MINE;
    while let Some(at) = todo.pop() {
        let mut ends = false;
        for next in beside(at, false) {
            if kinds[next] == ROOM {
                kinds[next] = MINE;
                todo.push(next);
            }
            ends |= kinds[next] == NARROW;
        }
        if ends {
            edge.push(at);
        }
    }
    // Every other room gets what is closer to it.
    for (at, _) in kinds.iter().enumerate().filter(|(_, kind)| **kind == ROOM) {
        if beside(at, false).any(|next| kinds[next] == NARROW) {
            edge.push(at);
        }
    }
    kinds.par_iter_mut().filter(|kind| **kind == ROOM).for_each(|kind| *kind = OTHERS);
    // Sharp corners are further away than the round thing is wide.
    for step in 0..=radius * 3 {
        let mut next = Vec::with_capacity(edge.len());
        for at in edge {
            for to in beside(at, step % 2 == 1) {
                if kinds[to] == NARROW {
                    kinds[to] = kinds[at];
                    next.push(to);
                }
            }
        }
        if next.is_empty() {
            break;
        }
        edge = next;
    }
    Some(kinds.into_par_iter().map(|kind| kind == MINE).collect())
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

    const ALL: Alike = Alike { tolerance: 0.1, all_layers: true, gap: 0 };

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
            let alike = Alike { tolerance, all_layers: true, gap: 0 };
            flood(&document, [10.0, 10.0], alike).unwrap().at(90, 10)
        };
        assert_eq!([right_side(0.1), right_side(0.3)], [0, 255]);
    }

    #[test]
    fn small_holes_in_a_line_are_no_way_out() {
        let mut document = Document::new(400, 300).unwrap();
        // A box with a hole of 8 pixels at the top, and a slanted wall in its corner.
        for x in 100..=250 {
            if !(170..178).contains(&x) {
                dot(&mut document, 0, x, 100, [0, 0, 0, 255]);
            }
            dot(&mut document, 0, x, 200, [0, 0, 0, 255]);
        }
        for y in 100..=200 {
            dot(&mut document, 0, 100, y, [0, 0, 0, 255]);
            dot(&mut document, 0, 250, y, [0, 0, 0, 255]);
        }
        let fill = |place, gap| flood(&document, place, Alike { gap, ..ALL }).unwrap();
        assert_eq!(fill([150.0, 150.0], 0).at(10, 10), 255);
        assert_eq!(fill([150.0, 150.0], 4).at(10, 10), 255);
        // Also if the click is close to a line.
        for (place, gap) in [([150.0, 150.0], 10), ([150.0, 150.0], 30), ([102.0, 103.0], 20)] {
            let inside = fill(place, gap);
            for [x, y] in [[101, 101], [249, 101], [101, 199], [249, 199], [174, 104], [150, 101]] {
                assert_eq!(inside.at(x, y), 255, "{place:?} {gap}: {x} {y}");
            }
            for [x, y] in [[174, 90], [150, 99], [10, 10], [300, 150], [100, 150]] {
                assert_eq!(inside.at(x, y), 0, "{place:?} {gap}: {x} {y}");
            }
        }
        // From outside, everything but the box, to the very edge of the drawing.
        let outside = fill([10.0, 10.0], 20);
        assert_eq!(
            [(0, 0), (399, 299), (399, 0), (150, 150)].map(|(x, y)| outside.at(x, y)),
            [255, 255, 255, 0]
        );
        // Narrower than the hole that is asked for: it is filled all the same.
        let mut document = Document::new(400, 300).unwrap();
        for x in 100..=250 {
            dot(&mut document, 0, x, 100, [0, 0, 0, 255]);
            dot(&mut document, 0, x, 106, [0, 0, 0, 255]);
        }
        for y in 100..=106 {
            dot(&mut document, 0, 100, y, [0, 0, 0, 255]);
            dot(&mut document, 0, 250, y, [0, 0, 0, 255]);
        }
        let thin = flood(&document, [150.0, 103.0], Alike { gap: 40, ..ALL }).unwrap();
        assert_eq!(thin.bounds(), Some([101, 101, 250, 106]));
        assert_eq!((thin.at(101, 101), thin.at(249, 105)), (255, 255));
    }
}
