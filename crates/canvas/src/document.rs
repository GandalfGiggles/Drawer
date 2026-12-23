//! A drawing with its layers.

use std::fmt;

use crate::tile::{Tiles, pixel_parts};

/// The longest side that every graphics chip of the last ten years can show.
pub const MAX_SIDE: u32 = 16384;

#[derive(Clone)]
pub struct Layer {
    /// Stays the same for as long as the layer exists, also in the file.
    pub id: u32,
    pub name: String,
    pub tiles: Tiles,
}

/// A copy is quick and shares the pixels, see [`Tiles`].
#[derive(Clone)]
pub struct Document {
    width: u32,
    height: u32,
    /// What shows where nothing is drawn: red, green, blue.
    pub paper: [u8; 3],
    /// From the lowest to the highest.
    pub layers: Vec<Layer>,
    /// The place in `layers` of the one that is drawn on.
    pub active: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct SizeError;

impl fmt::Display for SizeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a drawing can be 1 to {MAX_SIDE} pixels wide and high")
    }
}

impl std::error::Error for SizeError {}

impl Document {
    /// White paper with one empty layer.
    pub fn new(width: u32, height: u32) -> Result<Self, SizeError> {
        let mut document = Self::without_layers(width, height)?;
        document.add_layer(1, "Layer 1".to_owned());
        Ok(document)
    }

    /// For opening files. Layers have to be added before anything is drawn.
    pub fn without_layers(width: u32, height: u32) -> Result<Self, SizeError> {
        let fits = |side| (1..=MAX_SIDE).contains(&side);
        if !fits(width) || !fits(height) {
            return Err(SizeError);
        }
        Ok(Self { width, height, paper: [255; 3], layers: Vec::new(), active: 0 })
    }

    /// Adds an empty layer on top.
    pub fn add_layer(&mut self, id: u32, name: String) -> &mut Layer {
        let tiles = Tiles::new(self.width as usize, self.height as usize);
        self.layers.push(Layer { id, name, tiles });
        self.layers.last_mut().unwrap()
    }

    /// The color that is seen at this place, with all layers and the paper. `None` beside it.
    pub fn color_at(&self, [x, y]: [f64; 2]) -> Option<[u8; 3]> {
        let inside = |place: f64, side: u32| (0.0..f64::from(side)).contains(&place);
        if !(inside(x, self.width) && inside(y, self.height)) {
            return None;
        }
        let mut seen = self.paper.map(f32::from);
        for layer in &self.layers {
            let [color @ .., alpha] = pixel_parts(layer.tiles.pixel(x as usize, y as usize));
            let alpha = f32::from(alpha) / 255.0;
            for (seen, color) in seen.iter_mut().zip(color) {
                *seen += (f32::from(color) - *seen) * alpha;
            }
        }
        Some(seen.map(|color| color.round() as u8))
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn layer(&self, id: u32) -> Option<&Layer> {
        self.layers.iter().find(|layer| layer.id == id)
    }

    pub fn layer_mut(&mut self, id: u32) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|layer| layer.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_sizes_are_refused() {
        for (width, height) in [(0, 10), (10, 0), (MAX_SIDE + 1, 10)] {
            assert_eq!(Document::new(width, height).err(), Some(SizeError));
        }
        assert_eq!(Document::new(1, MAX_SIDE).unwrap().layers.len(), 1);
    }
}
