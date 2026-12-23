//! Brushes that the user makes: a tip, how it is put down, and what the pen changes.

use std::fmt;
use std::sync::{Mutex, OnceLock, PoisonError};

use canvas::{TILE, fast};

use crate::ink::Part;
use crate::line::Mark;
use crate::texture::{PAPER, Picture, fine_paper, rough_paper, smaller_ones};

/// Everything that can be set about an own brush, besides size, opacity and color.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recipe {
    pub shape: Shape,
    /// 1 has a sharp edge, 0 fades from the middle. A drawn tip is as it was drawn.
    pub hardness: f32,
    /// How high the tip is, compared with its width.
    pub height: f32,
    /// How the tip is turned, in degrees.
    pub angle: f32,
    /// How much each mark is turned by chance. 1 is any direction.
    pub turning: f32,
    /// From one mark to the next, as a part of the shorter side.
    pub spacing: f32,
    /// How far marks jump away from the line, as a part of the width.
    pub scatter: f32,
    pub grain: Grain,
    /// How deep the paper is, from 0 to 1.
    pub depth: f32,
    /// How much of its paint a single mark leaves. Below 1, marks have to add up.
    pub flow: f32,
    /// How much a light touch makes the line thinner, from 0 to 1.
    pub thinner: f32,
    /// How much a light touch makes the line fainter, from 0 to 1.
    pub fainter: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Round,
    Square,
    Drawn(Tip),
}

/// Paper that shows through the paint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grain {
    Fine,
    Rough,
}

impl Recipe {
    /// What a new brush starts with.
    pub const NEW: Self = Self {
        shape: Shape::Round,
        hardness: 0.8,
        height: 1.0,
        angle: 0.0,
        turning: 0.0,
        spacing: 0.06,
        scatter: 0.0,
        grain: Grain::Fine,
        depth: 0.0,
        flow: 1.0,
        thinner: 1.0,
        fainter: 0.0,
    };

    /// Whatever is in it, for example from a damaged file, afterwards it can be drawn with.
    pub fn checked(self) -> Self {
        let within = |value: f32, least: f32, most: f32, usual: f32| {
            if value.is_finite() { value.clamp(least, most) } else { usual }
        };
        let new = Self::NEW;
        Self {
            shape: self.shape,
            hardness: within(self.hardness, 0.0, 1.0, new.hardness),
            height: within(self.height, 0.05, 1.0, new.height),
            angle: within(self.angle, -360.0, 360.0, new.angle),
            turning: within(self.turning, 0.0, 1.0, new.turning),
            spacing: within(self.spacing, 0.02, 3.0, new.spacing),
            scatter: within(self.scatter, 0.0, 3.0, new.scatter),
            grain: self.grain,
            depth: within(self.depth, 0.0, 1.0, new.depth),
            flow: within(self.flow, 0.02, 1.0, new.flow),
            thinner: within(self.thinner, 0.0, 1.0, new.thinner),
            fainter: within(self.fainter, 0.0, 1.0, new.fainter),
        }
    }

    /// How far a mark of this radius can reach from its middle.
    pub fn reach(&self, radius: f32) -> f32 {
        // Everything but a circle has corners.
        if self.shape == Shape::Round { radius } else { radius * 1.4143 }
    }

    /// From one mark to the next, as a part of the width. Flat tips need closer marks, or the
    /// line gets teeth.
    pub fn step(&self) -> f32 {
        self.spacing * self.height
    }

    /// The mark number `number` of a stroke, for a full width of `size`.
    pub fn mark(&self, [x, y]: [f32; 2], pressure: f32, size: f32, number: u32) -> Mark {
        const LEAST_WIDTH: f32 = 0.05;
        let width = (1.0 - self.thinner * (1.0 - pressure)).max(LEAST_WIDTH) * size;
        let flow = 1.0 - self.fainter * (1.0 - pressure);
        let chance = |salt: u32| chance(number, salt) * 2.0 - 1.0;
        let angle = self.angle + self.turning * 180.0 * chance(1);
        let far = self.scatter * width;
        let (x, y) = (x + far * chance(2), y + far * chance(3));
        Mark { x, y, radius: width / 2.0, flow, turn: turn(angle) }
    }
}

