//! Puts layers over each other. Everything in here is multiplied with alpha, if not said otherwise.

use std::sync::OnceLock;

use crate::document::{Document, Layer};
use crate::fast;
use crate::picture::Patch;
use crate::tile::{TILE, TilePixels, pixel};

/// How a layer goes together with what is below it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blend {
    #[default]
    Normal,
    /// Only makes darker, for shadows.
    Multiply,
    /// Only makes lighter, for light.
    Screen,
}

impl Blend {
    pub const ALL: [Self; 3] = [Self::Normal, Self::Multiply, Self::Screen];

    /// The name in files. Never change one: old files have them.
    pub fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Multiply => "multiply",
            Self::Screen => "screen",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|blend| blend.name() == name)
    }
}

#[inline(always)]
fn part(pixel: u32, at: u32) -> u32 {
    (pixel >> at) & 255
}

/// Exactly rounded, for everything up to 255 times 255.
#[inline(always)]
fn by_255(value: u32) -> u32 {
    let value = value + 128;
    (value + (value >> 8)) >> 8
}

/// `mix` gets one color of the layer and of what is below, then the two alphas.
#[inline(always)]
fn over(base: &mut [u32], layer: &[u32], opacity: u32, mix: impl Fn(u32, u32, u32, u32) -> u32) {
    for (base, &layer) in base.iter_mut().zip(layer) {
        let alpha = by_255(part(layer, 24) * opacity);
        let under = part(*base, 24);
        let one = |at| mix(by_255(part(layer, at) * alpha), part(*base, at), alpha, under) << at;
        let both = alpha + by_255(under * (255 - alpha));
        *base = one(0) | one(8) | one(16) | both << 24;
    }
}

fast! {
    fn normal(base: &mut [u32], layer: &[u32], opacity: u32) {
        over(base, layer, opacity, |new, old, alpha, _| new + by_255(old * (255 - alpha)));
    }
}

fast! {
    fn multiply(base: &mut [u32], layer: &[u32], opacity: u32) {
        over(base, layer, opacity, |new, old, alpha, under| {
            by_255(new * old + new * (255 - under) + old * (255 - alpha))
        });
    }
}

fast! {
    fn screen(base: &mut [u32], layer: &[u32], opacity: u32) {
        over(base, layer, opacity, |new, old, _, _| new + old - by_255(new * old));
    }
}

/// The pixels of the layer are not multiplied with alpha.
fn put_layer(base: &mut [u32], pixels: &[u32], opacity: u32, blend: Blend) {
    match blend {
        Blend::Normal => normal(base, pixels, opacity),
        Blend::Multiply => multiply(base, pixels, opacity),
        Blend::Screen => screen(base, pixels, opacity),
    }
}

/// What several layers do to anything solid below them, whatever it is: every color is made
/// weaker by `gone`, then `add` is added. That works for each kind of blending there is.
#[derive(Clone)]
pub struct Above {
    pub add: Box<TilePixels>,
    pub gone: Box<TilePixels>,
}

fast! {
    /// `kind` is 0 for normal, 1 for multiply and 2 for screen.
    fn put_above(add: &mut [u32], gone: &mut [u32], layer: &[u32], opacity: u32, kind: u32) {
        for ((add, gone), &layer) in add.iter_mut().zip(gone).zip(layer) {
            let alpha = by_255(part(layer, 24) * opacity);
            let (mut new_add, mut new_gone) = (255 << 24, 255 << 24);
            for at in [0, 8, 16] {
                let color = by_255(part(layer, at) * alpha);
                let more = if kind == 1 { 0 } else { color };
                let less = match kind {
                    0 => alpha,
                    1 => alpha - color,
                    _ => color,
                };
                let left = 255 - less;
                new_add |= (more + by_255(part(*add, at) * left)).min(255) << at;
                new_gone |= (255 - by_255((255 - part(*gone, at)) * left)) << at;
            }
            (*add, *gone) = (new_add, new_gone);
        }
    }
}

