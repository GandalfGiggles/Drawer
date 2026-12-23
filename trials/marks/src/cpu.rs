//! Marks drawn on the processor: each tile by itself, several tiles at once.

use rayon::prelude::*;

use crate::path::{CANVAS, GRAIN, Kind, Mark, TIP, grain, tip};

pub const TILE: usize = 128;
pub const ACROSS: usize = CANVAS / TILE;
pub const LEVELS: usize = 8;
pub const COLOR: [f32; 3] = [30.0, 60.0, 160.0];

/// Compiles a function twice: for every processor, and for those with AVX2. Both give the same
/// bits, because no step rounds differently.
macro_rules! fast {
    (fn $name:ident($($arg:ident: $ty:ty),* $(,)?) $body:block) => {
        fn $name($($arg: $ty),*) {
            #[inline(always)]
            fn plain($($arg: $ty),*) $body
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2")]
                fn avx2($($arg: $ty),*) { plain($($arg),*) }
                if std::arch::is_x86_feature_detected!("avx2") {
                    // SAFETY: just checked.
                    return unsafe { avx2($($arg),*) };
                }
            }
            plain($($arg),*)
        }
    };
}

/// Where the rows of a size start in a patch. Rows are 256 bytes apart or more, as graphics
/// chips want them.
pub fn level_place(level: usize) -> (usize, usize) {
    let row = |level: usize| (TILE >> level) * 4;
    let start = (0..level).map(|l| row(l).max(256) * (TILE >> l)).sum();
    (start, row(level).max(256))
}

pub fn patch_size() -> usize {
    level_place(LEVELS).0
}

/// A changed tile in all its sizes, ready for the graphics chip.
pub struct Patch<'a> {
    pub x: usize,
    pub y: usize,
    pub bytes: &'a [u8],
}

struct Tile {
    before: Box<[u32]>,
    after: Box<[u32]>,
    cover: Box<[f32]>,
    /// Covered completely: ink changes nothing here any more.
    solid: bool,
    /// What the graphics chip has, in all sizes.
    sizes: Vec<u32>,
}

pub struct Canvas {
    kind: Kind,
    tiles: Vec<Tile>,
    tip: Vec<u8>,
    grain: Vec<u8>,
}

/// What was on the canvas before: every opacity and every colour somewhere.
pub fn old_pixel(x: usize, y: usize) -> [u8; 4] {
    [(x / 16) as u8, (y / 16) as u8, 200, ((x + y) / 32) as u8]
}

impl Canvas {
    pub fn new(kind: Kind) -> Self {
        let tiles = (0..ACROSS * ACROSS)
            .map(|i| {
                let (tx, ty) = (i % ACROSS * TILE, i / ACROSS * TILE);
                let before: Box<[u32]> = (0..TILE * TILE)
                    .map(|p| u32::from_le_bytes(old_pixel(tx + p % TILE, ty + p / TILE)))
                    .collect();
                let mut sizes = vec![0u32; patch_size() / 4];
                all_sizes(&mut sizes, &before, [0, 0, TILE, TILE]);
                Tile {
                    after: before.clone(),
                    before,
                    cover: vec![0.0; TILE * TILE].into(),
                    solid: false,
                    sizes,
                }
            })
            .collect();
        Self { kind, tiles, tip: tip(), grain: grain() }
    }

