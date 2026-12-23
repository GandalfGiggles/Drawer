//! From single points to a smooth line of marks.

use input::StrokePoint;

/// How far the line may trail behind the pointer, in pixels of the screen. This much takes out
/// the steps of a mouse, which only knows whole pixels. The end of a line always catches up.
const TRAIL: f32 = 1.5;
/// How far the drawn curve may be from the real one, in pixels of the canvas.
const CURVE_ERROR: f32 = 0.05;
/// A turn is a corner if both sides are at least this long, in pixels of the screen. Shorter
/// ones are only the hand shaking.
const CORNER_SIDE: f32 = 4.0;

/// Where a brush touches the canvas once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
}

pub struct Line {
    /// Pixels of the canvas for one pixel of the screen.
    scale: f32,
    /// The pointer.
    hand: StrokePoint,
    /// Follows the hand smoothly.
    pen: StrokePoint,
    /// The curve is finished up to here, which is halfway to `pen`.
    end: StrokePoint,
    /// How far it is from the end of the line to the next mark.
    until_mark: f32,
}

/// Makes a mark from a point. Returns how far it is to the next one.
pub trait Tip: FnMut(&StrokePoint) -> f32 {}
impl<F: FnMut(&StrokePoint) -> f32> Tip for F {}

impl Line {
    /// The first mark comes at once, so a click makes a dot.
    pub fn new(first: StrokePoint, scale: f32, tip: &mut impl Tip) -> Self {
        Self { scale, hand: first, pen: first, end: first, until_mark: tip(&first) }
    }

    pub fn add(&mut self, point: StrokePoint, tip: &mut impl Tip) {
        let moved = self.hand.distance(&point);
        self.hand = point;
        if moved > 0.0 {
            let part = moved / (moved + TRAIL * self.scale);
            self.go_to(self.pen.towards(&point, part), tip);
        }
    }

    /// The button went up: the line catches up with the hand.
    pub fn finish(&mut self, tip: &mut impl Tip) {
        self.go_to(self.hand, tip);
        self.straight(self.pen, tip);
        // Pressing longer in one place can make a bigger dot.
        tip(&self.hand);
    }

    /// The curve goes from the middle of one piece to the middle of the next one.
    fn go_to(&mut self, next: StrokePoint, tip: &mut impl Tip) {
        let middle = self.pen.towards(&next, 0.5);
        if self.is_corner(&next) {
            self.straight(self.pen, tip);
            self.straight(middle, tip);
        } else {
            let (from, over) = (self.end, self.pen);
            let bend = [from.x - 2.0 * over.x + middle.x, from.y - 2.0 * over.y + middle.y];
            let bend = (bend[0] * bend[0] + bend[1] * bend[1]).sqrt();
            let pieces = (bend * 0.25 / CURVE_ERROR).sqrt().ceil().clamp(1.0, 64.0);
            for piece in 1..=pieces as u32 {
                let part = piece as f32 / pieces;
                let place = from.towards(&over, part).towards(&over.towards(&middle, part), part);
                self.straight(place, tip);
            }
        }
        self.pen = next;
    }

    fn is_corner(&self, next: &StrokePoint) -> bool {
        let before = [self.pen.x - self.end.x, self.pen.y - self.end.y];
        let after = [next.x - self.pen.x, next.y - self.pen.y];
        let length = |v: [f32; 2]| (v[0] * v[0] + v[1] * v[1]).sqrt();
        // `end` is only halfway, so the piece before is twice as long.
        let (a, b) = (length(before), length(after));
        let least = CORNER_SIDE * self.scale;
        // More than 60 degrees.
        2.0 * a >= least && b >= least && before[0] * after[0] + before[1] * after[1] < 0.5 * a * b
    }

    fn straight(&mut self, to: StrokePoint, tip: &mut impl Tip) {
        let length = self.end.distance(&to);
        let mut at = self.until_mark;
        while at <= length {
            at += tip(&self.end.towards(&to, at / length)).max(0.1);
        }
        self.until_mark = at - length;
        self.end = to;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(points: &[(f32, f32)], spacing: f32) -> Vec<StrokePoint> {
        let mut marks = Vec::new();
        let mut tip = |point: &StrokePoint| {
            marks.push(*point);
            spacing
        };
        let point = |i: usize| StrokePoint::mouse(points[i].0, points[i].1, i as f64);
        let mut line = Line::new(point(0), 1.0, &mut tip);
        for i in 1..points.len() {
            line.add(point(i), &mut tip);
        }
        line.finish(&mut tip);
        marks
    }

    #[test]
    fn a_click_is_a_dot() {
        let marks = draw(&[(5.0, 6.0)], 1.0);
        assert!(!marks.is_empty() && marks.iter().all(|m| (m.x, m.y) == (5.0, 6.0)));
    }

    #[test]
    fn marks_are_evenly_apart_and_reach_the_end() {
        let marks = draw(&[(0.0, 0.0), (7.0, 0.0), (11.0, 0.0), (50.0, 0.0), (90.5, 0.0)], 2.0);
        for (i, mark) in marks[..marks.len() - 1].iter().enumerate() {
            assert!((mark.x - 2.0 * i as f32).abs() < 0.001 && mark.y == 0.0, "{i}: {mark:?}");
        }
        assert_eq!(marks.last().unwrap().x, 90.5);
    }

    #[test]
    fn a_circle_stays_round() {
        // Quick: 24 points for a circle 400 pixels wide.
        let points: Vec<_> = (0..=48)
            .map(|i| (i as f32 / 24.0 * std::f32::consts::TAU).sin_cos())
            .map(|(sin, cos)| (300.0 + 200.0 * cos, 300.0 + 200.0 * sin))
            .collect();
        for mark in &draw(&points, 3.0)[40..] {
            let radius = (mark.x - 300.0).hypot(mark.y - 300.0);
            assert!((196.0..=200.5).contains(&radius), "{radius}");
        }
    }

    #[test]
    fn corners_stay_sharp() {
        let points: Vec<_> = (0..=10)
            .map(|i| (i as f32 * 20.0, 0.0))
            .chain((1..=10).map(|i| (200.0, i as f32 * 20.0)))
            .collect();
        let marks = draw(&points, 1.0);
        let nearest = marks.iter().map(|m| (m.x - 200.0).hypot(m.y)).fold(f32::MAX, f32::min);
        assert!(nearest < 2.5, "{nearest}");
    }

    #[test]
    fn the_steps_of_a_mouse_disappear() {
        // A slow line, one pixel to the right for each and one down for every third.
        let points: Vec<_> = (0..300).map(|i| (i as f32, (i / 3) as f32)).collect();
        for mark in &draw(&points, 1.0)[10..280] {
            // How far from the straight line through the middle of the steps.
            let off = (mark.x - 3.0 * mark.y - 1.0).abs() / 10f32.sqrt();
            assert!(off < 0.32, "{off}");
        }
    }
}
