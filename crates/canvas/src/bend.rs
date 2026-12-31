//! Bends a piece like cloth: sixteen points on it can be pulled, and everything between follows.
//!
//! Places are counted in sizes of the piece here: 0 is its left or upper edge, and 1 the other one.

/// So many points in each direction.
pub const POINTS: usize = 4;
/// So many first guesses in each direction, see `Unbend`.
pub const GUESSES: usize = 16;
/// Where a place comes from is looked for so often. Each time it is found much more exactly.
const STEPS: usize = 6;
/// Beyond the edges it is only known so far.
const BEYOND: f32 = 0.25;

/// How far each point was pulled away from where it was, row by row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bend(pub [[f64; 2]; POINTS * POINTS]);

/// For each point in one direction: how much it counts at a place, and how that changes there. At
/// each point only that one counts, so the piece goes exactly through all of them. A curve through
/// all four at once would swing far to the other side beyond the next point.
fn counts(t: f32) -> [[f32; POINTS]; 2] {
    let cell = (t * 3.0).floor().clamp(0.0, 2.0);
    let (f, cell) = (t * 3.0 - cell, cell as usize);
    let near = [
        [
            f * (-0.5 + f * (1.0 - 0.5 * f)),
            1.0 + f * f * (-2.5 + 1.5 * f),
            f * (0.5 + f * (2.0 - 1.5 * f)),
            f * f * (-0.5 + 0.5 * f),
        ],
        [
            3.0 * (-0.5 + f * (2.0 - 1.5 * f)),
            3.0 * f * (-5.0 + 4.5 * f),
            3.0 * (0.5 + f * (4.0 - 4.5 * f)),
            3.0 * f * (-1.0 + 1.5 * f),
        ],
    ];
    near.map(|[a, b, c, d]| match cell {
        // Beyond the last points it goes on straight.
        0 => [b + 2.0 * a, c - a, d, 0.0],
        1 => [a, b, c, d],
        _ => [0.0, a, b - d, c + 2.0 * d],
    })
}

impl Bend {
    pub const NONE: Self = Self([[0.0; 2]; POINTS * POINTS]);

    pub fn is_none(&self) -> bool {
        *self == Self::NONE
    }

    /// Where a point was at first.
    pub fn home(point: usize) -> [f64; 2] {
        [point % POINTS, point / POINTS].map(|i| i as f64 / (POINTS - 1) as f64)
    }

    /// Where a place of the piece is now.
    pub fn put(&self, place: [f64; 2]) -> [f64; 2] {
        let counts = place.map(|t| counts(t as f32)[0].map(f64::from));
        let mut now = place;
        for (point, way) in self.0.iter().enumerate() {
            let much = counts[0][point % POINTS] * counts[1][point / POINTS];
            (now[0], now[1]) = (now[0] + way[0] * much, now[1] + way[1] * much);
        }
        now
    }

    pub fn back(&self) -> Unbend {
        const TIGHT: usize = 32;
        let samples: Vec<_> = (0..=TIGHT)
            .flat_map(|v| (0..=TIGHT).map(move |u| [u, v].map(|i| i as f64 / TIGHT as f64)))
            .map(|from| (from.map(|v| v as f32), self.put(from).map(|v| v as f32)))
            .collect();
        let [least, most] = [f32::min as fn(f32, f32) -> f32, f32::max].map(|pick| {
            let all = samples.iter().map(|sample| sample.1);
            all.reduce(|a, b| [pick(a[0], b[0]), pick(a[1], b[1])]).expect("there are some")
        });
        // A little more than all of it, for the soft edge.
        let size = [0, 1].map(|i| (most[i] - least[i]) * 1.2 + 0.01);
        let start = [0, 1].map(|i| (most[i] + least[i] - size[i]) / 2.0);
        let points = std::array::from_fn(|i| {
            let home = Self::home(i);
            [0, 1].map(|side| (home[side] + self.0[i][side]) as f32)
        });
        let mut back = Unbend { points, start, size, guesses: [[0.0; 2]; GUESSES * GUESSES] };
        for i in 0..back.guesses.len() {
            let at = [i % GUESSES, i / GUESSES].map(|i| i as f32 / (GUESSES - 1) as f32);
            let place = [0, 1].map(|side| start[side] + at[side] * size[side]);
            let away =
                |there: [f32; 2]| (there[0] - place[0]).powi(2) + (there[1] - place[1]).powi(2);
            let near = samples.iter().min_by(|a, b| away(a.1).total_cmp(&away(b.1)));
            let near = near.expect("there are some").0;
            back.guesses[i] = back.look(place, near).map_or(near, |found| found.0);
        }
        back
    }
}

