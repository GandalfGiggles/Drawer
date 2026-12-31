//! Zooming, turning and moving the view, smoothly.

use std::time::Instant;

use canvas::View;

const LEAST_ZOOM: f64 = 0.01;
const MOST_ZOOM: f64 = 64.0;
/// After this many seconds two thirds of the way are done.
const EASE: f64 = 0.045;
/// Free space around a drawing that fits into the window.
const FIT: f64 = 0.95;
/// After turning with the fingers, a drawing this near to straight becomes exactly so.
const NEARLY_STRAIGHT: f64 = std::f64::consts::PI / 60.0;

pub struct Motion {
    now: View,
    goal: View,
    /// While zooming and turning, this place of the drawing stays at this place of the window.
    hold: Option<([f64; 2], [f64; 2])>,
    /// When the view moved last. `None`: it stands still.
    last: Option<Instant>,
}

impl Motion {
    pub fn new() -> Self {
        let view = View { middle: [0.0; 2], zoom: 1.0, angle: 0.0, mirrored: false };
        Self { now: view, goal: view, hold: None, last: None }
    }

    pub fn view(&self) -> View {
        self.now
    }

    pub fn is_moving(&self) -> bool {
        self.last.is_some()
    }

    /// Goes there at once.
    pub fn jump(&mut self, view: View, window: [f64; 2]) {
        self.now = view.crisp(window);
        self.goal = self.now;
        (self.hold, self.last) = (None, None);
    }

    /// Exchanges left and right around a place of the window, at once. What is still on its way
    /// goes on.
    pub fn mirror(&mut self, around: [f64; 2], window: [f64; 2]) {
        if !self.is_moving() {
            return self.jump(self.now.in_mirror(around, window), window);
        }
        for view in [&mut self.now, &mut self.goal] {
            *view = view.in_mirror(around, window);
        }
        if let Some((_, place)) = &mut self.hold {
            place[0] = 2.0 * around[0] - place[0];
        }
    }

    /// Stays where it is now, such as when a stroke begins.
    pub fn stop(&mut self) {
        self.goal = self.now;
        (self.hold, self.last) = (None, None);
    }

    /// Both have to be in a mirror, or none of them.
    pub fn glide(&mut self, view: View, now: Instant) {
        // The shorter way around.
        let turns = ((view.angle - self.now.angle) / std::f64::consts::TAU).round();
        self.goal = View { angle: view.angle - turns * std::f64::consts::TAU, ..view };
        self.hold = None;
        self.last.get_or_insert(now);
    }

    pub fn zoom_by(&mut self, times: f64, place: [f64; 2], window: [f64; 2], now: Instant) {
        self.goal.zoom = (self.goal.zoom * times).clamp(LEAST_ZOOM, MOST_ZOOM);
        self.hold_at(place, window, now);
    }

    pub fn turn_by(&mut self, angle: f64, place: [f64; 2], window: [f64; 2], now: Instant) {
        self.goal.angle += angle;
        // A drawing that is as good as straight should be straight.
        let quarter = std::f64::consts::FRAC_PI_2;
        let straight = (self.goal.angle / quarter).round() * quarter;
        if (self.goal.angle - straight).abs() < 0.002 {
            self.goal.angle = straight;
        }
        self.hold_at(place, window, now);
    }

    fn hold_at(&mut self, place: [f64; 2], window: [f64; 2], now: Instant) {
        self.hold = Some((self.now.to_canvas(place, window), place));
        self.last.get_or_insert(now);
    }

    /// Moves the drawing with the hand, by so many pixels of the window.
    pub fn drag(&mut self, by: [f64; 2], window: [f64; 2]) {
        self.stop();
        let middle = window.map(|side| side / 2.0);
        let held = self.now.to_canvas(middle, window);
        let view = self.now.holding(held, [middle[0] + by[0], middle[1] + by[1]], window);
        // Not `jump`: rounding every small step to whole pixels would eat slow movements.
        (self.now, self.goal) = (view, view);
    }

    /// Turns the drawing with the hand, at once.
    pub fn twist(&mut self, angle: f64, around: [f64; 2], window: [f64; 2]) {
        self.stop();
        let held = self.now.to_canvas(around, window);
        let view = View { angle: self.now.angle + angle, ..self.now };
        self.now = view.holding(held, around, window);
        self.goal = self.now;
    }

    /// What two fingers on a trackpad do, at once: the drawing moves by so many pixels of the
    /// window and gets `times` as big around a place of it. A turn that is still on its way,
    /// such as to straight, goes on.
    pub fn fingers(&mut self, by: [f64; 2], times: f64, around: [f64; 2], window: [f64; 2]) {
        let (angle, last) = (self.goal.angle, self.last);
        self.stop();
        let held = self.now.to_canvas(around, window);
        let zoom = (self.now.zoom * times).clamp(LEAST_ZOOM, MOST_ZOOM);
        let to = [around[0] + by[0], around[1] + by[1]];
        self.now = View { zoom, ..self.now }.holding(held, to, window);
        self.goal = self.now;
        if angle != self.now.angle {
            (self.goal.angle, self.hold, self.last) = (angle, Some((held, to)), last);
        }
    }

