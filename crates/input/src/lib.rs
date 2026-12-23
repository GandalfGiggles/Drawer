//! What a mouse or a pen says, in one shared form.

mod speed;

pub use speed::SpeedPressure;

/// What a pen says besides its place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pen {
    /// 0 is no pressure, 1 is as hard as it goes.
    pub pressure: f32,
    /// As in `StrokePoint`.
    pub tilt: [f32; 2],
    /// It is held the wrong way round, with the eraser down.
    pub eraser: bool,
}

/// How hard the pen seems to press for a light or a firm hand. With `firmness` 0 it is what the
/// tablet says. Below, down to -1, a light touch is enough. Above, up to 1, it takes more.
pub fn feel(pressure: f32, firmness: f32) -> f32 {
    pressure.clamp(0.0, 1.0).powf((1.5 * firmness).exp2())
}

/// One place of a stroke. Every device gives all of it, also a mouse, so that brushes never
/// need to know what is in the hand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrokePoint {
    /// In pixels of the canvas, with fractions. 0, 0 is the top left corner of the drawing.
    pub x: f32,
    pub y: f32,
    /// In seconds, counted from any moment that stays the same during a stroke.
    pub time: f64,
    /// 0 is no pressure, 1 is as hard as it goes.
    pub pressure: f32,
    /// How far the pen leans to the right and towards the user, in degrees. 0, 0 is upright.
    pub tilt: [f32; 2],
}

impl StrokePoint {
    /// A mouse always presses fully and stands upright.
    pub fn mouse(x: f32, y: f32, time: f64) -> Self {
        Self { x, y, time, pressure: 1.0, tilt: [0.0; 2] }
    }

    /// A place between two others: 0 is `self`, 1 is `other`.
    pub fn towards(&self, other: &Self, part: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * part;
        Self {
            x: mix(self.x, other.x),
            y: mix(self.y, other.y),
            time: self.time + (other.time - self.time) * f64::from(part),
            pressure: mix(self.pressure, other.pressure),
            tilt: [mix(self.tilt[0], other.tilt[0]), mix(self.tilt[1], other.tilt[1])],
        }
    }

    pub fn distance(&self, other: &Self) -> f32 {
        let (x, y) = (other.x - self.x, other.y - self.y);
        (x * x + y * y).sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_light_hand_gets_more_and_a_firm_one_less() {
        for firmness in [-1.0, 0.0, 0.5, 1.0] {
            assert_eq!((feel(0.0, firmness), feel(1.0, firmness)), (0.0, 1.0));
            assert!(feel(0.3, firmness) < feel(0.31, firmness));
        }
        assert_eq!(feel(0.3, 0.0), 0.3);
        assert!(feel(0.3, -1.0) > 0.6 && feel(0.3, 1.0) < 0.05);
    }
}
