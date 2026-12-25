//! The edge of a selection: further out, further in, or softer.

use rayon::prelude::*;

use crate::mask::Mask;
use crate::tile::TILE;

/// By how many pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Bigger(usize),
    Smaller(usize),
    Softer(usize),
}

impl Mask {
    /// At the sides of the drawing it goes on outside, so there it stays as it is.
    pub fn with_edge(&self, edge: Edge) -> Self {
        match edge {
            Edge::Bigger(by) => self.around(by, |part| part.spread(by)),
            // Then the rest gets bigger.
            Edge::Smaller(by) => self.inverted().around(by, |part| part.spread(by)).inverted(),
            Edge::Softer(by) => self.around(by, |part| part.soften(by)),
        }
    }

    /// Changes only the part that can become different.
    fn around(&self, by: usize, change: impl FnOnce(&mut Part)) -> Self {
        let Some([left, top, right, bottom]) = self.bounds() else { return self.clone() };
        let [width, height] = self.size();
        let [left, top] = [left, top].map(|side| side.saturating_sub(by));
        let (right, bottom) = ((right + by).min(width), (bottom + by).min(height));
        let wide = right - left;
        let mut pixels = vec![0; wide * (bottom - top)];
        pixels.par_chunks_mut(wide).enumerate().for_each(|(y, row)| {
            for (x, to) in row.iter_mut().enumerate() {
                *to = self.at(left + x, top + y);
            }
        });
        let mut part = Part { wide, high: bottom - top, pixels };
        change(&mut part);
        Self::from_covers(width as u32, height as u32, top..bottom, |x, y| {
            if (left..right).contains(&x) { part.pixels[(y - top) * wide + x - left] } else { 0 }
        })
    }
}

struct Part {
    wide: usize,
    high: usize,
    pixels: Vec<u8>,
}

impl Part {
    /// Each pixel becomes as strong as the strongest one in a circle around it.
    fn spread(&mut self, by: usize) {
        let (wide, high) = (self.wide, self.high);
        // How far the circle goes to the sides, so many rows above or below its middle.
        let far = |down: usize| (by * by + by / 2 - down * down).isqrt().min(wide - 1);
        let old = &self.pixels;
        let mut new = vec![0; old.len()];
        new.par_chunks_mut(TILE * wide).enumerate().for_each(|(band, to)| {
            let first = band * TILE;
            let rows = first..first + to.len() / wide;
            let mut near = vec![0; wide];
            for y in first.saturating_sub(by)..(rows.end + by).min(high) {
                let row = &old[y * wide..][..wide];
                near.copy_from_slice(row);
                let mut side = 0;
                // The circle gets wider from its top to its middle.
                for down in (0..=by).rev() {
                    while side < far(down) {
                        side += 1;
                        stronger(&mut near[side..], row);
                        stronger(&mut near, &row[side..]);
                    }
                    for y in [y.checked_sub(down), Some(y + down)].into_iter().flatten() {
                        if rows.contains(&y) {
                            stronger(&mut to[(y - first) * wide..][..wide], &near);
                        }
                    }
                }
            }
        });
        self.pixels = new;
    }

    /// Each pixel becomes a mix of those around it. The nearer they are, the more they count.
    fn soften(&mut self, by: usize) {
        let (wide, high) = (self.wide, self.high);
        let all = ((by + 1) * (by + 1)) as f32;
        let weights: Vec<f32> =
            (0..=2 * by).map(|i| (by + 1 - i.abs_diff(by)) as f32 / all).collect();
        let old = &self.pixels;
        let mut new = vec![0; old.len()];
        new.par_chunks_mut(wide).enumerate().for_each(|(y, to)| {
            // First up and down.
            let mut line = vec![0.0; wide + 2 * by];
            for (i, weight) in weights.iter().enumerate() {
                let near = (y + i).saturating_sub(by).min(high - 1);
                let near = &old[near * wide..][..wide];
                for (sum, &near) in line[by..].iter_mut().zip(near) {
                    *sum += weight * f32::from(near);
                }
            }
            // Then to the sides.
            let (first, last) = (line[by], line[by + wide - 1]);
            line[..by].fill(first);
            line[by + wide..].fill(last);
            let mut sums = vec![0.0; wide];
            for (i, weight) in weights.iter().enumerate() {
                sums.iter_mut().zip(&line[i..]).for_each(|(sum, near)| *sum += weight * near);
            }
            to.iter_mut().zip(sums).for_each(|(to, sum): (_, f32)| *to = sum.round() as u8);
        });
        self.pixels = new;
    }
}

