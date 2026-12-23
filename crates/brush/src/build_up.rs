//! Marks that build up where they meet: soft, textured and pencil.

use canvas::{TILE, fast};

use crate::ink::Part;
use crate::line::Mark;
use crate::texture::{Bristles, PAPER};

fast! {
    /// Strongest in the middle, nothing at the edge.
    pub fn cover_softly(cover: &mut [f32], mark: &Mark, part: Part) {
        let radius = mark.radius.max(1.0);
        let scale = 1.0 / (radius * radius);
        for y in part.top..part.bottom {
            let dy = y as f32 + 0.5 - mark.y;
            let row = &mut cover[y * TILE + part.left..y * TILE + part.right];
            for (x, cover) in (part.left as i32..).zip(row) {
                let dx = x as f32 + 0.5 - mark.x;
                let near = (1.0 - (dx * dx + dy * dy) * scale).max(0.0);
                *cover += (1.0 - *cover) * (near * near * mark.flow);
            }
        }
    }
}

fast! {
    /// Leaves more graphite where the paper is high. More pressure reaches deeper. `corner` is
    /// where the tile is in the drawing, because the paper lies still.
    pub fn cover_with_pencil(
        cover: &mut [f32],
        mark: &Mark,
        part: Part,
        paper: &[f32],
        corner: [usize; 2],
    ) {
        let radius = mark.radius.max(0.6);
        let edge = 1.0 / (radius * 0.6).max(1.0);
        for y in part.top..part.bottom {
            let dy = y as f32 + 0.5 - mark.y;
            let paper = &paper[(corner[1] + y) % PAPER * PAPER..][..PAPER];
            let row = &mut cover[y * TILE + part.left..y * TILE + part.right];
            for (x, cover) in (part.left..).zip(row) {
                let dx = x as i32 as f32 + 0.5 - mark.x;
                let near = radius + 0.5 - (dx * dx + dy * dy).sqrt();
                let press = (near * edge).clamp(0.0, 1.0) * mark.flow;
                let height = paper[(corner[0] + x) % PAPER];
                // Going over it again fills it up to this tone, but not further.
                let tone = (press * (0.5 + height)).clamp(0.0, 1.0);
                *cover += (tone - *cover).max(0.0) * 0.5;
            }
        }
    }
}

fast! {
    /// Many bristles over rough paper.
    pub fn cover_with_bristles(
        cover: &mut [f32],
        mark: &Mark,
        part: Part,
        tip: &Bristles,
        paper: &[f32],
        corner: [usize; 2],
    ) {
        let middle = tip.side as f32 / 2.0;
        let scale = middle / mark.radius.max(1.0);
        let last = (tip.side - 2) as f32;
        let [cos, sin] = mark.turn;
        // Thin lines would fall apart into dots on paper that is rougher than they are.
        let rough = (mark.radius * 0.15).clamp(0.5, 1.6);
        for y in part.top..part.bottom {
            let dy = y as f32 + 0.5 - mark.y;
            let paper = &paper[(corner[1] + y) % PAPER * PAPER..][..PAPER];
            let row = &mut cover[y * TILE + part.left..y * TILE + part.right];
            for (x, cover) in (part.left..).zip(row) {
                let dx = x as i32 as f32 + 0.5 - mark.x;
                let u = (dx * cos + dy * sin) * scale + middle - 0.5;
                let v = (dy * cos - dx * sin) * scale + middle - 0.5;
                if !(u >= 0.0 && v >= 0.0 && u <= last && v <= last) {
                    continue;
                }
                let (left, top) = (u as usize, v as usize);
                let (fu, fv) = (u - left as f32, v - top as f32);
                let at = top * tip.side + left;
                let two = |at: usize| tip.pixels[at] + (tip.pixels[at + 1] - tip.pixels[at]) * fu;
                let (high, low) = (two(at), two(at + tip.side));
                let press = high + (low - high) * fv;
                let height = paper[(corner[0] + x) % PAPER];
                let tone = (press * (1.0 + (height - 0.4) * rough)).clamp(0.0, 1.0);
                *cover += (tone * mark.flow - *cover).max(0.0) * 0.6;
            }
        }
    }
}
