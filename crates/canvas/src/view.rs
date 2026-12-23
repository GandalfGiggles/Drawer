//! Which part of a drawing is seen, how big and how it is turned.

/// Places in the window are in pixels of the screen, from the top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// The place of the drawing in the middle of the window.
    pub middle: [f64; 2],
    /// Pixels of the screen for one pixel of the drawing.
    pub zoom: f64,
    /// How far the drawing is turned, clockwise, in radians.
    pub angle: f64,
}

impl View {
    /// The place of the drawing that is seen at a place of the window.
    pub fn to_canvas(&self, place: [f64; 2], window: [f64; 2]) -> [f64; 2] {
        let (sin, cos) = self.angle.sin_cos();
        let x = (place[0] - window[0] / 2.0) / self.zoom;
        let y = (place[1] - window[1] / 2.0) / self.zoom;
        [self.middle[0] + cos * x + sin * y, self.middle[1] + cos * y - sin * x]
    }

    pub fn to_window(&self, place: [f64; 2], window: [f64; 2]) -> [f64; 2] {
        let (sin, cos) = self.angle.sin_cos();
        let x = (place[0] - self.middle[0]) * self.zoom;
        let y = (place[1] - self.middle[1]) * self.zoom;
        [window[0] / 2.0 + cos * x - sin * y, window[1] / 2.0 + cos * y + sin * x]
    }

    /// Shows this place of the drawing at this place of the window.
    pub fn holding(self, canvas: [f64; 2], place: [f64; 2], window: [f64; 2]) -> Self {
        let there = self.to_canvas(place, window);
        let middle = [0, 1].map(|i| self.middle[i] + canvas[i] - there[i]);
        Self { middle, ..self }
    }

    /// At 100% each pixel of the drawing lies exactly on one of the screen, which is crisper.
    pub fn crisp(self, window: [f64; 2]) -> Self {
        if self.zoom != 1.0 || self.angle != 0.0 {
            return self;
        }
        let corner = self.to_window([0.0; 2], window);
        self.holding([0.0; 2], corner.map(f64::round), window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: [f64; 2] = [1600.0, 901.0];

    fn close(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6
    }

    #[test]
    fn there_and_back() {
        let view = View { middle: [300.0, 200.0], zoom: 2.5, angle: 0.7 };
        assert!(close(view.to_window([300.0, 200.0], WINDOW), [800.0, 450.5]));
        for place in [[0.0, 0.0], [17.0, 900.0], [1599.0, 3.0]] {
            assert!(close(view.to_window(view.to_canvas(place, WINDOW), WINDOW), place));
        }
    }

    #[test]
    fn a_quarter_turn_goes_clockwise() {
        let view = View { middle: [0.0, 0.0], zoom: 1.0, angle: std::f64::consts::FRAC_PI_2 };
        // What was to the right is below now.
        assert!(close(view.to_window([10.0, 0.0], WINDOW), [800.0, 460.5]));
    }

    #[test]
    fn a_held_place_stays() {
        let view = View { middle: [5.0, 6.0], zoom: 0.3, angle: -2.0 };
        let held = view.holding([77.0, 88.0], [100.0, 700.0], WINDOW);
        assert!(close(held.to_canvas([100.0, 700.0], WINDOW), [77.0, 88.0]));
    }

    #[test]
    fn full_size_is_crisp() {
        let view = View { middle: [100.3, 50.7], zoom: 1.0, angle: 0.0 };
        let [x, y] = view.crisp(WINDOW).to_window([0.0, 0.0], WINDOW);
        assert!((x - x.round()).abs() < 1e-9 && (y - y.round()).abs() < 1e-9);
        assert!((x - 699.7).abs() <= 0.5 && (y - 399.8).abs() <= 0.5);
    }
}
