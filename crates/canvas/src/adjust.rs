//! Brightness and colors. The graphics chip shows the same while the sliders move, so whatever
//! changes here has to change in `sheet.wgsl` too.

use std::sync::Arc;

use rayon::prelude::*;

use crate::document::Document;
use crate::mask::Cover;
use crate::tile::{Tile, TilePixels, pixel_parts};

/// Everything from -1 to 1, but the hue is in degrees. 0 changes nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Adjust {
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    /// Below 0 it gets bluer, above 0 more yellow.
    pub warmth: f32,
    pub hue: f32,
}

/// How bright red, green and blue are.
const LUMA: [f32; 3] = [0.213, 0.715, 0.072];

/// What is done to a color, one after the other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recolor {
    /// Red, green and blue are multiplied with this.
    pub gains: [f32; 3],
    /// Then raised to this. Black stays black, and white stays white.
    pub power: f32,
    /// Below 1 everything comes nearer to gray. Above, dark gets darker and light lighter.
    pub contrast: f32,
    /// What the new red, green and blue are made of.
    pub mix: [[f32; 3]; 3],
}

impl Adjust {
    pub fn is_nothing(&self) -> bool {
        *self == Self::default()
    }

    pub fn recolor(&self) -> Recolor {
        let gains = [0.35 * self.warmth, 0.0, -0.35 * self.warmth].map(f32::exp2);
        let light: f32 = gains.iter().zip(LUMA).map(|(gain, luma)| gain * luma).sum();
        let contrast = if self.contrast < 0.0 {
            1.0 + 0.8 * self.contrast
        } else {
            (1.5 * self.contrast).exp2()
        };
        let strong =
            if self.saturation < 0.0 { 1.0 + self.saturation } else { 1.0 + 1.5 * self.saturation };
        // Turns the colors around gray, and keeps how bright they look.
        let (sin, cos) = self.hue.to_radians().sin_cos();
        let [r, g, b] = LUMA;
        let turned = [
            [r + cos * (1.0 - r) - sin * r, g - cos * g - sin * g, b - cos * b + sin * (1.0 - b)],
            [
                r - cos * r + sin * 0.143,
                g + cos * (1.0 - g) + sin * 0.140,
                b - cos * b - sin * 0.283,
            ],
            [r - cos * r - sin * (1.0 - r), g - cos * g + sin * g, b + cos * (1.0 - b) + sin * b],
        ];
        // Every row of the first one keeps the brightness, so this is all that is left of both.
        let mix = turned.map(|row| [0, 1, 2].map(|i| LUMA[i] + strong * (row[i] - LUMA[i])));
        Recolor {
            gains: gains.map(|gain| gain / light),
            power: (-1.5 * self.brightness).exp2(),
            contrast,
            mix,
        }
    }
}

impl Recolor {
    /// Before the colors are mixed.
    fn curve(&self, channel: usize, value: f32) -> f32 {
        let value = (value * self.gains[channel]).min(1.0).powf(self.power);
        if self.contrast < 1.0 {
            0.5 + (value - 0.5) * self.contrast
        } else if value < 0.5 {
            0.5 * (2.0 * value).powf(self.contrast)
        } else {
            1.0 - 0.5 * (2.0 - 2.0 * value).powf(self.contrast)
        }
    }
}

/// Changes the colors of the active layer, where something is selected. Returns whether there
/// was anything to change.
pub fn adjust(document: &mut Document, adjust: &Adjust) -> bool {
    if adjust.is_nothing() {
        return false;
    }
    let recolor = adjust.recolor();
    let curves = [0, 1, 2].map(|channel| {
        let curve = |i: usize| recolor.curve(channel, i as f32 / 255.0);
        let curve: [f32; 256] = std::array::from_fn(curve);
        curve
    });
    let change = |pixel: u32| {
        let [r, g, b, alpha] = pixel_parts(pixel).map(usize::from);
        let color = [curves[0][r], curves[1][g], curves[2][b]];
        let new = recolor.mix.map(|row| {
            let sum = row[0] * color[0] + row[1] * color[1] + row[2] * color[2];
            (sum * 255.0 + 0.5).clamp(0.0, 255.0) as u32
        });
        new[0] | new[1] << 8 | new[2] << 16 | (alpha as u32) << 24
    };
    let selection = document.selection.clone();
    let active = document.active;
    let tiles = &mut document.layers[active].tiles;
    let filled: Vec<_> = tiles.filled().collect();
    let new: Vec<_> = filled
        .into_par_iter()
        .filter_map(|(index, tile)| {
            let cover = selection.as_ref().map_or(&Cover::Full, |mask| mask.tile(index));
            if matches!(cover, Cover::Nothing) {
                return None;
            }
            let mut new = Tile::from_pixels(tile.pixels());
            let pixels: &mut TilePixels = Arc::make_mut(&mut new).pixels_mut();
            for (i, pixel) in pixels.iter_mut().enumerate() {
                let old = *pixel;
                if old >> 24 != 0 {
                    *pixel = match cover {
                        Cover::Part(cover) => between(old, change(old), cover[i]),
                        _ => change(old),
                    };
                }
            }
            Some((index, new))
        })
        .collect();
    let any = !new.is_empty();
    for (index, tile) in new {
        tiles.set(index, Some(tile));
    }
    any
}

