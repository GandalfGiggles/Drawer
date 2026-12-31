//! What the hand can do with something that is lifted: move it, scale it at its handles, and turn
//! it from outside.

use std::f64::consts::PI;

use canvas::{Bend, Placement, View};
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
    /// One of the points that bend it.
    Point(usize),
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

/// The places of the points that bend it.
pub fn points(lifted: &Lifted) -> [[f64; 2]; 16] {
    std::array::from_fn(|i| lifted.placement.put_bent(lifted.bounds, Bend::home(i)))
}

/// Its edge as it is now, and the lines through the points between.
pub fn outline(lifted: &Lifted) -> (Vec<[f64; 2]>, Vec<Vec<[f64; 2]>>) {
    const SMOOTH: usize = 24;
    let put = |place| lifted.placement.put_bent(lifted.bounds, place);
    let along = |i: usize| i as f64 / SMOOTH as f64;
    let sides: [fn(f64) -> [f64; 2]; 4] =
        [|t| [t, 0.0], |t| [1.0, t], |t| [1.0 - t, 1.0], |t| [0.0, 1.0 - t]];
    let edge = sides.iter().flat_map(|side| (0..SMOOTH).map(move |i| put(side(along(i)))));
    let between = [1.0 / 3.0, 2.0 / 3.0].into_iter().flat_map(|at| {
        let across = (0..=SMOOTH).map(|i| put([along(i), at])).collect();
        [across, (0..=SMOOTH).map(|i| put([at, along(i)])).collect()]
    });
    (edge.collect(), between.collect())
}