fast! {
    fn cover_with(base: &mut [u32], add: &[u32], gone: &[u32]) {
        for ((base, &add), &gone) in base.iter_mut().zip(add).zip(gone) {
            let one = |at| {
                let left = by_255(part(*base, at) * (255 - part(gone, at)));
                (part(add, at) + left).min(255) << at
            };
            *base = one(0) | one(8) | one(16) | 255 << 24;
        }
    }
}

pub(crate) fn new_pixels(value: u32) -> Box<TilePixels> {
    let pixels = vec![value; TILE * TILE].into_boxed_slice();
    pixels.try_into().expect("as long as a tile")
}

/// 0 is invisible, 255 is all of it.
fn strength(layer: &Layer) -> u32 {
    if layer.info.shown { (layer.info.opacity.clamp(0.0, 1.0) * 255.0).round() as u32 } else { 0 }
}

fn seen(layers: &[Layer], index: usize) -> impl Iterator<Item = (&Layer, &TilePixels, u32)> {
    layers.iter().filter_map(move |layer| {
        let strength = strength(layer);
        let tile = layer.tiles.get(index).filter(|_| strength > 0)?;
        Some((layer, tile.pixels(), strength))
    })
}

/// How these layers look together in one tile, over the paper or over nothing. `None` if there
/// is nothing on them.
pub(crate) fn flat(
    layers: &[Layer],
    index: usize,
    paper: Option<[u8; 3]>,
) -> Option<Box<TilePixels>> {
    let mut seen = seen(layers, index).peekable();
    seen.peek()?;
    let mut base = new_pixels(paper.map_or(0, solid));
    for (layer, pixels, strength) in seen {
        put_layer(&mut base[..], pixels, strength, layer.info.blend);
    }
    Some(base)
}

pub(crate) fn solid([r, g, b]: [u8; 3]) -> u32 {
    pixel([r, g, b, 255])
}

/// Only multiplies with alpha.
pub(crate) fn alone(pixels: &TilePixels) -> Box<TilePixels> {
    let mut base = new_pixels(0);
    normal(&mut base[..], pixels, 255);
    base
}

/// Puts one pixel over another. Here the colors are not multiplied with alpha, neither before
/// nor after, so that little gets lost.
fn merge(low: u32, high: u32, [low_much, high_much]: [f32; 2], blend: Blend) -> u32 {
    let one = |pixel, at| part(pixel, at) as f32 / 255.0;
    let (under, over) = (one(low, 24) * low_much, one(high, 24) * high_much);
    let alpha = under + over - under * over;
    if alpha <= 0.0 {
        return 0;
    }
    let mut merged = ((alpha * 255.0).round() as u32) << 24;
    if merged == 0 {
        return 0;
    }
    for at in [0, 8, 16] {
        let (below, color) = (one(low, at), one(high, at));
        let both = match blend {
            Blend::Normal => color,
            Blend::Multiply => color * below,
            Blend::Screen => color + below - color * below,
        };
        let sum = (1.0 - under) * over * color + (1.0 - over) * under * below + under * over * both;
        merged |= ((sum / alpha * 255.0).round().clamp(0.0, 255.0) as u32) << at;
    }
    merged
}

/// Makes one tile of two layers. The upper one is put on the lower one.
pub(crate) fn merged(low: &Layer, high: &Layer, index: usize) -> Option<Box<TilePixels>> {
    let nothing = new_pixels(0);
    let pixels = |layer: &Layer| layer.tiles.get(index).cloned();
    let (below, above) = (pixels(low), pixels(high));
    if below.is_none() && above.is_none() {
        return None;
    }
    let below = below.as_ref().map_or(&*nothing, |tile| tile.pixels());
    let above = above.as_ref().map_or(&*nothing, |tile| tile.pixels());
    let much = [low, high].map(|layer| strength(layer) as f32 / 255.0);
    let mut new = new_pixels(0);
    for ((new, &low), &over) in new.iter_mut().zip(below).zip(above) {
        *new = merge(low, over, much, high.info.blend);
    }
    Some(new)
}

/// All layers over nothing, not multiplied with alpha. For a picture without paper.
pub fn see_through(document: &Document, index: usize) -> Box<TilePixels> {
    let mut base = new_pixels(0);
    for (layer, pixels, strength) in seen(&document.layers, index) {
        let much = [1.0, strength as f32 / 255.0];
        for (base, &pixel) in base.iter_mut().zip(pixels) {
            *base = merge(*base, pixel, much, layer.info.blend);
        }
    }
    base
}

