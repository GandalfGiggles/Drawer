//! The box that says what stays when the drawing is cropped.

use canvas::{Placement, View};
use render::Lifted;

use crate::placing::{self, Grip};

/// Left, top, right and bottom, in whole pixels of the drawing.
pub type Frame = [usize; 4];

/// The same handles as for what is moved.
fn as_lifted(frame: Frame) -> Lifted {
    Lifted {
        bounds: frame,
        first_tile: [0; 2],
        placement: Placement::at_home(frame),
        opacity: 1.0,
        blend: Default::default(),
    }
}

pub fn handles(frame: Frame) -> [[f64; 2]; 8] {
    placing::handles(&as_lifted(frame)).map(|(_, place)| place)
}

pub fn corners([left, top, right, bottom]: Frame) -> [[f64; 2]; 4] {
    [[left, top], [right, top], [right, bottom], [left, bottom]].map(|c| c.map(|v| v as f64))
}

pub fn everything(size: [u32; 2]) -> Frame {
    [0, 0, size[0] as usize, size[1] as usize]
}

/// `place` is in the window.
pub fn grip(
    frame: Frame,
    size: [u32; 2],
    view: &View,
    window: [f64; 2],
    place: [f64; 2],
    scale: f64,
) -> Grip {
    match placing::grip(&as_lifted(frame), view, window, place, scale, false) {
        // There is nowhere to move it to, so this makes a new one.
        Grip::Whole if frame == everything(size) => Grip::Outside,
        grip => grip,
    }
}

/// `from` and `to` are places in the drawing where the hand began and is now.
pub fn moved(old: Frame, grip: Grip, from: [f64; 2], to: [f64; 2], size: [u32; 2]) -> Frame {
    let mut new = old;
    for i in 0..2 {
        let side = f64::from(size[i]);
        let way = to[i] - from[i];
        let (low, high) = (old[i] as f64, old[i + 2] as f64);
        let (low, high) = match grip {
            Grip::Whole => {
                let way = way.clamp(-low, side - high);
                (low + way, high + way)
            }
            Grip::Handle(handle) if handle[i] < 0.0 => (low + way, high),
            Grip::Handle(handle) if handle[i] > 0.0 => (low, high + way),
            Grip::Handle(_) | Grip::Point(_) => (low, high),
            Grip::Outside => (from[i], to[i]),
        };
        // It can be pulled over its other side, but there is always a pixel in it.
        let inside = |v: f64| v.round().clamp(0.0, side) as usize;
        let (low, high) = (inside(low.min(high)), inside(low.max(high)));
        new[i] = low.min(size[i] as usize - 1);
        new[i + 2] = high.max(new[i] + 1);
    }
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_follows_the_hand_and_stays_inside() {
        let size = [1000, 800];
        let old = [100, 100, 300, 200];
        let pull = |grip, by: [f64; 2]| moved(old, grip, [0.0; 2], by, size);
        assert_eq!(pull(Grip::Whole, [10.4, -5.0]), [110, 95, 310, 195]);
        // At the edge it stops and keeps its size.
        assert_eq!(pull(Grip::Whole, [9999.0, -9999.0]), [800, 0, 1000, 100]);
        assert_eq!(pull(Grip::Handle([1.0, 0.0]), [50.0, 70.0]), [100, 100, 350, 200]);
        assert_eq!(pull(Grip::Handle([-1.0, -1.0]), [-500.0, 20.0]), [0, 120, 300, 200]);
        assert_eq!(pull(Grip::Handle([1.0, 0.0]), [-250.0, 0.0]), [50, 100, 100, 200]);
        assert_eq!(pull(Grip::Handle([1.0, 0.0]), [-200.0, 0.0]), [100, 100, 101, 200]);
        let new = |from, to| moved(old, Grip::Outside, from, to, size);
        assert_eq!(new([500.0, 600.0], [400.0, 700.0]), [400, 600, 500, 700]);
        assert_eq!(new([5000.0, 5000.0], [5000.0, 5000.0]), [999, 799, 1000, 800]);
    }
}