    pub fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        self.tiles[y / TILE * ACROSS + x / TILE].after[y % TILE * TILE + x % TILE].to_le_bytes()
    }

    pub fn draw(&mut self, marks: &[Mark]) -> Vec<Patch<'_>> {
        let (kind, tip, grain) = (self.kind, &self.tip, &self.grain);
        self.tiles
            .par_iter_mut()
            .enumerate()
            .filter_map(|(i, tile)| {
                let (x, y) = (i % ACROSS * TILE, i / ACROSS * TILE);
                // The part that changes: left, top, right, bottom.
                let mut part = [TILE, TILE, 0, 0];
                if tile.solid {
                    return None;
                }
                for mark in marks {
                    let mark = Mark { x: mark.x - x as f32, y: mark.y - y as f32, ..*mark };
                    let reach = mark.radius + 1.0;
                    let low = |v: f32| (v - reach).floor().clamp(0.0, TILE as f32) as usize;
                    let high = |v: f32| (v + reach).ceil().clamp(0.0, TILE as f32) as usize;
                    let area = [low(mark.x), low(mark.y), high(mark.x), high(mark.y)];
                    if area[0] >= area[2] || area[1] >= area[3] {
                        continue;
                    }
                    for i in 0..2 {
                        part[i] = part[i].min(area[i]);
                        part[i + 2] = part[i + 2].max(area[i + 2]);
                    }
                    match kind {
                        Kind::Ink => ink(&mut tile.cover, &mark, area),
                        Kind::Soft => soft(&mut tile.cover, &mark, area),
                        Kind::Textured => {
                            textured(&mut tile.cover, &mark, area, tip, grain, [x, y]);
                        }
                    }
                }
                if part[0] >= part[2] {
                    return None;
                }
                if kind == Kind::Ink && tile.cover[0] == 1.0 {
                    tile.solid = tile.cover.iter().all(|&c| c == 1.0);
                }
                for row in part[1]..part[3] {
                    let row = row * TILE + part[0]..row * TILE + part[2];
                    combine(
                        &mut tile.after[row.clone()],
                        &tile.before[row.clone()],
                        &tile.cover[row],
                    );
                }
                all_sizes(&mut tile.sizes, &tile.after, part);
                Some(Patch { x, y, bytes: bytemuck::cast_slice(&tile.sizes) })
            })
            .collect()
    }
}

fast! {
fn ink(cover: &mut [f32], mark: &Mark, area: [usize; 4]) {
    let solid = (mark.radius - 0.5).max(0.0);
    for y in area[1]..area[3] {
        let row = &mut cover[y * TILE..][..TILE];
        let dy = y as f32 + 0.5 - mark.y;
        // The middle of the row is solid. Only the edges need a closer look.
        let half = (solid * solid - dy * dy).max(0.0).sqrt();
        let from = ((mark.x - half).ceil().max(0.0) as usize).clamp(area[0], area[2]);
        let to = ((mark.x + half).floor().max(0.0) as usize).clamp(from, area[2]);
        row[from..to].fill(1.0);
        for (start, end) in [(area[0], from), (to, area[2])] {
            for (x, cover) in (start as i32..).zip(&mut row[start..end]) {
                let dx = x as f32 + 0.5 - mark.x;
                let edge = mark.radius + 0.5 - (dx * dx + dy * dy).sqrt();
                *cover = cover.max(edge.clamp(0.0, 1.0));
            }
        }
    }
}
}

fast! {
fn soft(cover: &mut [f32], mark: &Mark, area: [usize; 4]) {
    let scale = 1.0 / (mark.radius * mark.radius);
    for y in area[1]..area[3] {
        let dy = y as f32 + 0.5 - mark.y;
        let row = &mut cover[y * TILE + area[0]..y * TILE + area[2]];
        for (x, cover) in (area[0] as i32..).zip(row) {
            let dx = x as f32 + 0.5 - mark.x;
            let near = (1.0 - (dx * dx + dy * dy) * scale).max(0.0);
            *cover += (1.0 - *cover) * (near * near * mark.flow);
        }
    }
}
}

