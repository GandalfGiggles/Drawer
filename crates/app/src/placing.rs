//! What the hand can do with something that is lifted: move it, scale it at its handles, and turn
//! it from outside.

use std::f64::consts::PI;

use canvas::{Placement, View};
use render::Lifted;

/// How far from a handle the pointer may be, in points.
const NEAR: f64 = 12.0;
/// With `Shift` it turns in steps of 15 degrees.
const TURN: f64 = PI / 12.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grip {
    Whole,
    /// Which side it is, from left and top to right and bottom: -1, 0 or 1.
    Handle([f64; 2]),
    Outside,
}

const HANDLES: [[f64; 2]; 8] = [
    [-1.0, -1.0],
    [1.0, -1.0],
    [1.0, 1.0],
    [-1.0, 1.0],
    [0.0, -1.0],
    [1.0, 0.0],
    [0.0, 1.0],
    [-1.0, 0.0],
];

/// Where one of them was before anything was moved.
fn at_home([left, top, right, bottom]: [usize; 4], handle: [f64; 2]) -> [f64; 2] {
    let along = |from: usize, to: usize, side: f64| {
        (from + to) as f64 / 2.0 + side * (to - from) as f64 / 2.0
    };
    [along(left, right, handle[0]), along(top, bottom, handle[1])]
}

/// All handles, and their places in the drawing.
pub fn handles(lifted: &Lifted) -> [([f64; 2], [f64; 2]); 8] {
    let bounds = lifted.bounds;
    HANDLES.map(|handle| (handle, lifted.placement.put(bounds, at_home(bounds, handle))))
}

/// `place` is in the window. `scale` is how many of its pixels a point has.
pub fn grip(lifted: &Lifted, view: &View, window: [f64; 2], place: [f64; 2], scale: f64) -> Grip {
    let away = |there: [f64; 2]| {
        let there = view.to_window(there, window);
        (there[0] - place[0]).hypot(there[1] - place[1])
    };
    let near = handles(lifted).map(|(handle, there)| (handle, away(there)));
    let nearest = near.into_iter().min_by(|a, b| a.1.total_cmp(&b.1));
    let inside = {
        let [left, top, right, bottom] = lifted.bounds.map(|side| side as f64);
        let [x, y] = lifted.placement.back(lifted.bounds, view.to_canvas(place, window));
        (left..right).contains(&x) && (top..bottom).contains(&y)
    };
    match nearest {
        // Something tiny can still be moved: its middle is no handle.
        Some((handle, away)) if away < NEAR * scale && !(inside && away > small(&near)) => {
            Grip::Handle(handle)
        }
        _ if inside => Grip::Whole,
        _ => Grip::Outside,
    }
}

/// A third of the way between the two nearest opposite handles.
fn small(near: &[([f64; 2], f64); 8]) -> f64 {
    let across = |a: usize, b: usize| (near[a].1 + near[b].1) / 3.0;
    across(5, 7).min(across(4, 6))
}

