//! Draws a small picture with the hand, stroke by stroke, as a test that can be looked at.

use brush::Brush;

use crate::headless::Headless;
use crate::shared::lock;

const WIDE: f64 = 3600.0;
const HIGH: f64 = 2250.0;
const SHORE: f64 = 1480.0;
const SUN: [f64; 2] = [2350.0, 1130.0];

pub const SIZE: [u32; 2] = [WIDE as u32, HIGH as u32];

type Color = [f64; 3];

/// The same numbers every time.
struct Luck(u64);

impl Luck {
    /// Between two numbers.
    fn between(&mut self, least: f64, most: f64) -> f64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963);
        least + (most - least) * ((self.0 >> 33) as f64 / (1u64 << 31) as f64)
    }
}

fn mix(from: Color, to: Color, part: f64) -> Color {
    let part = part.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| from[i] + (to[i] - from[i]) * part)
}

fn sky(y: f64) -> Color {
    const COLORS: [(f64, Color); 5] = [
        (0.0, [38.0, 44.0, 92.0]),
        (500.0, [92.0, 70.0, 132.0]),
        (900.0, [196.0, 98.0, 124.0]),
        (1180.0, [244.0, 150.0, 104.0]),
        (SHORE, [252.0, 206.0, 138.0]),
    ];
    let below = COLORS.iter().position(|(at, _)| *at > y).unwrap_or(COLORS.len() - 1).max(1);
    let ((from, a), (to, b)) = (COLORS[below - 1], COLORS[below]);
    mix(a, b, (y - from) / (to - from))
}

fn set(drawer: &Headless, size: f64, color: Color, thinner_when_quick: bool) {
    let mut settings = lock(&drawer.crew.shared().settings);
    settings.brush = Brush { size: size as f32, color: color.map(|part| part.round() as u8) };
    settings.speed_pressure = thinner_when_quick;
}

/// A hand draws curves, not corners.
fn curve(drawer: &mut Headless, places: &[[f64; 2]], speed: [f64; 2]) {
    const PARTS: usize = 12;
    let place = |i: isize| places[i.clamp(0, places.len() as isize - 1) as usize];
    let mut smooth = Vec::with_capacity(places.len() * PARTS);
    for i in 0..places.len() as isize - 1 {
        let [a, b, c, d] = [place(i - 1), place(i), place(i + 1), place(i + 2)];
        smooth.extend((0..PARTS).map(|part| {
            let t = part as f64 / PARTS as f64;
            [0, 1].map(|k| {
                let bend = 2.0 * a[k] - 5.0 * b[k] + 4.0 * c[k] - d[k];
                let twist = 3.0 * (b[k] - c[k]) + d[k] - a[k];
                b[k] + 0.5 * t * (c[k] - a[k] + t * (bend + t * twist))
            })
        }));
    }
    smooth.push(places[places.len() - 1]);
    drawer.line(&smooth, speed);
}

/// Long strokes from one side to the other.
fn wash(drawer: &mut Headless, luck: &mut Luck, y: f64, size: f64, color: Color) {
    set(drawer, size, color, false);
    let places: Vec<_> =
        (0..=9).map(|i| [f64::from(i) * WIDE / 9.0, y + luck.between(-0.1, 0.1) * size]).collect();
    curve(drawer, &places, [9000.0; 2]);
}

/// A mountain range, filled with strokes that run down from the ridge.
fn range(drawer: &mut Headless, luck: &mut Luck, peaks: &[[f64; 2]], size: f64, color: Color) {
    let ridge = |x: f64| {
        let after = peaks.iter().position(|peak| peak[0] >= x).unwrap_or(peaks.len() - 1).max(1);
        let ([x0, y0], [x1, y1]) = (peaks[after - 1], peaks[after]);
        y0 + (y1 - y0) * ((x - x0) / (x1 - x0)).clamp(0.0, 1.0)
    };
    let mut x = 0.0;
    while x <= WIDE {
        let rough = luck.between(-0.35, 0.35) * size;
        let shade = mix(color, [20.0, 20.0, 45.0], luck.between(0.0, 0.13));
        set(drawer, size, shade, false);
        let top = [x, ridge(x) + size / 2.0 + rough];
        drawer
            .line(&[top, [x + size * 0.4, (top[1] + SHORE) / 2.0], [x, SHORE + 20.0]], [9000.0; 2]);
        x += size * 0.42;
    }
}

fn pine(drawer: &mut Headless, luck: &mut Luck, foot: [f64; 2], tall: f64) {
    let [x, y] = foot;
    set(drawer, tall * 0.035, [24.0, 20.0, 34.0], false);
    curve(drawer, &[foot, [x, y - tall]], [5000.0; 2]);
    let rows = 17;
    for row in 0..rows {
        let part = f64::from(row) / f64::from(rows - 1);
        let from = y - tall * (0.13 + 0.85 * part);
        let long = tall * 0.25 * (1.0 - part).powf(0.8) + tall * 0.02;
        for side in [-1.0, 1.0] {
            for _ in 0..3 {
                let shade = mix([18.0, 30.0, 44.0], [46.0, 40.0, 66.0], luck.between(0.0, 1.0));
                set(drawer, tall * 0.055, shade, true);
                let long = long * luck.between(0.7, 1.1);
                let middle = [x + side * long * 0.5, from + long * luck.between(0.05, 0.2)];
                let tip = [x + side * long, from + long * luck.between(0.35, 0.55)];
                curve(drawer, &[[x, from], middle, tip], [900.0, 5200.0]);
            }
        }
    }
}