    /// When the fingers stop turning: a drawing that is nearly straight glides there, around a
    /// place of the window.
    pub fn straighten(&mut self, around: [f64; 2], window: [f64; 2], now: Instant) {
        let quarter = std::f64::consts::FRAC_PI_2;
        // Adding 0 makes "-0" into "0", which the panels would show.
        let straight = (self.goal.angle / quarter).round() * quarter + 0.0;
        if self.goal.angle != straight && (self.goal.angle - straight).abs() <= NEARLY_STRAIGHT {
            self.goal.angle = straight;
            self.hold_at(around, window, now);
        }
    }

    /// Goes on with the way to the goal.
    pub fn advance(&mut self, now: Instant, window: [f64; 2]) {
        let Some(last) = self.last else { return };
        let past = now.saturating_duration_since(last).as_secs_f64();
        let part = 1.0 - (-past / EASE).exp();
        let ratio = (self.goal.zoom / self.now.zoom).ln();
        let turn = self.goal.angle - self.now.angle;
        let mut view = View {
            zoom: self.now.zoom * (ratio * part).exp(),
            angle: self.now.angle + turn * part,
            ..self.now
        };
        let far = match self.hold {
            Some((canvas, place)) => {
                view = view.holding(canvas, place, window);
                0.0
            }
            None => {
                let way = [0, 1].map(|i| self.goal.middle[i] - self.now.middle[i]);
                view.middle = [0, 1].map(|i| self.now.middle[i] + way[i] * part);
                way[0].hypot(way[1]) * self.now.zoom * (1.0 - part)
            }
        };
        self.last = Some(now);
        let rest = (ratio.abs() + turn.abs()) * (1.0 - part);
        if rest < 0.0005 && far < 0.2 {
            let goal = match self.hold {
                Some((canvas, place)) => {
                    View { middle: view.middle, ..self.goal }.holding(canvas, place, window)
                }
                None => self.goal,
            };
            self.jump(goal, window);
        } else {
            self.now = view;
        }
    }
}