/// All layers over the paper. Every pixel is solid.
pub fn on_paper(document: &Document, index: usize) -> Box<TilePixels> {
    flat(&document.layers, index, Some(document.paper))
        .unwrap_or_else(|| new_pixels(solid(document.paper)))
}

struct Sides {
    below: Option<Box<TilePixels>>,
    above: Option<Above>,
}

/// The layers below and above the one that is drawn on. They are put together only once for each
/// tile, so a brush is as quick on a drawing with fifty layers as on one with three.
///
/// Belongs to one state of a drawing. When anything but the pixels of the active layer changes,
/// a new one is needed.
pub struct Around {
    tiles: Vec<OnceLock<Sides>>,
}

impl Around {
    pub fn new(document: &Document) -> Self {
        let count = document.layers.first().map_or(0, |layer| layer.tiles.len());
        Self { tiles: std::iter::repeat_with(OnceLock::new).take(count).collect() }
    }

    fn sides(&self, document: &Document, index: usize) -> &Sides {
        self.tiles[index].get_or_init(|| {
            let (below, above) = document.layers.split_at(document.active);
            let mut both: Option<Above> = None;
            for (layer, pixels, strength) in seen(&above[1..], index) {
                let both = both.get_or_insert_with(|| {
                    let nothing = new_pixels(0);
                    Above { add: nothing.clone(), gone: nothing }
                });
                let kind = layer.info.blend as u32;
                put_above(&mut both.add[..], &mut both.gone[..], pixels, strength, kind);
            }
            Sides { below: flat(below, index, Some(document.paper)), above: both }
        })
    }

    /// The layers above, if there is something on them.
    pub fn above(&self, document: &Document, index: usize) -> Option<&Above> {
        self.sides(document, index).above.as_ref()
    }

