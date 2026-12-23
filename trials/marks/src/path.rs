//! The strokes that both ways have to draw.

pub const CANVAS: usize = 4096;
/// A quick line: 8000 canvas pixels a second at 160 frames a second.
const STEP: f32 = 50.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Hard edge. Marks don't build up.
    Ink,
    /// Soft edge. Marks build up.
    Soft,
    /// A picture as the tip, turned with the line, over paper grain. Marks build up.
    Textured,
}

#[derive(Clone, Copy)]
pub struct Case {
    pub kind: Kind,
    pub size: f32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Mark {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub flow: f32,
    pub cos: f32,
    pub sin: f32,
}

pub fn frames(case: Case, count: usize) -> Vec<Vec<Mark>> {
    let radius = case.size / 2.0;
    let spacing = match case.kind {
        // The edge between two marks stays within 1/20 pixel of a perfect line.
        Kind::Ink => (8.0 * radius * 0.05).sqrt(),
        _ => (case.size * 0.1).max(1.0),
    };
    let flow = if case.kind == Kind::Ink { 1.0 } else { 0.3 };
    let (mut angle, mut travelled, mut next) = (0.0f32, 0.0f32, 0.0f32);
    (0..count)
        .map(|_| {
            let mut marks = Vec::new();
            travelled += STEP;
            while next <= travelled {
                let turn = 1100.0 + 500.0 * (angle * 0.61).sin();
                angle += spacing / turn;
                let middle = CANVAS as f32 / 2.0;
                let (sin, cos) = (angle * 3.0).sin_cos();
                let (y, x) = angle.sin_cos();
                marks.push(Mark {
                    x: middle + turn * x,
                    y: middle + turn * y,
                    radius,
                    flow,
                    cos,
                    sin,
                });
                next += spacing;
            }
            marks
        })
        .collect()
}

pub const TIP: usize = 256;
pub const GRAIN: usize = 256;

/// A made-up bristle tip, one byte for each pixel.
pub fn tip() -> Vec<u8> {
    let mut noise = Noise(7);
    let mut tip = vec![0u8; TIP * TIP];
    for _ in 0..900 {
        let (x, y) = (noise.next() * TIP as f32, noise.next() * TIP as f32);
        let r = 1.0 + 5.0 * noise.next();
        let middle = TIP as f32 / 2.0;
        if (x - middle).hypot(y - middle) + r + 2.0 > middle {
            continue;
        }
        for py in (y - r) as usize..=(y + r) as usize {
            for px in (x - r) as usize..=(x + r) as usize {
                let far = (px as f32 - x).hypot(py as f32 - y);
                let value = ((r - far).clamp(0.0, 1.0) * 255.0) as u8;
                let old = &mut tip[py * TIP + px];
                *old = value.max(*old);
            }
        }
    }
    tip
}

pub fn grain() -> Vec<u8> {
    let mut noise = Noise(11);
    (0..GRAIN * GRAIN).map(|_| 120 + (noise.next() * 135.0) as u8).collect()
}

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
}