/// From the old color to the new one. Both have the same alpha.
fn between(old: u32, new: u32, cover: u8) -> u32 {
    let (old, new) = (pixel_parts(old), pixel_parts(new));
    let cover = u32::from(cover);
    let part =
        |i: usize| (u32::from(old[i]) * (255 - cover) + u32::from(new[i]) * cover + 127) / 255;
    part(0) | part(1) << 8 | part(2) << 16 | u32::from(old[3]) << 24
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mask::Mask;
    use crate::tile::{TILE, pixel};

    fn changed(color: [u8; 4], adjust: Adjust) -> [u8; 4] {
        let mut document = Document::new(200, 100).unwrap();
        document.layers[0].tiles.set(0, Some(Tile::from_pixels(&[pixel(color); TILE * TILE])));
        super::adjust(&mut document, &adjust);
        pixel_parts(document.layers[0].tiles.pixel(5, 5))
    }

    fn light([r, g, b, _]: [u8; 4]) -> f32 {
        f32::from(r) * LUMA[0] + f32::from(g) * LUMA[1] + f32::from(b) * LUMA[2]
    }

    #[test]
    fn every_slider_does_what_it_says() {
        let (color, nothing) = ([180, 90, 60, 200], Adjust::default());
        assert_eq!(changed(color, nothing), color);
        // Nearly nothing has to be nearly the same, on both sides of 0.
        for small in [-0.001, 0.001] {
            let all = Adjust {
                brightness: small,
                contrast: small,
                saturation: small,
                warmth: small,
                hue: small,
            };
            let new = changed(color, all);
            assert!(new.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 1), "{new:?}");
        }
        let with = |change: fn(&mut Adjust, f32), much| {
            let mut adjust = nothing;
            change(&mut adjust, much);
            changed(color, adjust)
        };
        let bright = |much| light(with(|a, much| a.brightness = much, much));
        assert!(bright(-0.5) + 20.0 < light(color) && light(color) + 20.0 < bright(0.5));
        for end in [[0, 0, 0, 255], [255; 4]] {
            assert_eq!(changed(end, Adjust { brightness: 0.8, contrast: 0.6, ..nothing }), end);
        }
        let contrast = |v, contrast| changed([v, v, v, 255], Adjust { contrast, ..nothing })[0];
        assert!(contrast(60, 0.5) < 40 && contrast(200, 0.5) > 220);
        assert!(contrast(60, -0.5) > 80 && contrast(200, -0.5) < 180);
        let [r, g, b, alpha] = with(|a, much| a.saturation = much, -1.0);
        assert!(r == g && g == b && alpha == 200 && light(color).round() as u8 == r);
        let [r, _, b, _] = with(|a, much| a.saturation = much, 0.5);
        assert!(r > 180 && b < 60);
        let [r, _, b, _] = with(|a, much| a.warmth = much, 0.6);
        assert!(r > 185 && b < 55);
        // Red becomes green, and all the way around it is red again.
        let [r, g, ..] = with(|a, much| a.hue = much, 120.0);
        assert!(g > r + 30, "{r} {g}");
        let around = with(|a, much| a.hue = much, 360.0);
        assert!(around.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 1), "{around:?}");
    }

    #[test]
    fn only_what_is_selected_changes() {
        let mut document = Document::new(300, 100).unwrap();
        let color = [100, 100, 100, 255];
        document.layers[0].tiles.set(0, Some(Tile::from_pixels(&[pixel(color); TILE * TILE])));
        let corners = [[10.0, 10.0], [50.5, 10.0], [50.5, 50.0], [10.0, 50.0]];
        document.selection = Some(Mask::polygon(300, 100, &corners).into());
        let brighter = Adjust { brightness: 1.0, ..Default::default() };
        assert!(adjust(&mut document, &brighter));
        let look = |x| pixel_parts(document.layers[0].tiles.pixel(x, 20));
        assert_eq!((look(9), look(51)), (color, color));
        assert!(look(10)[0] > 150 && look(10)[3] == 255);
        // Half covered is half changed, and never see-through.
        assert!(look(50)[0].abs_diff(look(10)[0] / 2 + 50) <= 2 && look(50)[3] == 255);
        document.new_layer();
        assert!(!adjust(&mut document, &brighter));
    }
}