fn stronger(to: &mut [u8], than: &[u8]) {
    to.iter_mut().zip(than).for_each(|(to, than)| *to = *than.max(to));
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [u32; 2] = [400, 300];

    fn round(middle: [f64; 2], radius: f64) -> Mask {
        let corner = |i: i32| {
            let (sin, cos) = (f64::from(i) / 180.0 * std::f64::consts::PI).sin_cos();
            [middle[0] + radius * cos, middle[1] + radius * sin]
        };
        Mask::polygon(SIZE[0], SIZE[1], &(0..360).map(corner).collect::<Vec<_>>())
    }

    /// How far the edge is from the middle, in 16 directions.
    fn radii(mask: &Mask, middle: [f64; 2]) -> Vec<f64> {
        let far = |turn: i32| {
            let (sin, cos) = (f64::from(turn) / 8.0 * std::f64::consts::PI).sin_cos();
            let inside = |far: &i32| {
                let far = f64::from(*far) / 4.0;
                mask.at((middle[0] + far * cos) as usize, (middle[1] + far * sin) as usize) >= 128
            };
            f64::from((0..400).take_while(inside).count() as i32) / 4.0
        };
        (0..16).map(far).collect()
    }

    #[test]
    fn round_things_stay_round_when_they_get_bigger_or_smaller() {
        let middle = [190.0, 140.0];
        let old = round(middle, 40.0);
        for (edge, wanted) in [
            (Edge::Bigger(1), 41.0),
            (Edge::Bigger(20), 60.0),
            (Edge::Smaller(1), 39.0),
            (Edge::Smaller(20), 20.0),
        ] {
            for far in radii(&old.with_edge(edge), middle) {
                assert!((far - wanted).abs() < 1.2, "{edge:?}: {far} instead of {wanted}");
            }
        }
        assert!(old.with_edge(Edge::Smaller(60)).is_empty());
        assert!(Mask::nothing(SIZE[0], SIZE[1]).with_edge(Edge::Bigger(5)).is_empty());
    }

    #[test]
    fn a_soft_edge_is_a_slope_to_both_sides() {
        let corners = [[100.0, 100.0], [300.0, 100.0], [300.0, 200.0], [100.0, 200.0]];
        let soft = Mask::polygon(SIZE[0], SIZE[1], &corners).with_edge(Edge::Softer(10));
        let row: Vec<u8> = (85..115).map(|x| soft.at(x, 150)).collect();
        assert!(row.is_sorted(), "{row:?}");
        assert_eq!([row[4], row[29]], [0, 255]);
        // Half way at the old edge, the same on both sides of it, and nowhere a step.
        for (out, inside) in row[..15].iter().rev().zip(&row[15..]) {
            assert!((i32::from(*out) + i32::from(*inside) - 255).abs() <= 1, "{row:?}");
        }
        assert!(row.windows(2).all(|two| two[1] - two[0] < 30), "{row:?}");
        // It can be done again, and then it is softer still.
        let softer = soft.with_edge(Edge::Softer(10));
        assert!(softer.at(88, 150) > soft.at(88, 150) && softer.at(110, 150) < 255);
    }

    #[test]
    fn at_the_sides_of_the_drawing_nothing_is_lost() {
        let all = Mask::everything(SIZE[0], SIZE[1]);
        for edge in [Edge::Bigger(7), Edge::Smaller(7), Edge::Softer(7)] {
            let new = all.with_edge(edge);
            for (x, y) in [(0, 0), (399, 0), (0, 299), (399, 299), (200, 150), (399, 128)] {
                assert_eq!(new.at(x, y), 255, "{edge:?} {x} {y}");
            }
        }
        // The left half: only its right edge moves.
        let corners = [[0.0, 0.0], [200.0, 0.0], [200.0, 300.0], [0.0, 300.0]];
        let half = Mask::polygon(SIZE[0], SIZE[1], &corners);
        assert_eq!(half.with_edge(Edge::Smaller(9)).bounds(), Some([0, 0, 191, 300]));
        assert_eq!(half.with_edge(Edge::Bigger(9)).bounds(), Some([0, 0, 209, 300]));
        let soft = half.with_edge(Edge::Softer(9));
        assert_eq!([soft.at(0, 0), soft.at(0, 299), soft.at(100, 0)], [255; 3]);
    }
}
