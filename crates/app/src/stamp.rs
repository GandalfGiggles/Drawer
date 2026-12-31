//! Makes the tip of a brush out of any picture.

use brush::Tip;
use canvas::{Document, pixel_parts};

/// What is bigger is made smaller first. Enough for a tip, also if it is only a part of the
/// picture.
const LONGEST: usize = 1024;
/// So much ink is there at least where the shape begins. Less can be dirt or noise.
const LEAST: f32 = 0.06;
const SIDE: usize = Tip::SIDE;
/// Nothing is painted at the border of a tip.
const INSIDE: usize = SIDE - 4;

/// Where the tip leaves paint, from 0 to 255: where the picture is not see-through, or where it is
/// dark. If its border is dark, where it is light. `None`, if there is no shape in it.
pub fn tip_of(picture: &Document) -> Option<Vec<u8>> {
    let (gray, wide) = small(picture);
    let ink = ink_of(&gray, wide);
    let high = ink.len() / wide;
    let there = |x: usize, y: usize| ink[y * wide + x] > LEAST;
    // The shape fills the tip, however much space is around it in the picture.
    let rows: Vec<_> = (0..high).filter(|&y| (0..wide).any(|x| there(x, y))).collect();
    let columns: Vec<_> = (0..wide).filter(|&x| (0..high).any(|y| there(x, y))).collect();
    let (left, right) = (*columns.first()?, columns.last()? + 1);
    let (top, bottom) = (*rows.first()?, rows.last()? + 1);
    let size = [right - left, bottom - top];
    let scale = INSIDE as f32 / size[0].max(size[1]) as f32;
    let corner = size.map(|side| (SIDE as f32 - side as f32 * scale) / 2.0);
    let mut tip = vec![0; SIDE * SIDE];
    for (i, to) in tip.iter_mut().enumerate() {
        // The part of the picture that this pixel covers.
        let part = |place: usize, axis: usize, begin: usize| {
            let from = (place as f32 - corner[axis]) / scale;
            [from, from + 1.0 / scale].map(|v| v + begin as f32)
        };
        let (x, y) = (part(i % SIDE, 0, left), part(i / SIDE, 1, top));
        let within = |place: usize, begin: usize, end: usize| (begin..end).contains(&place);
        let color = average(x, y, |x, y| {
            let inside = within(x, left, right) && within(y, top, bottom);
            if inside { ink[y * wide + x] } else { 0.0 }
        });
        *to = (color * 255.0).round() as u8;
    }
    Some(tip)
}

/// How bright the picture is on white, and how much of it is there, for each pixel. Also how wide
/// it is.
fn small(picture: &Document) -> (Vec<[f32; 2]>, usize) {
    let size = [picture.width() as usize, picture.height() as usize];
    let step = size[0].max(size[1]).div_ceil(LONGEST);
    let [wide, high] = size.map(|side| side.div_ceil(step));
    let mut sums = vec![[0.0_f32; 3]; wide * high];
    let tiles = &picture.layers[0].tiles;
    for y in 0..size[1] {
        for x in 0..size[0] {
            let [r, g, b, a] = pixel_parts(tiles.pixel(x, y)).map(f32::from);
            let a = a / 255.0;
            // As bright as it looks, without going over to light and back.
            let bright = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
            let sum = &mut sums[y / step * wide + x / step];
            *sum = [sum[0] + bright * a + 1.0 - a, sum[1] + a, sum[2] + 1.0];
        }
    }
    (
        sums.into_iter().map(|[bright, there, count]| [bright, there].map(|v| v / count)).collect(),
        wide,
    )
}

fn ink_of(gray: &[[f32; 2]], wide: usize) -> Vec<f32> {
    let clear = gray.iter().filter(|[_, there]| *there < 0.5).count();
    if clear * 100 > gray.len() {
        // Cut out already. Dark parts of it paint more than light ones, but the whole shape is
        // there, and the darkest part paints fully.
        let bright = gray.iter().filter(|[_, there]| *there > 0.9).map(|[bright, _]| *bright);
        let darkest = 1.0 - bright.fold(1.0, f32::min);
        return gray
            .iter()
            .map(|&[bright, there]| {
                let dark = if darkest < 0.05 { 1.0 } else { (1.0 - bright) / darkest };
                (there * 0.4 + dark.min(there) * 0.6).clamp(0.0, 1.0)
            })
            .collect();
    }
    // The paper is what is around the shape.
    let high = gray.len() / wide;
    let edge = |i: usize| {
        let (x, y) = (i % wide, i / wide);
        x == 0 || y == 0 || x == wide - 1 || y == high - 1
    };
    let mut border: Vec<_> =
        gray.iter().enumerate().filter(|(i, _)| edge(*i)).map(|(_, [bright, _])| *bright).collect();
    border.sort_by(f32::total_cmp);
    let paper = border[border.len() / 2];
    let side = if paper < 0.5 { 1.0 } else { -1.0 };
    let far = gray.iter().map(|[bright, _]| (bright - paper) * side).fold(0.0, f32::max);
    if far < 0.05 {
        return vec![0.0; gray.len()];
    }
    // Paper on a photo is never quite even.
    let far = |bright: f32| ((bright - paper) * side / far - LEAST) / (1.0 - LEAST);
    gray.iter().map(|[bright, _]| far(*bright).clamp(0.0, 1.0)).collect()
}

