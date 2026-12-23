//! Marks with a hard edge, and how they get over the pixels that were there.

use canvas::{TILE, fast};

use crate::line::Mark;

/// The part of a tile from the left and top up to, but without, the right and bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub left: usize,
    pub top: usize,
    pub right: usize,
    pub bottom: usize,
}

impl Part {
    pub const NOTHING: Self = Self { left: TILE, top: TILE, right: 0, bottom: 0 };

    pub fn is_empty(&self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    pub fn with(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

fast! {
    /// Covers what is under a mark, which has its place counted from the corner of the tile.
    /// Marks don't build up: where two meet, the stronger one counts.
    pub fn cover_with_ink(cover: &mut [f32], mark: &Mark, part: Part) {
        // A line thinner than a pixel is a pixel wide, but fainter.
        let radius = mark.radius.max(0.5);
        let strength = (2.0 * mark.radius).min(1.0);
        let solid = radius - 0.5;
        for y in part.top..part.bottom {
            let row = &mut cover[y * TILE..][..TILE];
            let dy = y as f32 + 0.5 - mark.y;
            // The middle of a row is covered completely. Only the edges need a closer look.
            let half = (solid * solid - dy * dy).max(0.0).sqrt();
            let from = ((mark.x - half).ceil().max(0.0) as usize).clamp(part.left, part.right);
            let to = ((mark.x + half).floor().max(0.0) as usize).clamp(from, part.right);
            if strength == 1.0 {
                row[from..to].fill(1.0);
            }
            let middle = if strength == 1.0 { from..to } else { part.right..part.right };
            for (start, end) in [(part.left, middle.start), (middle.end, part.right)] {
                for (x, cover) in (start as i32..).zip(&mut row[start..end]) {
                    let dx = x as f32 + 0.5 - mark.x;
                    let edge = radius + 0.5 - (dx * dx + dy * dy).sqrt();
                    *cover = cover.max(edge.clamp(0.0, 1.0) * strength);
                }
            }
        }
    }
}

fast! {
    /// Puts a colour over old pixels, as much as `cover` says. Every colour is from 0 to 255.
    pub fn put_over(new: &mut [u32], old: &[u32], cover: &[f32], opacity: f32, color: [f32; 3]) {
        let part = |pixel: u32, at: u32| ((pixel >> at) & 255) as i32 as f32;
        // Rounds a number from 0 to 255: adding this much leaves no room for fractions.
        let round = |value: f32| (value + 8_388_608.0).to_bits() & 255;
        for ((new, &old), &cover) in new.iter_mut().zip(old).zip(cover) {
            let cover = cover * opacity;
            let old_alpha = part(old, 24) * (1.0 / 255.0);
            let alpha = cover + old_alpha * (1.0 - cover);
            let much = cover / alpha.max(1e-9);
            let [r, g, b] = [part(old, 0), part(old, 8), part(old, 16)];
            *new = round(r + (color[0] - r) * much)
                | round(g + (color[1] - g) * much) << 8
                | round(b + (color[2] - b) * much) << 16
                | round(alpha * 255.0) << 24;
        }
    }
}

fast! {
    /// Colors only what is there already. How see-through it is stays the same.
    pub fn put_on_paint(
        new: &mut [u32],
        old: &[u32],
        cover: &[f32],
        opacity: f32,
        color: [f32; 3],
    ) {
        let part = |pixel: u32, at: u32| ((pixel >> at) & 255) as i32 as f32;
        let round = |value: f32| (value + 8_388_608.0).to_bits() & 255;
        for ((new, &old), &cover) in new.iter_mut().zip(old).zip(cover) {
            let much = cover * opacity;
            let [r, g, b] = [part(old, 0), part(old, 8), part(old, 16)];
            let mixed = round(r + (color[0] - r) * much)
                | round(g + (color[1] - g) * much) << 8
                | round(b + (color[2] - b) * much) << 16;
            *new = if old >> 24 == 0 { old } else { mixed | old & 0xff00_0000 };
        }
    }
}

fast! {
    /// Takes old pixels away, as much as `cover` says. Below is the paper again.
    pub fn take_away(new: &mut [u32], old: &[u32], cover: &[f32], opacity: f32) {
        for ((new, &old), &cover) in new.iter_mut().zip(old).zip(cover) {
            let left = (old >> 24) as i32 as f32 * (1.0 - cover * opacity);
            let alpha = (left + 8_388_608.0).to_bits() & 255;
            // An empty pixel has no color either.
            *new = if alpha == 0 { 0 } else { alpha << 24 | old & 0x00ff_ffff };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use canvas::{pixel, pixel_parts};

    const ALL: Part = Part { left: 0, top: 0, right: TILE, bottom: TILE };

    fn over(old: [u8; 4], cover: f32, color: [f32; 3]) -> [u8; 4] {
        let mut new = [0];
        put_over(&mut new, &[pixel(old)], &[cover], 1.0, color);
        pixel_parts(new[0])
    }

    #[test]
    fn a_mark_covers_its_area() {
        for radius in [0.2, 0.5, 0.8, 3.0, 20.5, 55.0] {
            let mut cover = vec![0.0; TILE * TILE];
            let mark = Mark { x: 60.3, y: 64.9, radius, flow: 1.0, turn: [1.0, 0.0] };
            cover_with_ink(&mut cover, &mark, ALL);
            let area: f32 = cover.iter().sum();
            let wanted = std::f32::consts::PI * radius * radius;
            // Thin marks are only roughly right.
            let allowed = if radius < 1.0 { 0.4 } else { 0.01 * wanted + 0.6 };
            assert!((area - wanted).abs() < allowed, "{radius}: {area}, not {wanted}");
        }
    }

    #[test]
    fn only_the_part_is_touched() {
        let mut cover = vec![0.0; TILE * TILE];
        let part = Part { left: 10, top: 20, right: 30, bottom: 25 };
        let mark = Mark { x: 20.0, y: 22.0, radius: 50.0, flow: 1.0, turn: [1.0, 0.0] };
        cover_with_ink(&mut cover, &mark, part);
        assert_eq!(cover.iter().sum::<f32>(), 100.0);
        assert_eq!((cover[20 * TILE + 10], cover[24 * TILE + 29]), (1.0, 1.0));
    }

    #[test]
    fn colors_come_out_right() {
        let blue = [0.0, 0.0, 255.0];
        assert_eq!(over([10, 20, 30, 40], 0.0, blue), [10, 20, 30, 40]);
        assert_eq!(over([10, 20, 30, 40], 1.0, blue), [0, 0, 255, 255]);
        assert_eq!(over([0, 0, 0, 0], 0.5, blue), [0, 0, 255, 128]);
        assert_eq!(over([200, 100, 0, 255], 0.5, blue), [100, 50, 128, 255]);
        // Over something half see-through, two thirds of the colour are new.
        assert_eq!(over([255, 255, 0, 128], 0.5, blue), [85, 85, 170, 192]);
        // An empty pixel stays empty.
        assert_eq!(over([0, 0, 0, 0], 0.0, blue), [0; 4]);
    }

    #[test]
    fn erasing_leaves_the_color_but_no_dirt() {
        let erase = |old: [u8; 4], cover: f32, opacity: f32| {
            let mut new = [0];
            take_away(&mut new, &[pixel(old)], &[cover], opacity);
            pixel_parts(new[0])
        };
        assert_eq!(erase([10, 20, 30, 200], 0.0, 1.0), [10, 20, 30, 200]);
        assert_eq!(erase([10, 20, 30, 200], 0.5, 1.0), [10, 20, 30, 100]);
        assert_eq!(erase([10, 20, 30, 200], 1.0, 0.5), [10, 20, 30, 100]);
        assert_eq!(erase([10, 20, 30, 200], 1.0, 1.0), [0; 4]);
    }
}
