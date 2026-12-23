//! Undo and redo. Each step keeps only the tiles that it changed.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::document::Document;
use crate::pack::{pack, unpack};
use crate::tile::{TILE, Tile};

/// Memory for undo. Older steps are packed, so this is enough for thousands of lines.
const MOST_BYTES: usize = 400 << 20;
const PLAIN_BYTES: usize = TILE * TILE * 4;
/// So many of the newest steps are never packed.
const STAY_PLAIN: usize = 3;

/// What one step changed on one layer.
pub struct Change {
    pub layer: u32,
    /// Places of tiles, and what was there before.
    pub before: Vec<(usize, Option<Arc<Tile>>)>,
}

enum Kept {
    Nothing,
    Plain(Arc<Tile>),
    Packed { stamp: u64, bytes: Box<[u8]> },
}

impl Kept {
    fn new(tile: Option<Arc<Tile>>) -> Self {
        tile.map_or(Self::Nothing, Self::Plain)
    }

    fn bytes(&self) -> usize {
        match self {
            Self::Nothing => 0,
            Self::Plain(_) => PLAIN_BYTES,
            Self::Packed { bytes, .. } => bytes.len(),
        }
    }

    fn tile(self) -> Option<Arc<Tile>> {
        match self {
            Self::Nothing => None,
            Self::Plain(tile) => Some(tile),
            Self::Packed { stamp, bytes } => {
                let pixels = unpack(&bytes).expect("undo was packed by Drawer itself");
                Some(Tile::with_stamp(&pixels, stamp))
            }
        }
    }
}

struct Step {
    layer: u32,
    tiles: Vec<(usize, Kept)>,
    /// How many of the tiles, from the front, are packed.
    packed: usize,
    /// The state of the drawing that taking or repeating this step leads to.
    state: u64,
}

impl Step {
    fn bytes(&self) -> usize {
        self.tiles.iter().map(|(_, kept)| kept.bytes()).sum()
    }
}

/// Every state of the drawing has a number. After undo the number is the old one again, so it
/// can be told whether a drawing still is as it was saved.
pub struct History {
    done: VecDeque<Step>,
    undone: Vec<Step>,
    bytes: usize,
    most_bytes: usize,
    state: u64,
    next_state: u64,
}

impl Default for History {
    fn default() -> Self {
        Self::with_memory(MOST_BYTES)
    }
}

impl History {
    fn with_memory(most_bytes: usize) -> Self {
        let (done, undone) = Default::default();
        Self { done, undone, bytes: 0, most_bytes, state: 0, next_state: 1 }
    }

    pub fn state(&self) -> u64 {
        self.state
    }

    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// Remembers something that was just done.
    pub fn push(&mut self, change: Change) {
        for step in self.undone.drain(..) {
            self.bytes -= step.bytes();
        }
        let tiles = change.before.into_iter().map(|(i, tile)| (i, Kept::new(tile))).collect();
        let step = Step { layer: change.layer, tiles, packed: 0, state: self.state };
        self.bytes += step.bytes();
        self.done.push_back(step);
        self.state = self.next_state;
        self.next_state += 1;
        // The newest step always stays, even if it is huge.
        while self.bytes > self.most_bytes && self.done.len() > 1 {
            self.bytes -= self.done.pop_front().map_or(0, |step| step.bytes());
        }
    }

    /// Takes the last step back. Returns the layer and the tiles that changed.
    pub fn undo(&mut self, document: &mut Document) -> Option<(u32, Vec<usize>)> {
        let mut step = self.done.pop_back()?;
        let changed = self.swap(&mut step, document);
        self.undone.push(step);
        Some(changed)
    }

    /// Repeats the last step that was taken back.
    pub fn redo(&mut self, document: &mut Document) -> Option<(u32, Vec<usize>)> {
        let mut step = self.undone.pop()?;
        let changed = self.swap(&mut step, document);
        self.done.push_back(step);
        Some(changed)
    }

