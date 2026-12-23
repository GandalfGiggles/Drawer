//! From the points of the hand to a line of marks.
//!
//! The line goes straight through every single point, exactly as the hand made it. Nothing is
//! smoothed, delayed or corrected. The user decided that: a drawing should show the hand.

use input::StrokePoint;

/// Where a brush touches the canvas once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    /// How much paint it leaves, from 0 to 1.
    pub flow: f32,
    /// How the tip is turned: cosine and sine.
    pub turn: [f32; 2],
}

pub struct Line {
    /// The line is finished up to here, which is where the hand was last.
    end: StrokePoint,
    /// How far it is from the end of the line to the next mark.
    until_mark: f32,
}

/// Makes a mark from a point. Returns how far it is to the next one.
pub trait Tip: FnMut(&StrokePoint) -> f32 {}
impl<F: FnMut(&StrokePoint) -> f32> Tip for F {}

impl Line {
    /// The first mark comes at once, so a click makes a dot.
    pub fn new(first: StrokePoint, tip: &mut impl Tip) -> Self {
        Self { end: first, until_mark: tip(&first) }
    }

    pub fn add(&mut self, point: StrokePoint, tip: &mut impl Tip) {
        let length = self.end.distance(&point);
        let mut at = self.until_mark;
        while at <= length && length > 0.0 {
            at += tip(&self.end.towards(&point, at / length)).max(0.1);
        }
        self.until_mark = at - length;
        self.end = point;
    }

    /// The button went up: a last mark, so that the line ends where the hand did.
    pub fn finish(&mut self, tip: &mut impl Tip) {
        tip(&self.end);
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
        let mut line = Line::new(point(0), &mut tip);
        for i in 1..points.len() {
            line.add(point(i), &mut tip);
        }
        line.finish(&mut tip);
        marks
    }

    #[test]
    fn a_click_is_a_dot() {
        let marks = draw(&[(5.0, 6.0), (5.0, 6.0)], 1.0);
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

    /// A shaky hand stays shaky.
    #[test]
    fn every_point_of_the_hand_is_on_the_line() {
        let shake = [0.0, 1.0, -1.0, 3.0, -2.0, 0.0, 1.0, 1.0, -4.0, 2.0];
        let points: Vec<_> =
            (0..100).map(|i| (i as f32 * 3.0, 50.0 + shake[i * 7 % shake.len()])).collect();
        let marks = draw(&points, 0.2);
        for (x, y) in points {
            let near = marks.iter().map(|m| (m.x - x).hypot(m.y - y)).fold(f32::MAX, f32::min);
            assert!(near <= 0.11, "{near} from {x}, {y}");
        }
    }

    #[test]
    fn the_line_is_never_behind_the_hand() {
        let mut last = StrokePoint::mouse(0.0, 0.0, 0.0);
        let mut tip = |point: &StrokePoint| {
            last = *point;
            0.5
        };
        let mut line = Line::new(StrokePoint::mouse(0.0, 0.0, 0.0), &mut tip);
        line.add(StrokePoint::mouse(100.0, 0.0, 1.0), &mut tip);
        assert!(last.x > 99.4);
    }
}
