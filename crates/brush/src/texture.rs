//! Paper and bristles, made up by numbers that are the same on every computer.

use std::sync::OnceLock;

/// The paper repeats after so many pixels.
pub const PAPER: usize = 256;
/// The biggest picture of the bristles is so wide. Each next one is half of it.
const BRISTLES: usize = 256;
const SIZES: usize = 5;

struct Luck(u32);

impl Luck {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }

    /// From 0 to 1.
    fn part(&mut self) -> f32 {
        (self.next() >> 8) as f32 / (1u32 << 24) as f32
    }
}

/// How high the paper is at each place, from 0 to 1. Every height is there equally often.
fn paper(seed: u32, blurs: usize) -> Vec<f32> {
    let mut luck = Luck(seed);
    let mut heights: Vec<u64> = (0..PAPER * PAPER).map(|_| u64::from(luck.next() >> 12)).collect();
    for _ in 0..blurs {
        let old = heights.clone();
        for (i, height) in heights.iter_mut().enumerate() {
            let (x, y) = (i % PAPER, i / PAPER);
            let at = |dx: usize, dy: usize| {
                old[(y + PAPER - 1 + dy) % PAPER * PAPER + (x + PAPER - 1 + dx) % PAPER]
            };
            *height = (0..9).map(|n| at(n % 3, n / 3)).sum();
        }
    }
    evenly(&heights)
}

/// The lowest place gets 0, the highest 1, and all between are evenly apart.
fn evenly(heights: &[u64]) -> Vec<f32> {
    let mut order: Vec<usize> = (0..heights.len()).collect();
    order.sort_by_key(|&i| (heights[i], i));
    let mut paper = vec![0.0; heights.len()];
    for (rank, i) in order.into_iter().enumerate() {
        paper[i] = rank as f32 / (PAPER * PAPER - 1) as f32;
    }
    paper
}

/// For pencils.
pub fn fine_paper() -> &'static [f32] {
    static PAPER: OnceLock<Vec<f32>> = OnceLock::new();
    PAPER.get_or_init(|| paper(77, 1))
}

/// For the textured brush.
pub fn rough_paper() -> &'static [f32] {
    static PAPER: OnceLock<Vec<f32>> = OnceLock::new();
    PAPER.get_or_init(|| {
        // Big bumps with small ones on them.
        let (big, small) = (paper(1234, 4), paper(4321, 1));
        let both = big.iter().zip(&small).map(|(big, small)| ((big * 2.0 + small) * 1e6) as u64);
        evenly(&both.collect::<Vec<_>>())
    })
}

/// A square picture of a tip, from 0 to 1.
pub struct Picture {
    pub side: usize,
    pub pixels: Vec<f32>,
}

impl Picture {
    /// The smallest one that is still sharp enough for a mark this wide.
    pub fn for_width(all: &[Self], wide: f32) -> &Self {
        all.iter().rev().find(|tip| tip.side as f32 >= wide).unwrap_or(&all[0])
    }
}

/// The picture and others, each half as wide as the one before.
pub fn smaller_ones(biggest: Picture, count: usize) -> Vec<Picture> {
    let mut all = vec![biggest];
    while all.len() < count {
        let big = &all[all.len() - 1];
        let side = big.side / 2;
        let pixels = (0..side * side).map(|i| {
            let at = (i / side * 2) * big.side + i % side * 2;
            let four = [at, at + 1, at + big.side, at + big.side + 1];
            four.iter().map(|&at| big.pixels[at]).sum::<f32>() * 0.25
        });
        let pixels = pixels.collect();
        all.push(Picture { side, pixels });
    }
    all
}

/// A round tip out of many bristles, for a mark this wide.
pub fn bristles(wide: f32) -> &'static Picture {
    static ALL: OnceLock<Vec<Picture>> = OnceLock::new();
    let all =
        ALL.get_or_init(|| smaller_ones(Picture { side: BRISTLES, pixels: big_bristles() }, SIZES));
    Picture::for_width(all, wide)
}

fn big_bristles() -> Vec<f32> {
    let mut luck = Luck(7);
    let mut tip = vec![0.0f32; BRISTLES * BRISTLES];
    let middle = BRISTLES as f32 / 2.0;
    for _ in 0..700 {
        let (x, y) = (luck.part() * BRISTLES as f32, luck.part() * BRISTLES as f32);
        let radius = 2.0 + 6.0 * luck.part();
        let strong = 0.5 + 0.5 * luck.part();
        let far = ((x - middle) * (x - middle) + (y - middle) * (y - middle)).sqrt();
        if far + radius + 2.0 > middle {
            continue;
        }
        for row in (y - radius) as usize..=(y + radius) as usize {
            for column in (x - radius) as usize..=(x + radius) as usize {
                let (dx, dy) = (column as f32 - x, row as f32 - y);
                let ink = (radius - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0) * strong;
                let old = &mut tip[row * BRISTLES + column];
                *old = old.max(ink);
            }
        }
    }
    tip
}