fast! {
fn textured(
    cover: &mut [f32],
    mark: &Mark,
    area: [usize; 4],
    tip: &[u8],
    grain: &[u8],
    place: [usize; 2],
) {
    let scale = TIP as f32 / 2.0 / mark.radius;
    let last = (TIP - 2) as f32;
    let tip: &[u8; TIP * TIP] = tip.try_into().unwrap();
    for y in area[1]..area[3] {
        let dy = y as f32 + 0.5 - mark.y;
        let grain = &grain[(place[1] + y) % GRAIN * GRAIN..][..GRAIN];
        let row = &mut cover[y * TILE + area[0]..y * TILE + area[2]];
        for (x, cover) in (area[0]..).zip(row) {
            let dx = x as f32 + 0.5 - mark.x;
            let u = (dx * mark.cos + dy * mark.sin) * scale + TIP as f32 / 2.0 - 0.5;
            let v = (dy * mark.cos - dx * mark.sin) * scale + TIP as f32 / 2.0 - 0.5;
            if u < 0.0 || v < 0.0 || u > last || v > last {
                continue;
            }
            let (iu, iv) = (u as usize, v as usize);
            let (fu, fv) = (u - iu as f32, v - iv as f32);
            let at = |x: usize, y: usize| f32::from(tip[(y * TIP + x) % (TIP * TIP)]);
            let top = at(iu, iv) + (at(iu + 1, iv) - at(iu, iv)) * fu;
            let low = at(iu, iv + 1) + (at(iu + 1, iv + 1) - at(iu, iv + 1)) * fu;
            let value = (top + (low - top) * fv) / 255.0;
            let grain = f32::from(grain[(place[0] + x) % GRAIN]) / 255.0;
            *cover += (1.0 - *cover) * (value * grain * mark.flow);
        }
    }
}
}

fast! {
fn combine(after: &mut [u32], before: &[u32], cover: &[f32]) {
    // A pixel is one number: red, green, blue, alpha from the lowest byte up.
    let part = |pixel: u32, at: u32| ((pixel >> at) & 255) as i32 as f32;
    // Rounds a number from 0 to 255 without a branch.
    let round = |v: f32| (v + 8_388_608.0).to_bits() & 255;
    for ((after, &before), &cover) in after.iter_mut().zip(before).zip(cover) {
        let old = part(before, 24) * (1.0 / 255.0);
        let alpha = cover + old * (1.0 - cover);
        let much = cover / alpha.max(1e-9);
        let [r, g, b] = [part(before, 0), part(before, 8), part(before, 16)];
        *after = round(r + (COLOR[0] - r) * much)
            | round(g + (COLOR[1] - g) * much) << 8
            | round(b + (COLOR[2] - b) * much) << 16
            | round(alpha * 255.0) << 24;
    }
}
}

/// Brings the changed part up to date in every size.
fn all_sizes(sizes: &mut [u32], pixels: &[u32], part: [usize; 4]) {
    for y in part[1]..part[3] {
        let row = y * TILE + part[0]..y * TILE + part[2];
        premultiply(&mut sizes[row.clone()], &pixels[row]);
    }
    let mut part = part;
    for level in 1..LEVELS {
        part = [part[0] / 2, part[1] / 2, part[2].div_ceil(2), part[3].div_ceil(2)];
        let (start, row) = level_place(level);
        let (above, above_row) = level_place(level - 1);
        let [start, row, above, above_row] = [start, row, above, above_row].map(|n| n / 4);
        let (from, to) = sizes.split_at_mut(start);
        for y in part[1]..part[3] {
            let from = &from[above + y * 2 * above_row + part[0] * 2..];
            let to = &mut to[y * row + part[0]..y * row + part[2]];
            halve(to, &from[..to.len() * 2], &from[above_row..][..to.len() * 2]);
        }
    }
}

const PAIR: u32 = 0x00ff_00ff;

fast! {
fn premultiply(to: &mut [u32], from: &[u32]) {
    for (to, &from) in to.iter_mut().zip(from) {
        let alpha = from >> 24;
        let times = |pair: u32| {
            let product = pair * alpha + 0x0080_0080;
            ((product + ((product >> 8) & PAIR)) >> 8) & PAIR
        };
        // 255 in place of alpha comes out as alpha.
        *to = times(from & PAIR) | times(((from >> 8) & 255) | 0x00ff_0000) << 8;
    }
}
}

fast! {
fn halve(to: &mut [u32], top: &[u32], low: &[u32]) {
    for ((to, top), low) in
        to.iter_mut().zip(top.as_chunks::<2>().0).zip(low.as_chunks::<2>().0)
    {
        let four = [top[0], top[1], low[0], low[1]];
        let first = (four.map(|p| p & PAIR).iter().sum::<u32>() + 0x0002_0002) >> 2;
        let second = (four.map(|p| (p >> 8) & PAIR).iter().sum::<u32>() + 0x0002_0002) >> 2;
        *to = (first & PAIR) | (second & PAIR) << 8;
    }
}
}
