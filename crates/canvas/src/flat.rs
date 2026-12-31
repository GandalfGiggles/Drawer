//! Puts layers over each other. Everything in here is multiplied with alpha, if not said otherwise.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::{Arc, OnceLock};

use crate::document::{Document, Layer};
use crate::fast;
use crate::folder::end_of_group;
use crate::picture::Patch;
use crate::tile::{TILE, Tile, TilePixels, pixel};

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

/// What one layer puts over the others.
struct Seen<'a> {
    /// With the colors that the layers have given it which are clipped to it.
    pixels: Cow<'a, [u32]>,
    strength: u32,
    blend: Blend,
}

/// What is seen of these layers in one tile. The lowest one is not clipped to anything. The folder
/// doesn't count.
fn seen(layers: &[Layer], index: usize) -> Vec<Seen<'_>> {
    let mut seen = Vec::new();
    let mut left = layers;
    while let Some(base) = left.first() {
        let (group, others) = left.split_at(end_of_group(left));
        left = others;
        let strength = strength(base);
        let Some(tile) = base.tiles.get(index).filter(|_| strength > 0) else { continue };
        let pixels = match together(&group[1..], index) {
            None => Cow::Borrowed(&tile.pixels()[..]),
            Some(clip) => {
                let mut pixels = tile.pixels().to_vec();
                tint(&mut pixels, &clip.add[..], &clip.gone[..]);
                Cow::Owned(pixels)
            }
        };
        seen.push(Seen { pixels, strength, blend: base.info.blend });
    }
    seen
}

/// Layers one after the other that are in the same folder or in none, and how strong that is.
fn runs(document: &Document, places: Range<usize>) -> impl Iterator<Item = (&[Layer], u32)> {
    let runs = document.layers[places].chunk_by(|a, b| a.info.folder == b.info.folder);
    runs.map(|run| (run, folder_strength(document, run[0].info.folder)))
}

fn folder_strength(document: &Document, folder: u32) -> u32 {
    document.folder(folder).map_or(255, |folder| {
        if folder.shown { (folder.opacity.clamp(0.0, 1.0) * 255.0).round() as u32 } else { 0 }
    })
}

/// How these layers look together over the paper in one tile. `None` if there is nothing on them.
fn flat(document: &Document, places: Range<usize>, index: usize) -> Option<Box<TilePixels>> {
    let mut base = None;
    for (run, folder) in runs(document, places) {
        let seen = if folder == 0 { Vec::new() } else { seen(run, index) };
        if seen.is_empty() {
            continue;
        }
        let base = base.get_or_insert_with(|| new_pixels(solid(document.paper)));
        let before = (folder < 255).then(|| base.clone());
        for Seen { pixels, strength, blend } in seen {
            put_layer(&mut base[..], &pixels, strength, blend);
        }
        if let Some(before) = before {
            weaken(&mut base[..], &before[..], folder);
        }
    }
    base
}

fast! {
    /// Only so much of the new pixels is left, and the rest is as before.
    fn weaken(new: &mut [u32], before: &[u32], much: u32) {
        for (new, &before) in new.iter_mut().zip(before) {
            let one = |at| by_255(part(*new, at) * much + part(before, at) * (255 - much)) << at;
            *new = one(0) | one(8) | one(16) | one(24);
        }
    }
}

fast! {
    /// Does to pixels that are not multiplied with alpha what layers do which are clipped to them.
    fn tint(pixels: &mut [u32], add: &[u32], gone: &[u32]) {
        for ((pixel, &add), &gone) in pixels.iter_mut().zip(add).zip(gone) {
            let one = |at| {
                let left = by_255(part(*pixel, at) * (255 - part(gone, at)));
                (part(add, at) + left).min(255) << at
            };
            *pixel = one(0) | one(8) | one(16) | *pixel & 0xff00_0000;
        }
    }
}

impl Above {
    fn nothing() -> Self {
        Self { add: new_pixels(255 << 24), gone: new_pixels(255 << 24) }
    }

    fn put(&mut self, layer: &Seen) {
        let kind = layer.blend as u32;
        put_above(&mut self.add[..], &mut self.gone[..], &layer.pixels, layer.strength, kind);
    }

    /// Only so much of it is left, for a folder. The rest is as `before`.
    fn weaken(&mut self, before: Option<&TilePixels>, much: u32) {
        let nothing = new_pixels(255 << 24);
        weaken(&mut self.add[..], &before.unwrap_or(&nothing)[..], much);
        // With something solid before, nothing of what is below may come through twice.
        let all = new_pixels(u32::MAX);
        let rest = if before.is_some() { &all } else { &nothing };
        weaken(&mut self.gone[..], &rest[..], much);
    }