/// The view that shows a whole drawing, straight, in a part of the window: left, top, right and
/// bottom.
pub fn fit(size: [u32; 2], region: [f64; 4], window: [f64; 2], mirrored: bool) -> View {
    let size = size.map(f64::from);
    let [left, top, right, bottom] = region;
    let zoom = ((right - left) / size[0]).min((bottom - top) / size[1]) * FIT;
    let zoom = zoom.clamp(LEAST_ZOOM, MOST_ZOOM);
    let middle = size.map(|side| side / 2.0);
    let view = View { middle, zoom, angle: 0.0, mirrored };
    view.holding(middle, [(left + right) / 2.0, (top + bottom) / 2.0], window)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const WINDOW: [f64; 2] = [1000.0, 800.0];

    fn run(motion: &mut Motion, start: Instant) -> usize {
        let frames = (1..).find(|i| {
            motion.advance(start + Duration::from_millis(6 * i), WINDOW);
            !motion.is_moving()
        });
        frames.unwrap() as usize
    }

    #[test]
    fn zooming_keeps_the_place_under_the_pointer() {
        let start = Instant::now();
        let mut motion = Motion::new();
        let place = [900.0, 100.0];
        let under = motion.view().to_canvas(place, WINDOW);
        motion.zoom_by(3.0, place, WINDOW, start);
        motion.turn_by(0.5, place, WINDOW, start);
        for i in 1..200 {
            motion.advance(start + Duration::from_millis(6 * i), WINDOW);
            let now = motion.view().to_canvas(place, WINDOW);
            assert!((now[0] - under[0]).hypot(now[1] - under[1]) < 1e-6);
        }
        assert!(!motion.is_moving());
        assert_eq!((motion.view().zoom, motion.view().angle), (3.0, 0.5));
    }

    #[test]
    fn a_whole_drawing_fits_between_the_panels() {
        let region = [0.0, 40.0, 1000.0, 770.0];
        let start = Instant::now();
        let mut motion = Motion::new();
        motion.turn_by(6.0, [0.0; 2], WINDOW, start);
        run(&mut motion, start);
        motion.glide(fit([4000, 3000], region, WINDOW, false), start);
        let frames = run(&mut motion, start);
        assert!((10..100).contains(&frames), "{frames}");
        let view = motion.view();
        // Turned on to the nearest straight position, not all the way back.
        assert!((view.angle - std::f64::consts::TAU).abs() < 1e-9);
        for corner in [[0.0, 0.0], [4000.0, 3000.0]] {
            let [x, y] = view.to_window(corner, WINDOW);
            assert!((0.0..=1000.0).contains(&x) && (40.0..=770.0).contains(&y));
        }
    }

    fn close(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6
    }

    #[test]
    fn fingers_move_and_zoom_at_once() {
        let mut motion = Motion::new();
        let place = [700.0, 100.0];
        let under = motion.view().to_canvas(place, WINDOW);
        motion.fingers([30.0, -10.0], 1.0, place, WINDOW);
        assert!(close(motion.view().to_window(under, WINDOW), [730.0, 90.0]));
        assert_eq!((motion.view().zoom, motion.view().angle), (1.0, 0.0));
        let under = motion.view().to_canvas(place, WINDOW);
        motion.fingers([0.0; 2], 3.0, place, WINDOW);
        assert!(close(motion.view().to_window(under, WINDOW), place));
        assert_eq!(motion.view().zoom, 3.0);
        assert!(!motion.is_moving());
        // Never smaller or bigger than the wheel goes.
        for (times, zoom) in [(1e9, MOST_ZOOM), (1e-9, LEAST_ZOOM)] {
            motion.fingers([0.0; 2], times, place, WINDOW);
            assert_eq!(motion.view().zoom, zoom);
        }
    }

    #[test]
    fn only_a_nearly_straight_drawing_becomes_straight() {
        let start = Instant::now();
        let place = [900.0, 100.0];
        let quarter = 90.0_f64;
        for (from, to) in [
            (2.9, 0.0),
            (-2.9, 0.0),
            (3.1, 3.1),
            (-3.1, -3.1),
            (quarter - 2.0, quarter),
            (-quarter - 2.9, -quarter),
            (2.0 * quarter + 1.0, 2.0 * quarter),
            (quarter - 5.0, quarter - 5.0),
            (45.0, 45.0),
        ] {
            let mut motion = Motion::new();
            // Not at 100%, where a straight view is moved to whole pixels.
            motion.fingers([0.0; 2], 2.0, place, WINDOW);
            motion.twist(f64::to_radians(from), place, WINDOW);
            let under = motion.view().to_canvas(place, WINDOW);
            motion.straighten(place, WINDOW, start);
            if motion.is_moving() {
                run(&mut motion, start);
            }
            let view = motion.view();
            assert!((view.angle.to_degrees() - to).abs() < 1e-9, "{from} {}", view.angle);
            assert!(close(view.to_canvas(place, WINDOW), under), "{from}");
        }
        // And "0" is not "-0", which the panels would show.
        let mut motion = Motion::new();
        motion.twist(-0.001, place, WINDOW);
        motion.straighten(place, WINDOW, start);
        run(&mut motion, start);
        assert!(motion.view().angle.is_sign_positive());
    }

    #[test]
    fn a_turn_to_straight_goes_on_while_the_fingers_move_on() {
        let start = Instant::now();
        let place = [200.0, 500.0];
        let mut motion = Motion::new();
        motion.twist(f64::to_radians(2.0), place, WINDOW);
        motion.straighten(place, WINDOW, start);
        motion.advance(start + Duration::from_millis(6), WINDOW);
        assert!(motion.view().angle > 0.0);
        let under = motion.view().to_canvas(place, WINDOW);
        motion.fingers([40.0, 0.0], 1.5, place, WINDOW);
        assert!(motion.is_moving());
        run(&mut motion, start);
        let view = motion.view();
        assert_eq!((view.angle, view.zoom), (0.0, 1.5));
        assert!(close(view.to_window(under, WINDOW), [240.0, 500.0]));
    }

    #[test]
    fn in_a_mirror_everything_goes_on_the_other_way_round() {
        let start = Instant::now();
        let (around, place) = ([400.0, 300.0], [900.0, 100.0]);
        let mut plain = Motion::new();
        plain.zoom_by(3.0, place, WINDOW, start);
        plain.turn_by(0.5, place, WINDOW, start);
        plain.advance(start + Duration::from_millis(20), WINDOW);
        let mut other = Motion { hold: plain.hold, ..plain };
        other.mirror(around, WINDOW);
        let flipped = |[x, y]: [f64; 2]| [2.0 * around[0] - x, y];
        for i in 0..200 {
            let now = start + Duration::from_millis(20 + 6 * i);
            plain.advance(now, WINDOW);
            other.advance(now, WINDOW);
            for corner in [[0.0, 0.0], [400.0, 0.0], [70.0, 300.0]] {
                let there = plain.view().to_window(corner, WINDOW);
                assert!(close(other.view().to_window(corner, WINDOW), flipped(there)));
            }
        }
        assert!(!other.is_moving() && other.view().mirrored);
        // Turning goes the same way for the eye.
        plain.twist(0.2, place, WINDOW);
        other.twist(-0.2, flipped(place), WINDOW);
        let there = plain.view().to_window([5.0, 6.0], WINDOW);
        assert!(close(other.view().to_window([5.0, 6.0], WINDOW), flipped(there)));
        // And the whole drawing still fits.
        let view = fit([4000, 3000], [0.0, 40.0, 1000.0, 770.0], WINDOW, true);
        let [x, _] = view.to_window([0.0, 0.0], WINDOW);
        assert!(x > 900.0 && x <= 1000.0, "{x}");
    }

    #[test]
    fn slow_dragging_is_not_rounded_away() {
        let mut motion = Motion::new();
        for _ in 0..100 {
            motion.drag([0.3, 0.0], WINDOW);
        }
        assert!((motion.view().middle[0] + 30.0).abs() < 1e-6);
    }
}