/// The average of a part of a picture.
fn average(
    [left, right]: [f32; 2],
    [top, bottom]: [f32; 2],
    at: impl Fn(usize, usize) -> f32,
) -> f32 {
    let pixels = |from: f32, to: f32| from.max(0.0) as usize..to.max(0.0).ceil() as usize;
    let cover = |place: usize, from: f32, to: f32| {
        (to.min(place as f32 + 1.0) - from.max(place as f32)).max(0.0)
    };
    let mut sum = 0.0;
    for y in pixels(top, bottom) {
        for x in pixels(left, right) {
            sum += at(x, y) * cover(x, left, right) * cover(y, top, bottom);
        }
    }
    sum / ((right - left) * (bottom - top))
}

#[cfg(test)]
mod tests {
    use canvas::{TILE, Tile, pixel};

    use super::*;

    fn picture([wide, high]: [u32; 2], color: impl Fn(u32, u32) -> [u8; 4]) -> Document {
        let mut document = Document::new(wide, high).unwrap();
        let tiles = &mut document.layers[0].tiles;
        for index in 0..tiles.len() {
            let (column, row) = tiles.place(index);
            let mut tile = Tile::empty();
            for (i, to) in Tile::change(&mut tile).iter_mut().enumerate() {
                let (x, y) = (column * TILE + i % TILE, row * TILE + i / TILE);
                if x < wide as usize && y < high as usize {
                    *to = pixel(color(x as u32, y as u32));
                }
            }
            tiles.set(index, Some(tile));
        }
        document
    }

    fn at(tip: &[u8], x: usize, y: usize) -> u8 {
        tip[y * SIDE + x]
    }

    /// A bar that lies in a corner, twice as wide as high.
    fn bar(x: u32, y: u32) -> bool {
        (20..220).contains(&x) && (30..130).contains(&y)
    }

    #[test]
    fn a_shape_fills_the_tip_on_any_paper() {
        let clear = |x, y| if bar(x, y) { [250, 250, 250, 255] } else { [0; 4] };
        let on_white = |x, y| if bar(x, y) { [0, 0, 0, 255] } else { [240, 238, 230, 255] };
        let on_black = |x, y| if bar(x, y) { [255, 255, 255, 255] } else { [9, 9, 9, 255] };
        let tips = [
            tip_of(&picture([900, 700], clear)),
            tip_of(&picture([900, 700], on_white)),
            tip_of(&picture([900, 700], on_black)),
            // So big that it is made smaller first.
            tip_of(&picture([2300, 400], on_white)),
        ];
        for (i, tip) in tips.into_iter().enumerate() {
            let tip = tip.unwrap();
            // From side to side, and half as high, in the middle.
            for (x, y) in [(128, 128), (6, 128), (249, 128), (128, 70), (128, 185)] {
                assert!(at(&tip, x, y) > 250, "{i}: {x} {y} is {}", at(&tip, x, y));
            }
            for (x, y) in [(128, 58), (128, 197), (0, 128), (255, 128)] {
                assert!(at(&tip, x, y) < 6, "{i}: {x} {y} is {}", at(&tip, x, y));
            }
        }
    }

    #[test]
    fn grays_stay_between_and_nothing_is_upside_down() {
        let shape = |x: u32, y: u32| match (x, y) {
            (50..100, 50..100) => [0, 0, 0, 255],
            (50..100, 100..150) => [128, 128, 128, 255],
            _ => [255; 4],
        };
        let tip = tip_of(&picture([200, 200], shape)).unwrap();
        assert_eq!(at(&tip, 128, 40), 255);
        assert!((100..150).contains(&at(&tip, 128, 210)), "{}", at(&tip, 128, 210));
    }

    #[test]
    fn an_empty_picture_is_no_tip() {
        assert_eq!(tip_of(&picture([300, 200], |_, _| [90, 200, 90, 255])), None);
        assert_eq!(tip_of(&picture([300, 200], |_, _| [0; 4])), None);
        // A single pixel is a shape, if a small one.
        let dot = |x, y| if (x, y) == (7, 7) { [0, 0, 0, 255] } else { [255; 4] };
        assert!(tip_of(&picture([50, 50], dot)).is_some());
    }
}