/// `from` and `to` are places in the drawing where the hand began and is now. `even`: without
/// `Shift`, corners keep the shape, and it turns freely.
pub fn moved(lifted: &Lifted, grip: Grip, from: [f64; 2], to: [f64; 2], even: bool) -> Placement {
    let old = lifted.placement;
    let way = [to[0] - from[0], to[1] - from[1]];
    match grip {
        Grip::Whole => {
            let middle = [old.middle[0] + way[0], old.middle[1] + way[1]];
            Placement { middle, ..old }
        }
        Grip::Outside => {
            let direction =
                |place: [f64; 2]| (place[1] - old.middle[1]).atan2(place[0] - old.middle[0]);
            let angle = old.angle + direction(to) - direction(from);
            let angle = if even { angle } else { (angle / TURN).round() * TURN };
            Placement { angle: angle.rem_euclid(2.0 * PI), ..old }
        }
        Grip::Handle(handle) => {
            let bounds = lifted.bounds;
            let size = [bounds[2] - bounds[0], bounds[3] - bounds[1]].map(|side| side as f64);
            // The other side stays where it is.
            let anchor = old.put(bounds, at_home(bounds, handle.map(|side| -side)));
            let start = old.put(bounds, at_home(bounds, handle));
            let (sin, cos) = old.angle.sin_cos();
            let straight = |[x, y]: [f64; 2]| [cos * x + sin * y, cos * y - sin * x];
            let before = straight([start[0] - anchor[0], start[1] - anchor[1]]);
            let after = straight([start[0] + way[0] - anchor[0], start[1] + way[1] - anchor[1]]);
            let mut scale = old.scale;
            if even && handle[0] != 0.0 && handle[1] != 0.0 {
                let length = before[0] * before[0] + before[1] * before[1];
                let times = (before[0] * after[0] + before[1] * after[1]) / length.max(1e-12);
                scale = scale.map(|scale| scale * times);
            } else {
                for i in 0..2 {
                    if handle[i] != 0.0 {
                        scale[i] = after[i] * handle[i] / size[i];
                    }
                }
            }
            // At least a pixel, or it could never get bigger again.
            for i in 0..2 {
                let least = 1.0 / size[i];
                if scale[i].abs() < least {
                    scale[i] = least.copysign(old.scale[i]);
                }
            }
            let [x, y] = [0, 1].map(|i| handle[i] * size[i] * scale[i] / 2.0);
            let middle = [anchor[0] + cos * x - sin * y, anchor[1] + sin * x + cos * y];
            Placement { middle, scale, ..old }
        }
    }
}

#[cfg(test)]
mod tests {
    use canvas::Blend;

    use super::*;

    const WINDOW: [f64; 2] = [1000.0, 800.0];

    fn lifted(angle: f64) -> Lifted {
        let bounds = [100, 200, 300, 260];
        let placement = Placement { angle, ..Placement::at_home(bounds) };
        Lifted { bounds, first_tile: [0, 1], placement, opacity: 1.0, blend: Blend::Normal }
    }

    fn close(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-6
    }

    #[test]
    fn every_part_can_be_taken() {
        let view = View { middle: [200.0, 230.0], zoom: 2.0, angle: 0.3 };
        let lifted = lifted(0.5);
        let take = |place| grip(&lifted, &view, WINDOW, view.to_window(place, WINDOW), 1.0);
        for (handle, place) in handles(&lifted) {
            assert_eq!(take(place), Grip::Handle(handle));
        }
        assert_eq!(take([200.0, 230.0]), Grip::Whole);
        assert_eq!(take([200.0, 500.0]), Grip::Outside);
        // Seen from far away it is only a few pixels.
        let view = View { zoom: 0.05, ..view };
        assert_eq!(grip(&lifted, &view, WINDOW, [500.0, 400.0], 1.0), Grip::Whole);
    }

    #[test]
    fn the_opposite_side_stays() {
        for angle in [0.0, 0.7, 3.0] {
            let lifted = lifted(angle);
            let bounds = lifted.bounds;
            for (handle, from) in handles(&lifted) {
                for even in [true, false] {
                    let to = [from[0] + 31.0, from[1] - 17.0];
                    let placement = moved(&lifted, Grip::Handle(handle), from, to, even);
                    let other = at_home(bounds, handle.map(|side| -side));
                    assert!(close(
                        placement.put(bounds, other),
                        lifted.placement.put(bounds, other)
                    ));
                    let corner = handle[0] != 0.0 && handle[1] != 0.0;
                    if corner && !even {
                        assert!(close(placement.put(bounds, at_home(bounds, handle)), to));
                    }
                    if corner && even {
                        assert!((placement.scale[0] - placement.scale[1]).abs() < 1e-9);
                    }
                }
            }
        }
    }

    #[test]
    fn it_turns_with_the_hand() {
        let lifted = lifted(0.0);
        let turned = moved(&lifted, Grip::Outside, [400.0, 230.0], [200.0, 430.0], true);
        assert!((turned.angle - PI / 2.0).abs() < 1e-9);
        let stepped = moved(&lifted, Grip::Outside, [400.0, 230.0], [390.0, 285.0], false);
        assert!((stepped.angle - TURN).abs() < 1e-9);
    }
}