/// `place` is in the window. `scale` is how many of its pixels a point has. `warp`: the points can
/// be taken, not the handles.
pub fn grip(
    lifted: &Lifted,
    view: &View,
    window: [f64; 2],
    place: [f64; 2],
    scale: f64,
    warp: bool,
) -> Grip {
    let away = |there: [f64; 2]| {
        let there = view.to_window(there, window);
        (there[0] - place[0]).hypot(there[1] - place[1])
    };
    if warp {
        let near = points(lifted).map(away).into_iter().enumerate();
        if let Some((point, _)) =
            near.min_by(|a, b| a.1.total_cmp(&b.1)).filter(|p| p.1 < NEAR * scale)
        {
            return Grip::Point(point);
        }
    }
    let near = handles(lifted).map(|(handle, there)| (handle, away(there)));
    let nearest = near.into_iter().min_by(|a, b| a.1.total_cmp(&b.1));
    let inside = {
        let [left, top, right, bottom] = lifted.bounds.map(|side| side as f64);
        let [x, y] = lifted.placement.back(lifted.bounds, view.to_canvas(place, window));
        let bend = &lifted.placement.bend;
        if bend.is_none() {
            (left..right).contains(&x) && (top..bottom).contains(&y)
        } else {
            let place = [(x - left) / (right - left), (y - top) / (bottom - top)];
            let found = bend.back().at(place.map(|v| v as f32));
            found.is_some_and(|(from, _)| from.iter().all(|at| (0.0..1.0).contains(at)))
        }
    };
    match nearest {
        // Something tiny can still be moved: its middle is no handle.
        Some((handle, away))
            if !warp && away < NEAR * scale && !(inside && away > small(&near)) =>
        {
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
        Grip::Point(point) => {
            let bounds = lifted.bounds;
            let [from, to] = [from, to].map(|place| old.back(bounds, place));
            let mut bend = old.bend;
            for i in 0..2 {
                bend.0[point][i] += (to[i] - from[i]) / (bounds[i + 2] - bounds[i]) as f64;
            }
            Placement { bend, ..old }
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

/// Moved by whole pixels of the drawing. `by` says how many, and to which side as it is seen.
pub fn nudged(old: Placement, view: &View, window: [f64; 2], by: [i32; 2]) -> Placement {
    // Turned a little, it still goes straight along the pixels. At half a quarter both ways are as
    // near. Which one it is must not be up to rounding, or Right and Down could go the same way.
    let quarter = PI / 2.0;
    let view = View { angle: (view.angle / quarter).round() * quarter, ..*view };
    let [from, to] = [[0; 2], by].map(|place| view.to_canvas(place.map(f64::from), window));
    let way = [to[0] - from[0], to[1] - from[1]];
    let i = usize::from(way[1].abs() > way[0].abs());
    let far = f64::from(by[0].abs().max(by[1].abs()));
    let mut middle = old.middle;
    middle[i] += far.copysign(way[i]);
    Placement { middle, ..old }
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
        let view = View { middle: [200.0, 230.0], zoom: 2.0, angle: 0.3, mirrored: false };
        let lifted = lifted(0.5);
        let take = |place| grip(&lifted, &view, WINDOW, view.to_window(place, WINDOW), 1.0, false);
        for (handle, place) in handles(&lifted) {
            assert_eq!(take(place), Grip::Handle(handle));
        }
        assert_eq!(take([200.0, 230.0]), Grip::Whole);
        assert_eq!(take([200.0, 500.0]), Grip::Outside);
        // Seen from far away it is only a few pixels.
        let view = View { zoom: 0.05, ..view };
        assert_eq!(grip(&lifted, &view, WINDOW, [500.0, 400.0], 1.0, false), Grip::Whole);
    }

    #[test]
    fn points_go_with_the_hand() {
        let view = View { middle: [200.0, 230.0], zoom: 2.0, angle: 0.3, mirrored: false };
        let mut lifted = lifted(0.5);
        lifted.placement.scale = [1.5, -1.0];
        for point in 0..16 {
            let from = points(&lifted)[point];
            let there = view.to_window(from, WINDOW);
            assert_eq!(grip(&lifted, &view, WINDOW, there, 1.0, true), Grip::Point(point));
            let to = [from[0] + 11.0, from[1] - 7.0];
            lifted.placement = moved(&lifted, Grip::Point(point), from, to, true);
            assert!(close(points(&lifted)[point], to));
        }
        // All were moved by the same, so nothing is bent.
        let middle = lifted.placement.put_bent(lifted.bounds, [0.5, 0.5]);
        assert!(close(middle, [211.0, 223.0]));
        let inside = view.to_window([middle[0] + 5.0, middle[1]], WINDOW);
        assert_eq!(grip(&lifted, &view, WINDOW, inside, 1.0, true), Grip::Whole);
        assert_eq!(grip(&lifted, &view, WINDOW, [0.0, 0.0], 1.0, true), Grip::Outside);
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
    fn keys_move_it_to_the_side_that_is_seen() {
        let old =
            Placement { middle: [10.5, 20.5], scale: [1.0, 2.0], angle: 0.4, bend: Bend::NONE };
        for (angle, mirrored, way) in [
            (0.0, false, [3.0, 0.0]),
            (0.0, true, [-3.0, 0.0]),
            (0.3, false, [3.0, 0.0]),
            (PI / 2.0, false, [0.0, -3.0]),
            (PI / 2.0, true, [0.0, -3.0]),
            (PI, false, [-3.0, 0.0]),
        ] {
            let view = View { middle: [200.0, 230.0], zoom: 0.37, angle, mirrored };
            let new = nudged(old, &view, WINDOW, [3, 0]);
            let middle = [old.middle[0] + way[0], old.middle[1] + way[1]];
            assert_eq!(new, Placement { middle, ..old }, "{angle} {mirrored}");
            // On the screen it really goes to the right.
            let [from, to] = [old, new].map(|piece| view.to_window(piece.middle, WINDOW));
            assert!(to[0] - from[0] > (to[1] - from[1]).abs());
        }
    }

    #[test]
    fn at_half_a_quarter_right_and_down_still_go_two_ways() {
        let old = Placement { middle: [10.5, 20.5], ..lifted(0.0).placement };
        for steps in [3, 9, 15, 21] {
            // The wheel turns the view step by step, and the sum is never exact.
            let angle = (0..steps).fold(0.0, |angle, _| angle + TURN);
            for middle in [[200.0, 230.0], [640.5, 400.0], [850.0, 600.0], [33.0, 1.5]] {
                for mirrored in [false, true] {
                    let view = View { middle, zoom: 0.37, angle, mirrored };
                    let [right, down] = [[1, 0], [0, 1]].map(|by| {
                        let new = nudged(old, &view, WINDOW, by).middle;
                        [0, 1].map(|i| new[i] != old.middle[i])
                    });
                    assert_ne!(right, down, "{steps} {middle:?} {mirrored}");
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