/// The way back. The graphics chip does the same, see `unbent` in `sheet.wgsl`.
#[derive(Clone, Debug)]
pub struct Unbend {
    /// Where the points are now.
    pub points: [[f32; 2]; POINTS * POINTS],
    /// Everything is within these bounds.
    pub start: [f32; 2],
    pub size: [f32; 2],
    /// Roughly where places come from that lie in even rows over the bounds.
    pub guesses: [[f32; 2]; GUESSES * GUESSES],
}

impl Unbend {
    /// Which place of the piece is seen here, and how much bigger its surroundings are than they
    /// were. `None`: nothing of it is here.
    pub fn at(&self, place: [f32; 2]) -> Option<([f32; 2], f32)> {
        let last = (GUESSES - 1) as f32;
        let along = [0, 1].map(|i| (place[i] - self.start[i]) / self.size[i] * last);
        if !along.iter().all(|at| (0.0..=last).contains(at)) {
            return None;
        }
        let cell = along.map(|at| at.floor().min(last - 1.0));
        let part = [0, 1].map(|i| along[i] - cell[i]);
        let first = cell[1] as usize * GUESSES + cell[0] as usize;
        let guess = [0, 1].map(|side| {
            let row = |at: usize| {
                let (a, b) = (self.guesses[at][side], self.guesses[at + 1][side]);
                a + (b - a) * part[0]
            };
            let (upper, lower) = (row(first), row(first + GUESSES));
            upper + (lower - upper) * part[1]
        });
        self.look(place, guess)
    }

    fn look(&self, place: [f32; 2], guess: [f32; 2]) -> Option<([f32; 2], f32)> {
        let mut from = guess;
        for step in 0.. {
            let ([there, right, down], [u, v]) = (self.around(from), from);
            let off = [there[0] - place[0], there[1] - place[1]];
            let bigger = right[0] * down[1] - right[1] * down[0];
            let good = off[0].abs() + off[1].abs() < 2e-5;
            if good || step == STEPS {
                return good.then_some((from, bigger.abs()));
            }
            // As if it was flat around there.
            let safe = if bigger.abs() < 1e-4 { 1e-4_f32.copysign(bigger) } else { bigger };
            let way = [
                (off[0] * down[1] - off[1] * down[0]) / safe,
                (off[1] * right[0] - off[0] * right[1]) / safe,
            ];
            from = [u - way[0], v - way[1]].map(|at| at.clamp(-BEYOND, 1.0 + BEYOND));
        }
        None
    }

    /// Where a place is now, and how that changes to the right and down.
    fn around(&self, [u, v]: [f32; 2]) -> [[f32; 2]; 3] {
        let [[across, to_right], [down, to_below]] = [counts(u), counts(v)];
        let mut sums = [[0.0; 2]; 3];
        for (i, point) in self.points.iter().enumerate() {
            let (a, b) = (i % POINTS, i / POINTS);
            let much = [across[a] * down[b], to_right[a] * down[b], across[a] * to_below[b]];
            for (sum, much) in sums.iter_mut().zip(much) {
                (sum[0], sum[1]) = (sum[0] + point[0] * much, sum[1] + point[1] * much);
            }
        }
        sums
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some() -> Bend {
        let mut bend = Bend::NONE;
        bend.0[0] = [-0.2, 0.1];
        bend.0[5] = [0.1, 0.12];
        bend.0[11] = [0.08, -0.05];
        bend.0[14] = [0.0, 0.12];
        bend
    }

    #[test]
    fn points_go_exactly_where_they_are_pulled() {
        let bend = some();
        for point in 0..16 {
            let home = Bend::home(point);
            let there = bend.put(home);
            for side in 0..2 {
                assert!((there[side] - home[side] - bend.0[point][side]).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn one_point_moves_little_beyond_its_neighbours() {
        let mut bend = Bend::NONE;
        bend.0[2] = [0.0, 0.5];
        for i in 0..=100 {
            let x = f64::from(i) / 300.0;
            assert!(bend.put([x, 0.0])[1] > -0.05, "{x}");
        }
    }

    #[test]
    fn every_place_is_found_again() {
        for bend in [Bend::NONE, some(), Bend([[3.0, -2.0]; 16])] {
            let back = bend.back();
            for i in 0..10_000 {
                let from = [i % 100, i / 100].map(|i| (i as f64 + 0.5) / 100.0);
                let there = bend.put(from).map(|v| v as f32);
                let (found, bigger) = back.at(there).unwrap_or_else(|| panic!("{from:?}"));
                let off = (0..2).map(|i| (found[i] - from[i] as f32).abs()).sum::<f32>();
                assert!(off < 1e-3 && bigger > 0.1, "{from:?} {found:?} {bigger}");
            }
            assert!(back.at([9.0, 9.0]).is_none());
        }
    }
}