pub fn draw(drawer: &mut Headless) {
    use crate::studio::{Action, Answer};
    drawer.crew.studio.act(Action::New);
    drawer.crew.studio.act(Action::Answer(Answer::Create(SIZE)));
    let luck = &mut Luck(7);

    for i in 0..15 {
        let y = f64::from(i) * SHORE / 14.0;
        wash(drawer, luck, y, 190.0, sky(y));
    }
    for (size, part) in [(640.0, 0.18), (520.0, 0.36), (400.0, 0.6)] {
        set(drawer, size, mix(sky(SUN[1]), [255.0, 236.0, 178.0], part), false);
        curve(drawer, &[SUN, SUN], [1.0; 2]);
    }
    set(drawer, 290.0, [255.0, 246.0, 214.0], false);
    curve(drawer, &[SUN, SUN], [1.0; 2]);

    // Clouds: quick strokes that get thin at the end.
    for _ in 0..34 {
        let (x, y) = (luck.between(-100.0, WIDE - 500.0), luck.between(180.0, 960.0));
        let long = luck.between(300.0, 1100.0);
        let light = mix(sky(y), [255.0, 214.0, 190.0], luck.between(0.2, 0.55));
        set(drawer, luck.between(24.0, 80.0), light, true);
        let places = [[x, y], [x + long * 0.4, y - 26.0], [x + long, y + 8.0]];
        curve(drawer, &places, [500.0, 6500.0]);
    }

    let far = [
        [0.0, 1130.0],
        [420.0, 890.0],
        [640.0, 1010.0],
        [980.0, 720.0],
        [1330.0, 1080.0],
        [1700.0, 1230.0],
        [2300.0, 1300.0],
        [2900.0, 1120.0],
        [3250.0, 930.0],
        [3600.0, 1090.0],
    ];
    range(drawer, luck, &far, 64.0, [122.0, 92.0, 146.0]);
    let near = [
        [0.0, 1330.0],
        [500.0, 1220.0],
        [1100.0, 1290.0],
        [1500.0, 1370.0],
        [2100.0, 1420.0],
        [2700.0, 1360.0],
        [3100.0, 1250.0],
        [3600.0, 1310.0],
    ];
    range(drawer, luck, &near, 44.0, [76.0, 62.0, 112.0]);

    // The lake mirrors the sky.
    for i in 0..13 {
        let part = f64::from(i) / 12.0;
        let color = mix(sky(SHORE - 60.0 - part * 1300.0), [44.0, 52.0, 96.0], 0.22 + part * 0.2);
        wash(drawer, luck, SHORE + 45.0 + part * (HIGH - SHORE - 40.0), 92.0, color);
    }
    for i in 0..130 {
        let part = f64::from(i) / 130.0;
        let y = SHORE + 25.0 + part * 560.0;
        let long = luck.between(40.0, 210.0) * (0.5 + part);
        let x = SUN[0] + luck.between(-1.0, 1.0) * (70.0 + part * 230.0) - long / 2.0;
        set(drawer, 9.0 + part * 13.0, mix([255.0, 238.0, 190.0], sky(1150.0), part * 0.8), true);
        curve(drawer, &[[x, y], [x + long, y + 3.0]], [900.0, 2600.0]);
    }

    // A dark shore in front, with trees and grass.
    let shore =
        |x: f64| HIGH - 250.0 + 190.0 * ((x - 900.0) / 1500.0).tanh() + 26.0 * (x / 210.0).sin();
    let mut x = -40.0;
    while x < WIDE + 40.0 {
        set(
            drawer,
            110.0,
            mix([26.0, 24.0, 44.0], [40.0, 34.0, 58.0], luck.between(0.0, 1.0)),
            false,
        );
        curve(drawer, &[[x, shore(x) + 60.0], [x + 20.0, HIGH + 60.0]], [7000.0; 2]);
        x += 44.0;
    }
    for (x, tall) in [(1330.0, 520.0), (210.0, 1250.0), (930.0, 830.0), (560.0, 1560.0)] {
        pine(drawer, luck, [x, shore(x) + 90.0], tall);
    }
    for _ in 0..420 {
        let x = luck.between(0.0, WIDE);
        let from = [x, shore(x) + luck.between(10.0, 200.0)];
        let (long, lean) = (luck.between(60.0, 190.0), luck.between(-50.0, 80.0));
        let shade = mix([30.0, 34.0, 56.0], [122.0, 84.0, 104.0], luck.between(0.0, 1.0).powi(2));
        set(drawer, luck.between(9.0, 20.0), shade, true);
        let bend = [from[0] + lean * 0.25, from[1] - long * 0.6];
        curve(drawer, &[from, bend, [from[0] + lean, from[1] - long]], [500.0, 4200.0]);
    }

    for (x, y, size) in [
        (1720.0, 610.0, 1.0),
        (1870.0, 540.0, 0.8),
        (1990.0, 640.0, 0.9),
        (2090.0, 500.0, 0.6),
        (1640.0, 480.0, 0.6),
    ] {
        set(drawer, 17.0 * size, [34.0, 28.0, 54.0], true);
        for side in [-1.0, 1.0] {
            let wing = [[0.0, 0.0], [26.0, -30.0], [58.0, -34.0], [92.0, -8.0]]
                .map(|[a, b]| [x + side * a * size, y + b * size]);
            curve(drawer, &wing, [700.0, 2600.0]);
        }
    }
    set(drawer, 28.0, [255.0, 190.0, 120.0], false);
}