/// From 0 to 1, always the same for the same numbers.
fn chance(number: u32, salt: u32) -> f32 {
    let mixed = (number ^ salt.wrapping_mul(0x5bd1_e995)).wrapping_mul(0x9e37_79b1);
    let mixed = (mixed ^ (mixed >> 15)).wrapping_mul(0x85eb_ca77);
    ((mixed ^ (mixed >> 13)) >> 8) as f32 / (1u32 << 24) as f32
}

/// Cosine and sine of an angle in degrees. Only adds and multiplies, because the ones of the
/// computer are not the same everywhere.
fn turn(degrees: f32) -> [f32; 2] {
    let quarters = (degrees / 90.0).round();
    let a = (degrees - quarters * 90.0) * (std::f32::consts::PI / 180.0);
    let b = a * a;
    let sin = a * (1.0 + b * (-1.0 / 6.0 + b * (1.0 / 120.0 - b / 5040.0)));
    let cos = 1.0 + b * (-0.5 + b * (1.0 / 24.0 + b * (-1.0 / 720.0 + b / 40320.0)));
    match quarters.rem_euclid(4.0) as u32 {
        0 => [cos, sin],
        1 => [-sin, cos],
        2 => [-cos, -sin],
        _ => [sin, -cos],
    }
}

/// A tip that somebody has drawn. Every different one is kept until Drawer closes, so it is only
/// a small mark here that can be handed around.
#[derive(Clone, Copy)]
pub struct Tip(&'static Drawn);

struct Drawn {
    pixels: Vec<u8>,
    /// Made when somebody draws with it, the biggest first.
    pictures: OnceLock<Vec<Picture>>,
}

impl Tip {
    /// How many pixels a tip is wide and high.
    pub const SIDE: usize = 256;

    /// From 0, nothing, to 255. `None`, if it is not as big as it should be.
    pub fn new(pixels: &[u8]) -> Option<Self> {
        static ALL: Mutex<Vec<&'static Drawn>> = Mutex::new(Vec::new());
        if pixels.len() != Self::SIDE * Self::SIDE {
            return None;
        }
        let mut pixels = pixels.to_vec();
        // Paint at the border would be cut off sharply.
        for (i, pixel) in pixels.iter_mut().enumerate() {
            let (x, y) = (i % Self::SIDE, i / Self::SIDE);
            if x.min(y) == 0 || x.max(y) == Self::SIDE - 1 {
                *pixel = 0;
            }
        }
        let mut all = ALL.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(there) = all.iter().find(|there| there.pixels == pixels) {
            return Some(Self(there));
        }
        let new = Box::leak(Box::new(Drawn { pixels, pictures: OnceLock::new() }));
        all.push(new);
        Some(Self(new))
    }

    pub fn pixels(self) -> &'static [u8] {
        &self.0.pixels
    }

    /// The smallest picture that is sharp enough for a mark this wide.
    fn picture(self, wide: f32) -> &'static Picture {
        let all = self.0.pictures.get_or_init(|| {
            let pixels = self.0.pixels.iter().map(|&pixel| f32::from(pixel) / 255.0).collect();
            smaller_ones(Picture { side: Self::SIDE, pixels }, 6)
        });
        Picture::for_width(all, wide)
    }
}

impl PartialEq for Tip {
    fn eq(&self, other: &Self) -> bool {
        // The same pixels are never kept twice.
        std::ptr::eq(self.0, other.0)
    }
}

impl fmt::Debug for Tip {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Tip({:p})", self.0)
    }
}

/// `mark` has its place counted from the corner of the tile, `corner` is where that is in the
/// drawing.
pub fn cover_with_own(
    cover: &mut [f32],
    mark: &Mark,
    part: Part,
    recipe: &Recipe,
    corner: [usize; 2],
) {
    let picture = match recipe.shape {
        Shape::Drawn(tip) => Some(tip.picture(mark.radius * 2.0)),
        _ => None,
    };
    let paper = match recipe.grain {
        Grain::Fine => fine_paper(),
        Grain::Rough => rough_paper(),
    };
    cover_with_tip(cover, mark, part, recipe, picture, paper, corner);
}