    /// Puts more over it.
    fn cover(&mut self, more: &Self) {
        for ((add, gone), (&over, &hides)) in
            self.add.iter_mut().zip(self.gone.iter_mut()).zip(more.add.iter().zip(more.gone.iter()))
        {
            let one = |at| {
                let left = 255 - part(hides, at);
                let sum = (part(over, at) + by_255(part(*add, at) * left)).min(255);
                [sum << at, (255 - by_255((255 - part(*gone, at)) * left)) << at]
            };
            let [r, g, b] = [one(0), one(8), one(16)];
            (*add, *gone) = (r[0] | g[0] | b[0] | 255 << 24, r[1] | g[1] | b[1] | 255 << 24);
        }
    }

    /// Layers were put over the color of a layer that others are clipped to. Now this color goes
    /// over what is below: as much of it as there is on that layer.
    fn clipped(
        &mut self,
        base: Option<&TilePixels>,
        strength: u32,
        blend: Blend,
        below: &TilePixels,
    ) {
        for i in 0..TILE * TILE {
            let much = base.map_or(0, |base| by_255(part(base[i], 24) * strength));
            let (mut new_add, mut new_gone) = (255 << 24, 255 << 24);
            for at in [0, 8, 16] {
                let under = part(below[i], at);
                let (stays, color) = match blend {
                    Blend::Normal => (by_255(under * (255 - much)), much),
                    Blend::Multiply => (by_255(under * (255 - much)), by_255(much * under)),
                    Blend::Screen => (under, by_255(much * (255 - under))),
                };
                let add = stays + by_255(part(self.add[i], at) * color);
                new_add |= add.min(255) << at;
                new_gone |= (255 - by_255((255 - part(self.gone[i], at)) * color)) << at;
            }
            (self.add[i], self.gone[i]) = (new_add, new_gone);
        }
    }
}

