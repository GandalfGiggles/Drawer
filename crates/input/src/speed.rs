//! Made-up pressure for a mouse: quick lines get thin, slow ones thick.

/// Half pressure at this speed, in points of the screen for each second.
const HALF_AT: f64 = 1200.0;
/// How quickly the pressure follows the speed, in seconds.
const FOLLOW: f64 = 0.045;
/// A line begins thin.
const FIRST: f64 = 0.15;
const LEAST: f64 = 0.08;

pub struct SpeedPressure {
    x: f64,
    y: f64,
    time: f64,
    pressure: f64,
}

impl SpeedPressure {
    /// The button went down here. Places are in points of the screen, so that the zoom makes no
    /// difference.
    pub fn new(x: f64, y: f64, time: f64) -> Self {
        Self { x, y, time, pressure: FIRST }
    }

    pub fn pressure(&self) -> f32 {
        self.pressure as f32
    }

    pub fn next(&mut self, x: f64, y: f64, time: f64) -> f32 {
        let past = time - self.time;
        // Too close together to say anything about speed. The next one will.
        if past >= 0.001 {
            let speed = (x - self.x).hypot(y - self.y) / past;
            let goal = (HALF_AT / (HALF_AT + speed)).max(LEAST);
            self.pressure += (goal - self.pressure) * (past / (past + FOLLOW));
            (self.x, self.y, self.time) = (x, y, time);
        }
        self.pressure()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pressure at the end of a line of half a second.
    fn after(speed: f64, every: f64) -> f32 {
        let mut pressure = SpeedPressure::new(0.0, 0.0, 0.0);
        let steps = (0.5 / every) as usize;
        (1..=steps)
            .map(|i| pressure.next(speed * every * i as f64, 0.0, every * i as f64))
            .last()
            .unwrap()
    }

    #[test]
    fn quick_is_thin() {
        let [slow, middle, quick] = [50.0, 1200.0, 6000.0].map(|speed| after(speed, 0.004));
        assert!(slow > 0.9 && (0.45..0.55).contains(&middle) && quick < 0.25);
    }

    #[test]
    fn slower_mice_feel_the_same() {
        assert!((after(1200.0, 0.001) - after(1200.0, 0.008)).abs() < 0.02);
    }

    #[test]
    fn a_line_begins_thin_and_a_long_press_is_a_full_dot() {
        let mut pressure = SpeedPressure::new(5.0, 5.0, 1.0);
        assert!(pressure.pressure() < 0.2);
        assert_eq!(pressure.next(5.0, 5.0, 1.0), pressure.pressure());
        assert!(pressure.next(5.0, 5.0, 1.4) > 0.8);
    }
}