fast! {
    fn cover_with_tip(
        cover: &mut [f32],
        mark: &Mark,
        part: Part,
        recipe: &Recipe,
        picture: Option<&Picture>,
        paper: &[f32],
        corner: [usize; 2],
    ) {
        // Thinner than a pixel is a pixel wide, but fainter.
        let radius = mark.radius.max(0.5);
        let strength = mark.flow * (2.0 * mark.radius).min(1.0);
        let [cos, sin] = mark.turn;
        let flat = 1.0 / recipe.height;
        let square = recipe.shape == Shape::Square;
        let fade = 1.0 / ((radius + 0.5) * (1.0 - recipe.hardness).max(0.001));
        let mut line = [0.0f32; TILE];
        for y in part.top..part.bottom {
            let dy = y as f32 + 0.5 - mark.y;
            let line = &mut line[..part.right - part.left];

            // First the tip alone.
            if let Some(picture) = picture {
                let middle = picture.side as f32 / 2.0;
                let scale = middle / radius;
                let last = (picture.side - 2) as f32;
                for (x, tone) in (part.left as i32..).zip(&mut *line) {
                    let dx = x as f32 + 0.5 - mark.x;
                    let u = (dx * cos + dy * sin) * scale + middle - 0.5;
                    let v = (dy * cos - dx * sin) * flat * scale + middle - 0.5;
                    *tone = 0.0;
                    if !(u >= 0.0 && v >= 0.0 && u <= last && v <= last) {
                        continue;
                    }
                    let (left, top) = (u as usize, v as usize);
                    let (fu, fv) = (u - left as f32, v - top as f32);
                    let at = top * picture.side + left;
                    let two = |at: usize| {
                        let (a, b) = (picture.pixels[at], picture.pixels[at + 1]);
                        a + (b - a) * fu
                    };
                    let (high, low) = (two(at), two(at + picture.side));
                    *tone = high + (low - high) * fv;
                }
            } else {
                for (x, tone) in (part.left as i32..).zip(&mut *line) {
                    let dx = x as f32 + 0.5 - mark.x;
                    let u = dx * cos + dy * sin;
                    let v = (dy * cos - dx * sin) * flat;
                    // How far out it is, and how quickly that changes from pixel to pixel.
                    let (far, slope) = if square {
                        (u.abs().max(v.abs()), if u.abs() > v.abs() { 1.0 } else { flat })
                    } else {
                        let far = (u * u + v * v).sqrt();
                        let steep = (u * u + v * v * flat * flat).sqrt();
                        (far, (steep / far.max(1e-6)).max(1.0))
                    };
                    let edge = ((radius - far) / slope + 0.5).clamp(0.0, 1.0);
                    let near = ((radius + 0.5 - far) * fade).clamp(0.0, 1.0);
                    *tone = edge.min(near * near * (3.0 - 2.0 * near));
                }
            }

            if recipe.depth > 0.0 {
                let paper = &paper[(corner[1] + y) % PAPER * PAPER..][..PAPER];
                for (x, tone) in (corner[0] + part.left..).zip(&mut *line) {
                    let height = (paper[x % PAPER] * 1.6 - 0.3).clamp(0.0, 1.0);
                    *tone *= 1.0 - recipe.depth * (1.0 - height);
                }
            }

            // Marks add up to the tone of the tip, but never further.
            let row = &mut cover[y * TILE + part.left..y * TILE + part.right];
            for (cover, &tone) in row.iter_mut().zip(&*line) {
                *cover += (tone * strength - *cover).max(0.0) * recipe.flow;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Part = Part { left: 0, top: 0, right: TILE, bottom: TILE };

    fn covered(recipe: Recipe, radius: f32) -> Vec<f32> {
        let mut cover = vec![0.0; TILE * TILE];
        let mark = Mark { x: 64.0, y: 64.0, radius, flow: 1.0, turn: turn(recipe.angle) };
        cover_with_own(&mut cover, &mark, ALL, &recipe, [0, 0]);
        cover
    }

    fn area(recipe: Recipe, radius: f32) -> f32 {
        covered(recipe, radius).iter().sum()
    }

    #[test]
    fn turns_are_right() {
        for degrees in -720..=720 {
            let [cos, sin] = turn(degrees as f32);
            let (wanted_sin, wanted_cos) = f64::from(degrees).to_radians().sin_cos();
            assert!((f64::from(cos) - wanted_cos).abs() < 1e-5, "{degrees}");
            assert!((f64::from(sin) - wanted_sin).abs() < 1e-5, "{degrees}");
        }
    }

    #[test]
    fn hard_tips_have_the_right_size() {
        let hard = Recipe { hardness: 1.0, ..Recipe::NEW };
        for (shape, one) in [(Shape::Round, std::f32::consts::PI), (Shape::Square, 4.0)] {
            for (height, angle) in [(1.0, 0.0), (1.0, 30.0), (0.4, 0.0), (0.25, 77.0)] {
                let recipe = Recipe { shape, height, angle, ..hard };
                let (is, wanted) = (area(recipe, 40.0), one * 1600.0 * height);
                assert!((is - wanted).abs() < wanted * 0.03, "{recipe:?}: {is}, not {wanted}");
            }
        }
    }

    #[test]
    fn soft_tips_fade() {
        let soft = covered(Recipe { hardness: 0.0, ..Recipe::NEW }, 50.0);
        let row = &soft[64 * TILE + 64..64 * TILE + 116];
        assert!(row[0] > 0.98 && (0.4..0.6).contains(&row[25]) && row[50] < 0.01);
        assert!(row.is_sorted_by(|a, b| a >= b));
    }

    #[test]
    fn a_drawn_tip_looks_as_drawn() {
        assert!(Tip::new(&[255; 10]).is_none());
        // Only the left half.
        let half: Vec<u8> =
            (0..Tip::SIDE * Tip::SIDE).map(|i| if i % Tip::SIDE < 128 { 255 } else { 0 }).collect();
        let tip = Tip::new(&half).unwrap();
        assert!(tip == Tip::new(&half).unwrap());
        let recipe = Recipe { shape: Shape::Drawn(tip), ..Recipe::NEW };
        let cover = covered(recipe, 40.0);
        assert!(cover[64 * TILE + 40] > 0.99 && cover[64 * TILE + 90] < 0.01);
        // A quarter turn to the right brings the left side up.
        let cover = covered(Recipe { angle: 90.0, ..recipe }, 40.0);
        assert!(cover[40 * TILE + 64] > 0.99 && cover[90 * TILE + 64] < 0.01);
    }

    #[test]
    fn paper_shows_only_with_depth() {
        let hard = Recipe { hardness: 1.0, ..Recipe::NEW };
        for grain in [Grain::Fine, Grain::Rough] {
            assert_eq!(covered(Recipe { grain, ..hard }, 40.0), covered(hard, 40.0));
            let deep = area(Recipe { grain, depth: 1.0, ..hard }, 40.0) / area(hard, 40.0);
            assert!((0.35..0.65).contains(&deep), "{deep}");
        }
    }

    #[test]
    fn nonsense_can_be_drawn_with() {
        let nonsense = [f32::NAN, f32::INFINITY, -1e30, 1e30];
        for value in nonsense {
            let recipe = Recipe {
                shape: Shape::Square,
                hardness: value,
                height: value,
                angle: value,
                turning: value,
                spacing: value,
                scatter: value,
                grain: Grain::Rough,
                depth: value,
                flow: value,
                thinner: value,
                fainter: value,
            };
            let recipe = recipe.checked();
            let mark = recipe.mark([64.0; 2], 0.5, 20.0, 9);
            assert!(mark.x.is_finite() && mark.radius > 0.0 && recipe.spacing > 0.0);
            assert!(covered(recipe, 20.0).iter().all(|cover| (0.0..=1.0).contains(cover)));
        }
    }
}