/// What these layers do together to what is below them, if there is anything on them. None of them
/// has others that are clipped to it.
fn together(layers: &[Layer], index: usize) -> Option<Above> {
    let mut all: Option<Above> = None;
    for layer in layers {
        let strength = strength(layer);
        let Some(tile) = layer.tiles.get(index).filter(|_| strength > 0) else { continue };
        let pixels = Cow::Borrowed(&tile.pixels()[..]);
        let layer = Seen { pixels, strength, blend: layer.info.blend };
        all.get_or_insert_with(Above::nothing).put(&layer);
    }
    all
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

/// One layer with what is on another one that is clipped to it.
pub(crate) fn clipped_into(low: &Arc<Tile>, high: &Layer, index: usize) -> Arc<Tile> {
    let Some(clip) = together(std::slice::from_ref(high), index) else { return Arc::clone(low) };
    let mut pixels = Box::new(*low.pixels());
    tint(&mut pixels[..], &clip.add[..], &clip.gone[..]);
    Tile::from_pixels(&pixels)
}

/// All layers over nothing, not multiplied with alpha. For a picture without paper.
pub fn see_through(document: &Document, index: usize) -> Box<TilePixels> {
    let mut base = new_pixels(0);
    for (run, folder) in runs(document, 0..document.layers.len()).filter(|run| run.1 > 0) {
        let before = (folder < 255).then(|| base.clone());
        for Seen { pixels, strength, blend } in seen(run, index) {
            let much = [1.0, strength as f32 / 255.0];
            for (base, &pixel) in base.iter_mut().zip(&*pixels) {
                *base = merge(*base, pixel, much, blend);
            }
        }
        for (new, &before) in base.iter_mut().zip(before.iter().flat_map(|before| before.iter())) {
            *new = between(before, *new, folder as f32 / 255.0);
        }
    }
    base
}

/// So much of the new pixel, and the rest of the old one. Neither is multiplied with alpha.
fn between(old: u32, new: u32, much: f32) -> u32 {
    let [old_part, new_part] =
        [(old, 1.0 - much), (new, much)].map(|(pixel, much)| part(pixel, 24) as f32 * much);
    let alpha = old_part + new_part;
    if alpha.round() == 0.0 {
        return 0;
    }
    let one = |at| {
        let sum = part(old, at) as f32 * old_part + part(new, at) as f32 * new_part;
        (sum / alpha).round() as u32
    };
    one(0) | one(8) << 8 | one(16) << 16 | (alpha.round() as u32) << 24
}

/// All layers over the paper. Every pixel is solid.
pub fn on_paper(document: &Document, index: usize) -> Box<TilePixels> {
    flat(document, 0..document.layers.len(), index)
        .unwrap_or_else(|| new_pixels(solid(document.paper)))
}

struct Sides {
    below: Option<Box<TilePixels>>,
    above: Option<Above>,
    /// What is clipped to the active layer. It only changes the colors of that.
    clip: Option<Above>,
}

impl Sides {
    /// Everything above only makes the solid color weaker that is below it, and adds something.
    /// With clipped layers and folders it is the same. For a clipped layer, `below` is the color
    /// of what it is clipped to, and `above` also puts that over what is really below.
    fn new(document: &Document, index: usize) -> Self {
        let (layers, active) = (&document.layers, document.active);
        let (run, group) = (document.run_of(active), document.group_of(active));
        let paper = || new_pixels(solid(document.paper));
        let before = flat(document, 0..run.start, index);
        let folder = folder_strength(document, layers[active].info.folder);
        let mut below = before.clone();
        for Seen { pixels, strength, blend } in seen(&layers[run.start..group.start], index) {
            put_layer(&mut below.get_or_insert_with(paper)[..], &pixels, strength, blend);
        }
        let (mut above, mut clip) = (None, together(&layers[active + 1..group.end], index));
        if active > group.start {
            let base = &layers[group.start];
            let pixels = base.tiles.get(index).map(|tile| tile.pixels());
            let mut color = paper();
            for (color, &pixel) in color.iter_mut().zip(pixels.iter().flat_map(|p| p.iter())) {
                *color = pixel | 255 << 24;
            }
            for layer in &layers[group.start + 1..active] {
                if let Some(tile) = layer.tiles.get(index) {
                    put_layer(&mut color[..], tile.pixels(), strength(layer), layer.info.blend);
                }
            }
            let mut all = clip.take().unwrap_or_else(Above::nothing);
            let really = below.unwrap_or_else(paper);
            all.clipped(pixels, strength(base), base.info.blend, &really);
            (below, above) = (Some(color), Some(all));
        }
        for layer in seen(&layers[group.end..run.end], index) {
            above.get_or_insert_with(Above::nothing).put(&layer);
        }
        if folder < 255 {
            let above = above.get_or_insert_with(Above::nothing);
            above.weaken(Some(&before.unwrap_or_else(paper)), folder);
        }
        for (run, folder) in runs(document, run.end..layers.len()).filter(|run| run.1 > 0) {
            let seen = seen(run, index);
            if seen.is_empty() {
                continue;
            }
            let above = above.get_or_insert_with(Above::nothing);
            if folder == 255 {
                seen.iter().for_each(|layer| above.put(layer));
                continue;
            }
            let mut all = Above::nothing();
            seen.iter().for_each(|layer| all.put(layer));
            all.weaken(None, folder);
            above.cover(&all);
        }
        Self { below, above, clip }
    }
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
        self.tiles[index].get_or_init(|| Sides::new(document, index))
    }

    /// What is clipped to the active layer, if there is something on it.
    pub fn clip(&self, document: &Document, index: usize) -> Option<&Above> {
        self.sides(document, index).clip.as_ref()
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
        let tinted = pixels.zip(sides.clip.as_ref()).map(|(pixels, clip)| {
            let mut pixels = Box::new(*pixels);
            tint(&mut pixels[..], &clip.add[..], &clip.gone[..]);
            pixels
        });
        match pixels {
            None if sides.below.is_none() && above.is_none() => return Patch::empty(),
            // The graphics chip puts it on the paper by itself.
            Some(pixels)
                if sides.below.is_none()
                    && above.is_none()
                    && strength == 255
                    && layer.info.blend == Blend::Normal =>
            {
                return if let Some(tinted) = &tinted {
                    Patch::new(tinted)
                } else if plain {
                    Patch::plain(pixels[0])
                } else {
                    Patch::new(pixels)
                };
            }
            _ => {}
        }
        Patch::made_by(|base| {
            match &sides.below {
                Some(below) => base.copy_from_slice(&below[..]),
                None => base.fill(solid(document.paper)),
            }
            if let Some(pixels) = tinted.as_deref().or(pixels) {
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
    use crate::folder::Folder;
    use crate::tile::pixel_parts;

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

    /// The same for clipped layers and folders, in all ways that they can come together.
    #[test]
    fn clipped_layers_and_folders_look_like_the_long_way_too() {
        let mut worst = 0;
        // Which layers are clipped, and in which folder each one is.
        for clipped in [0b00010, 0b00110, 0b01000, 0b11010, 0b11111] {
            for folders in
                [[0; 5], [1, 1, 1, 0, 0], [0, 1, 1, 1, 2], [1, 1, 2, 2, 2], [0, 0, 1, 1, 1]]
            {
                let mut document = drawing();
                for (i, folder) in folders.into_iter().enumerate() {
                    let info = &mut document.layers[i].info;
                    (info.clipped, info.folder) = (clipped >> i & 1 == 1, folder);
                }
                document.folders = [(1, 0.6), (2, 1.0)]
                    .map(|(id, opacity)| Folder { id, name: String::new(), shown: true, opacity })
                    .to_vec();
                document.forget_empty_folders();
                let wanted = on_paper(&document, 0);
                // Slowly, pixel by pixel, with fractions.
                for i in 0..TILE * TILE {
                    let slow = slowly(&document, i);
                    let quick = pixel_parts(wanted[i]);
                    let off = (0..3).map(|c| (f32::from(quick[c]) - slow[c]).abs());
                    let off = off.fold(0.0, f32::max);
                    assert!(off < 4.0, "{clipped:b} {folders:?} {i}: {quick:?}, not {slow:?}");
                }
                for active in 0..5 {
                    document.active = active;
                    let pixels = document.layers[active].tiles.get(0).cloned().unwrap();
                    let around = Around::new(&document);
                    let patch = around.patch(&document, 0, Some(pixels.pixels()), false, true);
                    for (quick, slow) in patch.pixels().iter().zip(wanted.iter()) {
                        // The graphics chip puts it on the paper.
                        let mut seen = solid(document.paper);
                        let left = 255 - part(*quick, 24);
                        seen = [0, 8, 16]
                            .map(|at| part(*quick, at) + by_255(part(seen, at) * left))
                            .iter()
                            .rev()
                            .fold(255, |all, part| all << 8 | part);
                        let [quick, slow] = [seen, *slow].map(pixel_parts);
                        let off = quick.iter().zip(&slow).map(|(a, b)| a.abs_diff(*b)).max();
                        worst = worst.max(off.unwrap());
                        assert!(
                            off <= Some(5),
                            "{clipped:b} {folders:?} {active}: {quick:?} {slow:?}"
                        );
                    }
                }
            }
        }
        assert!(worst > 0);
    }

    fn slowly(document: &Document, i: usize) -> [f32; 3] {
        let mix = |below: [f32; 3], color: [f32; 3], alpha: f32, blend| {
            [0, 1, 2].map(|c| {
                let new = match blend {
                    Blend::Normal => color[c],
                    Blend::Multiply => color[c] * below[c] / 255.0,
                    Blend::Screen => color[c] + below[c] - color[c] * below[c] / 255.0,
                };
                below[c] + (new - below[c]) * alpha
            })
        };
        let read = |layer: &Layer| {
            let [r, g, b, a] = pixel_parts(layer.tiles.get(0).unwrap().pixels()[i]).map(f32::from);
            ([r, g, b], a / 255.0 * layer.info.opacity)
        };
        let mut below = document.paper.map(f32::from);
        for (run, folder) in runs(document, 0..document.layers.len()) {
            let before = below;
            let mut first = 0;
            while first < run.len() {
                let end = first + end_of_group(&run[first..]);
                let (mut color, alpha) = read(&run[first]);
                for clip in &run[first + 1..end] {
                    let (over, alpha) = read(clip);
                    color = mix(color, over, alpha, clip.info.blend);
                }
                below = mix(below, color, alpha, run[first].info.blend);
                first = end;
            }
            below = mix(before, below, folder as f32 / 255.0, Blend::Normal);
        }
        below
    }

    #[test]
    fn merging_a_clipped_layer_changes_nothing() {
        let mut document = drawing();
        document.layers[2].info.clipped = true;
        document.active = 2;
        let before = on_paper(&document, 0);
        assert!(document.merge_down());
        assert_eq!((document.layers.len(), document.layers[1].info.opacity), (4, 0.7));
        assert_eq!(on_paper(&document, 0), before);
        // The other way round it would look different.
        document.layers[2].info.clipped = true;
        assert!(document.no_merge().is_some());
        document.active = 3;
        assert!(document.no_merge().is_some() && !document.merge_down());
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