    /// Exchanges what a step keeps with what is in the drawing. That turns undo into redo and
    /// the other way round.
    fn swap(&mut self, step: &mut Step, document: &mut Document) -> (u32, Vec<usize>) {
        self.bytes -= step.bytes();
        let layer = document.layer_mut(step.layer).expect("a step belongs to a layer");
        for (index, kept) in &mut step.tiles {
            let tile = std::mem::replace(kept, Kept::Nothing).tile();
            *kept = Kept::new(layer.tiles.set(*index, tile));
        }
        step.packed = 0;
        std::mem::swap(&mut self.state, &mut step.state);
        self.bytes += step.bytes();
        (step.layer, step.tiles.iter().map(|&(index, _)| index).collect())
    }

    /// Packs one more tile, for when there is nothing else to do. The newest steps stay as they
    /// are, so undo is instant. Returns whether there was something to pack.
    pub fn pack_some(&mut self) -> bool {
        // Packed steps come first, then the others.
        let not_packed = |step: &&mut Step| step.packed < step.tiles.len();
        let steps = self.done.iter_mut().rev().skip(STAY_PLAIN);
        let Some(step) = steps.take_while(not_packed).last() else { return false };
        let kept = &mut step.tiles[step.packed].1;
        step.packed += 1;
        if let Kept::Plain(tile) = kept {
            let packed = Kept::Packed { stamp: tile.stamp(), bytes: pack(tile.pixels()).into() };
            self.bytes = self.bytes + packed.bytes() - kept.bytes();
            *kept = packed;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::pixel;

    /// Colours one tile completely, as a stroke would.
    fn paint(document: &mut Document, history: &mut History, index: usize, value: u8) {
        let layer = &mut document.layers[0];
        let mut tile = layer.tiles.get(index).cloned().unwrap_or_else(Tile::empty);
        Tile::change(&mut tile).fill(pixel([value, value, value, 255]));
        let before = vec![(index, layer.tiles.set(index, Some(tile)))];
        history.push(Change { layer: layer.id, before });
    }

    fn look(document: &Document) -> Vec<u32> {
        (0..4).map(|i| document.layers[0].tiles.get(i).map_or(0, |t| t.pixels()[5])).collect()
    }

    #[test]
    fn there_and_back_again() {
        let mut document = Document::new(256, 256).unwrap();
        let mut history = History::default();
        let mut looks = vec![(look(&document), history.state())];
        for i in 0..12 {
            paint(&mut document, &mut history, i % 4, i as u8 + 1);
            looks.push((look(&document), history.state()));
        }
        while history.pack_some() {}
        for old in looks.iter().rev().skip(1) {
            assert_eq!(history.undo(&mut document).map(|(layer, _)| layer), Some(1));
            assert_eq!(&(look(&document), history.state()), old);
            history.pack_some();
        }
        assert!(!history.can_undo() && history.undo(&mut document).is_none());
        assert!(document.layers[0].tiles.is_empty());
        for new in &looks[1..] {
            history.redo(&mut document).unwrap();
            assert_eq!(&(look(&document), history.state()), new);
        }
        assert!(!history.can_redo());
    }

    #[test]
    fn something_new_ends_redo() {
        let mut document = Document::new(256, 256).unwrap();
        let mut history = History::default();
        paint(&mut document, &mut history, 0, 1);
        let first = history.state();
        history.undo(&mut document);
        paint(&mut document, &mut history, 0, 2);
        assert!(!history.can_redo());
        assert_ne!(history.state(), first);
    }

    #[test]
    fn packing_keeps_the_stamp() {
        let mut document = Document::new(256, 256).unwrap();
        let mut history = History::default();
        paint(&mut document, &mut history, 0, 1);
        let stamp = document.layers[0].tiles.get(0).unwrap().stamp();
        for i in 0..8 {
            paint(&mut document, &mut history, 0, i);
        }
        while history.pack_some() {}
        for _ in 0..8 {
            history.undo(&mut document);
        }
        assert_eq!(document.layers[0].tiles.get(0).unwrap().stamp(), stamp);
    }

    #[test]
    fn memory_has_a_limit() {
        let mut document = Document::new(256, 256).unwrap();
        let mut history = History::with_memory(10 * PLAIN_BYTES);
        for i in 0..50 {
            paint(&mut document, &mut history, i % 4, i as u8);
            let real: usize = history.done.iter().map(Step::bytes).sum();
            assert_eq!(history.bytes, real);
        }
        assert_eq!(history.done.len(), 10);
        while history.pack_some() {}
        assert!(history.bytes < 4 * PLAIN_BYTES, "{}", history.bytes);
    }
}
