//! A drawing with its layers.

use std::fmt;
use std::sync::Arc;

use rayon::prelude::*;

use crate::flat::{Blend, clipped_into, merged, on_paper};
use crate::folder::Folder;
use crate::mask::Mask;
use crate::tile::{TILE, Tile, Tiles, pixel_parts};

/// The longest side that every graphics chip of the last ten years can show.
pub const MAX_SIDE: u32 = 16384;

/// Everything about a layer but its pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerInfo {
    /// Stays the same for as long as the layer exists, also in the file.
    pub id: u32,
    pub name: String,
    pub shown: bool,
    /// From 0 to 1.
    pub opacity: f32,
    pub blend: Blend,
    /// Paint only goes where some is already.
    pub locked: bool,
    /// Only seen where the next layer below it that is not clipped has paint.
    pub clipped: bool,
    /// The number of the folder that it is in, or 0.
    pub folder: u32,
}

impl LayerInfo {
    pub fn new(id: u32, name: String) -> Self {
        Self {
            id,
            name,
            shown: true,
            opacity: 1.0,
            blend: Blend::Normal,
            locked: false,
            clipped: false,
            folder: 0,
        }
    }
}

#[derive(Clone)]
pub struct Layer {
    pub info: LayerInfo,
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
    /// In no order. The layers of one lie one after the other, and there is always one.
    pub folders: Vec<Folder>,
    /// The place in `layers` of the one that is drawn on.
    pub active: usize,
    /// The numbers of other layers that are meant together with the active one, for what can be
    /// done with several. Some may not be there any more. It is not saved, and no step of undo.
    pub also: Vec<u32>,
    /// Only in here can anything change. `None` is everywhere.
    pub selection: Option<Arc<Mask>>,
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
        let (layers, folders, active, selection) = (Vec::new(), Vec::new(), 0, None);
        let also = Vec::new();
        Ok(Self { width, height, paper: [255; 3], layers, folders, active, also, selection })
    }

    pub(crate) fn no_tiles(&self) -> Tiles {
        Tiles::new(self.width as usize, self.height as usize)
    }

    /// Every layer is empty afterwards.
    pub(crate) fn empty_with_size(&mut self, [width, height]: [u32; 2]) {
        (self.width, self.height) = (width, height);
        let nothing = self.no_tiles();
        self.layers.iter_mut().for_each(|layer| layer.tiles.clone_from(&nothing));
    }

    /// Adds an empty layer on top.
    pub fn add_layer(&mut self, id: u32, name: String) -> &mut Layer {
        self.layers.push(Layer { info: LayerInfo::new(id, name), tiles: self.no_tiles() });
        self.layers.last_mut().unwrap()
    }

    /// The color that is seen at this place, with all layers and the paper. `None` beside it.
    pub fn color_at(&self, [x, y]: [f64; 2]) -> Option<[u8; 3]> {
        let inside = |place: f64, side: u32| (0.0..f64::from(side)).contains(&place);
        if !(inside(x, self.width) && inside(y, self.height)) {
            return None;
        }
        let (x, y) = (x as usize, y as usize);
        let index = y / TILE * (self.width as usize).div_ceil(TILE) + x / TILE;
        let [r, g, b, _] = pixel_parts(on_paper(self, index)[y % TILE * TILE + x % TILE]);
        Some([r, g, b])
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn active_layer(&self) -> &Layer {
        &self.layers[self.active]
    }

    pub fn place_of(&self, id: u32) -> Option<usize> {
        self.layers.iter().position(|layer| layer.info.id == id)
    }

    pub fn layer(&self, id: u32) -> Option<&Layer> {
        self.layers.iter().find(|layer| layer.info.id == id)
    }

    pub fn layer_mut(&mut self, id: u32) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|layer| layer.info.id == id)
    }

    // What the user does with layers. Undo comes from `Change::between`.

    fn free_id(&self) -> u32 {
        self.layers.iter().map(|layer| layer.info.id).max().unwrap_or(0) + 1
    }

    /// An empty layer above the active one, which it becomes. Between clipped layers it is
    /// clipped too, so that the others stay as they are.
    pub fn new_layer(&mut self) {
        let names = |name: &str| self.layers.iter().any(|layer| layer.info.name == name);
        let number = (self.layers.len() + 1..).find(|n| !names(&format!("Layer {n}")));
        let name = format!("Layer {}", number.expect("some number is free"));
        let folder = self.active_layer().info.folder;
        let clipped = self.group_of(self.active).end > self.active + 1;
        let info = LayerInfo { clipped, folder, ..LayerInfo::new(self.free_id(), name) };
        let layer = Layer { info, tiles: self.no_tiles() };
        self.active += 1;
        self.layers.insert(self.active, layer);
    }

    /// The copy of the active layer lies above it.
    pub fn copy_layer(&mut self) {
        let mut layer = self.active_layer().clone();
        layer.info.id = self.free_id();
        layer.info.name.push_str(" copy");
        self.active += 1;
        self.layers.insert(self.active, layer);
    }

    /// The last layer can't be deleted.
    pub fn delete_layer(&mut self) -> bool {
        if self.layers.len() < 2 {
            return false;
        }
        // What was clipped to it is not suddenly clipped to something else.
        let group = self.group_of(self.active);
        if group.start == self.active {
            self.layers[group].iter_mut().for_each(|layer| layer.info.clipped = false);
        }
        self.layers.remove(self.active);
        self.active = self.active.saturating_sub(1);
        self.forget_empty_folders();
        true
    }

    /// Why the active layer can't be merged with the one below, if so.
    pub fn no_merge(&self) -> Option<&'static str> {
        let Some(below) = self.active.checked_sub(1) else {
            return Some("There is no layer below");
        };
        let (high, low) = (&self.active_layer().info, &self.layers[below].info);
        let clips = self
            .layers
            .get(self.active + 1)
            .is_some_and(|next| next.info.clipped && next.info.folder == high.folder);
        if high.folder != low.folder {
            Some("The layer below is not in the same folder")
        } else if !(self.is_seen(self.active) && self.is_seen(below)) {
            Some("One of the two layers is hidden")
        } else if !high.clipped && low.clipped {
            Some("The layer below is clipped. Merge that one down first")
        } else if !high.clipped && clips {
            Some("Merge the layer above first, which is clipped to this one")
        } else {
            None
        }
    }

    /// Makes one layer of the active one and the one below.
    pub fn merge_down(&mut self) -> bool {
        if self.no_merge().is_some() {
            return false;
        }
        let below = self.active - 1;
        let into = self.group_of(self.active).start == below;
        let high = self.layers.remove(self.active);
        let low = &mut self.layers[below];
        let tiles: Vec<_> = (0..low.tiles.len())
            .into_par_iter()
            .map(|index| {
                if into {
                    let low = low.tiles.get(index)?;
                    return Some(clipped_into(low, &high, index));
                }
                merged(low, &high, index).map(|pixels| Tile::from_pixels(&pixels))
            })
            .collect();
        for (index, tile) in tiles.into_iter().enumerate() {
            low.tiles.set(index, tile);
        }
        if !into {
            low.info.opacity = 1.0;
        }
        self.active = below;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::pixel;

    #[test]
    fn odd_sizes_are_refused() {
        for (width, height) in [(0, 10), (10, 0), (MAX_SIDE + 1, 10)] {
            assert_eq!(Document::new(width, height).err(), Some(SizeError));
        }
        assert_eq!(Document::new(1, MAX_SIDE).unwrap().layers.len(), 1);
    }

    fn names(document: &Document) -> Vec<&str> {
        document.layers.iter().map(|layer| layer.info.name.as_str()).collect()
    }

    fn paint(document: &mut Document, color: [u8; 4]) {
        let active = document.active;
        let pixels = [pixel(color); TILE * TILE];
        document.layers[active].tiles.set(0, Some(Tile::from_pixels(&pixels)));
    }

    #[test]
    fn layers_can_be_arranged() {
        let mut document = Document::new(200, 100).unwrap();
        document.new_layer();
        document.active = 0;
        document.new_layer();
        assert_eq!((names(&document), document.active), (vec!["Layer 1", "Layer 3", "Layer 2"], 1));
        document.copy_layer();
        assert_eq!(names(&document), ["Layer 1", "Layer 3", "Layer 3 copy", "Layer 2"]);
        let id = document.active_layer().info.id;
        document.move_layer(id, 0);
        assert_eq!((document.active, names(&document)[0]), (0, "Layer 3 copy"));
        document.move_layer(1, 99);
        assert_eq!((document.active, names(&document)[3]), (0, "Layer 1"));
        assert!(document.delete_layer() && document.delete_layer() && document.delete_layer());
        assert!(!document.delete_layer());
        assert_eq!(names(&document), ["Layer 1"]);
    }

    #[test]
    fn merged_layers_look_the_same() {
        let mut document = Document::new(200, 100).unwrap();
        paint(&mut document, [200, 100, 50, 255]);
        document.new_layer();
        paint(&mut document, [100, 255, 0, 128]);
        document.layers[1].info.opacity = 0.5;
        for blend in Blend::ALL {
            let mut document = document.clone();
            document.layers[1].info.blend = blend;
            let before = document.color_at([5.0, 5.0]).unwrap();
            assert!(document.merge_down());
            let after = document.color_at([5.0, 5.0]).unwrap();
            assert!(before.iter().zip(&after).all(|(a, b)| a.abs_diff(*b) <= 1), "{blend:?}");
            assert_eq!((document.layers.len(), document.active), (1, 0));
            assert!(!document.merge_down());
        }
    }
}