    /// How one tile looks, if the active layer has these pixels there. `plain`: they are all
    /// the same, which is quicker. The layers above can be left out.
    pub fn patch(
        &self,
        document: &Document,
        index: usize,
        pixels: Option<&TilePixels>,
        plain: bool,
        with_above: bool,
    ) -> Patch {
        let layer = &document.layers[document.active];
        let strength = strength(layer);
        let pixels = pixels.filter(|_| strength > 0);
        let sides = self.sides(document, index);
        let above = sides.above.as_ref().filter(|_| with_above);
        match pixels {
            None if sides.below.is_none() && above.is_none() => return Patch::empty(),
            // The graphics chip puts it on the paper by itself.
            Some(pixels)
                if sides.below.is_none()
                    && above.is_none()
                    && strength == 255
                    && layer.info.blend == Blend::Normal =>
            {
                return if plain { Patch::plain(pixels[0]) } else { Patch::new(pixels) };
            }
            _ => {}
        }
        Patch::made_by(|base| {
            match &sides.below {
                Some(below) => base.copy_from_slice(&below[..]),
                None => base.fill(solid(document.paper)),
            }
            if let Some(pixels) = pixels {
                put_layer(base, pixels, strength, layer.info.blend);
            }
            if let Some(above) = above {
                cover_with(base, &above.add[..], &above.gone[..]);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::{Tile, pixel_parts};

    /// Every kind of pixel.
    fn noise(seed: u32) -> Box<TilePixels> {
        let mut pixels = new_pixels(0);
        let mut value = seed | 1;
        for pixel in pixels.iter_mut() {
            value ^= value << 13;
            value ^= value >> 17;
            value ^= value << 5;
            *pixel = match value % 5 {
                0 => 0,
                1 => value | 255 << 24,
                _ => value,
            };
        }
        pixels
    }

    fn drawing() -> Document {
        let mut document = Document::new(100, 100).unwrap();
        document.paper = [250, 240, 200];
        let looks = [
            (1.0, Blend::Normal),
            (0.7, Blend::Multiply),
            (0.9, Blend::Screen),
            (0.5, Blend::Normal),
            (1.0, Blend::Multiply),
        ];
        for (i, (opacity, blend)) in looks.into_iter().enumerate() {
            if i > 0 {
                document.add_layer(i as u32 + 1, String::new());
            }
            let layer = &mut document.layers[i];
            (layer.info.opacity, layer.info.blend) = (opacity, blend);
            layer.tiles.set(0, Some(Tile::from_pixels(&noise(i as u32 + 77))));
        }
        document
    }

    #[test]
    fn layers_are_blended_as_in_other_programs() {
        let mix = |low: [u8; 4], high: [u8; 4], opacity: u32, blend| {
            let mut base = [pixel(low)];
            put_layer(&mut base, &[pixel(high)], opacity, blend);
            pixel_parts(base[0])
        };
        let grey = [100, 200, 0, 255];
        assert_eq!(mix(grey, [200, 100, 50, 255], 255, Blend::Normal), [200, 100, 50, 255]);
        assert_eq!(mix(grey, [200, 100, 50, 255], 128, Blend::Normal), [150, 150, 25, 255]);
        assert_eq!(mix(grey, [255, 128, 50, 255], 255, Blend::Multiply), [100, 100, 0, 255]);
        assert_eq!(mix(grey, [0, 55, 50, 255], 255, Blend::Screen), [100, 212, 50, 255]);
        for blend in Blend::ALL {
            // Nothing over something, and something over nothing.
            assert_eq!(mix(grey, [9, 9, 9, 0], 255, blend), grey);
            assert_eq!(mix([0; 4], [200, 100, 50, 255], 255, blend), [200, 100, 50, 255]);
        }
    }

    /// Whichever layer is drawn on, and whichever way it is put together, it looks the same.
    #[test]
    fn shortcuts_look_like_the_long_way() {
        let mut document = drawing();
        let wanted = on_paper(&document, 0);
        for active in 0..document.layers.len() {
            document.active = active;
            let pixels = document.layers[active].tiles.get(0).cloned().unwrap();
            let around = Around::new(&document);
            let patch = around.patch(&document, 0, Some(pixels.pixels()), false, true);
            for (quick, slow) in patch.pixels().iter().zip(wanted.iter()) {
                let [quick, slow] = [*quick, *slow].map(pixel_parts);
                let off = quick.iter().zip(&slow).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(off <= 3 && quick[3] == 255, "layer {active}: {quick:?}, not {slow:?}");
            }
        }
        // Without paper it is the same picture, once paper is put under it.
        let mut under = new_pixels(solid(document.paper));
        document.layers.iter_mut().for_each(|layer| layer.info.blend = Blend::Normal);
        let wanted = on_paper(&document, 0);
        put_layer(&mut under[..], &see_through(&document, 0)[..], 255, Blend::Normal);
        for (a, b) in under.iter().zip(wanted.iter()) {
            let [a, b] = [*a, *b].map(pixel_parts);
            assert!(a.iter().zip(&b).all(|(a, b)| a.abs_diff(*b) <= 3), "{a:?}, not {b:?}");
        }
    }

    #[test]
    fn hidden_layers_are_not_seen() {
        let mut document = drawing();
        document.active = 2;
        for layer in &mut document.layers {
            layer.info.shown = false;
        }
        let around = Around::new(&document);
        let pixels = noise(5);
        let patch = around.patch(&document, 0, Some(&pixels), false, true);
        assert!(patch.pixels().iter().all(|&pixel| pixel == 0));
        assert!(on_paper(&document, 0).iter().all(|&pixel| pixel == solid(document.paper)));
        assert!(around.above(&document, 0).is_none());
    }

    #[test]
    fn one_layer_alone_stays_exact() {
        let mut document = Document::new(100, 100).unwrap();
        let pixels = noise(3);
        let around = Around::new(&document);
        let patch = around.patch(&document, 0, Some(&pixels), false, true);
        assert!(patch.bytes() == Patch::new(&pixels).bytes());
        document.layers[0].tiles.set(0, Some(Tile::from_pixels(&pixels)));
        for (now, before) in see_through(&document, 0).iter().zip(pixels.iter()) {
            assert!(now == before || before >> 24 == 0);
        }
    }
}
