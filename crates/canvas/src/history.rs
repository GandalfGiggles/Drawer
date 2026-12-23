//! Undo and redo. Each step keeps only the tiles that it changed.

use std::collections::VecDeque;
use std::sync::Arc;

use crate::document::{Document, Layer, LayerInfo};
use crate::mask::Mask;
use crate::pack::{pack, unpack};
use crate::tile::{TILE, Tile};

/// Memory for undo. Older steps are packed, so this is enough for thousands of lines.
const MOST_BYTES: usize = 400 << 20;
const PLAIN_BYTES: usize = TILE * TILE * 4;
/// So many of the newest steps are never packed.
const STAY_PLAIN: usize = 3;

/// What is known about the layers, and which one is active.
#[derive(Clone, Debug, PartialEq)]
struct List {
    layers: Vec<LayerInfo>,
    active: u32,
}

impl List {
    fn of(document: &Document) -> Self {
        let layers = document.layers.iter().map(|layer| layer.info.clone()).collect();
        Self { layers, active: document.active_layer().info.id }
    }
}

/// How everything was that one step changed.
#[derive(Default)]
pub struct Change {
    /// The layer, the place on it, and what was there.
    tiles: Vec<(u32, usize, Option<Arc<Tile>>)>,
    list: Option<List>,
    selection: Option<Option<Arc<Mask>>>,
    /// Only if it is another one now. Then all tiles there were are in `tiles`.
    size: Option<[u32; 2]>,
}

fn size(document: &Document) -> [u32; 2] {
    [document.width(), document.height()]
}

impl Change {
    /// Only pixels on one layer: places of tiles, and what was there.
    pub fn on_layer(layer: u32, before: Vec<(usize, Option<Arc<Tile>>)>) -> Self {
        let tiles = before.into_iter().map(|(index, tile)| (layer, index, tile)).collect();
        Self { tiles, ..Default::default() }
    }

    /// On how many tiles the pixels changed.
    pub fn tile_count(&self) -> usize {
        self.tiles.len()
    }

    /// Whatever is different. A copy from before costs next to nothing, so anything can be done
    /// to a drawing without counting what it was.
    pub fn between(before: &Document, after: &Document) -> Option<Self> {
        let list = Some(List::of(before)).filter(|list| list.layers != List::of(after).layers);
        let selection = (!same_selection(before, after)).then(|| before.selection.clone());
        if size(before) != size(after) {
            let tiles = before.layers.iter().flat_map(|layer| {
                let filled = layer.tiles.filled();
                filled.map(|(index, tile)| (layer.info.id, index, Some(Arc::clone(tile))))
            });
            return Some(Self {
                tiles: tiles.collect(),
                list,
                selection,
                size: Some(size(before)),
            });
        }
        let nothing = before.no_tiles();
        let layer = |document: &Document, id| {
            document.layer(id).map_or_else(|| nothing.clone(), |layer| layer.tiles.clone())
        };
        let new = after.layers.iter().filter(|layer| before.layer(layer.info.id).is_none());
        let mut tiles = Vec::new();
        for id in before.layers.iter().chain(new).map(|layer| layer.info.id) {
            let (old, new) = (layer(before, id), layer(after, id));
            for index in 0..old.len() {
                if !same_tile(old.get(index), new.get(index)) {
                    tiles.push((id, index, old.get(index).cloned()));
                }
            }
        }
        let any = !tiles.is_empty() || list.is_some() || selection.is_some();
        any.then_some(Self { tiles, list, selection, size: None })
    }
}

fn same_tile(a: Option<&Arc<Tile>>, b: Option<&Arc<Tile>>) -> bool {
    a.map(|tile| tile.stamp()) == b.map(|tile| tile.stamp())
}

fn same_selection(a: &Document, b: &Document) -> bool {
    match (&a.selection, &b.selection) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// The tiles that look different now. Both drawings have the same size.
pub fn look_changes(before: &Document, after: &Document) -> Vec<usize> {
    let count = before.no_tiles().len();
    let mut changed = vec![false; count];
    let there = |document: &Document, id| document.layer(id).is_some();
    let kept = |document: &Document, other: &Document| -> Vec<u32> {
        let ids = document.layers.iter().map(|layer| layer.info.id);
        ids.filter(|&id| there(other, id)).collect()
    };
    // Where the layers are in both, one under the other.
    let (old_order, new_order) = (kept(before, after), kept(after, before));
    let look = |info: &LayerInfo| (info.shown, info.opacity, info.blend);
    for layer in before.layers.iter().chain(&after.layers) {
        let id = layer.info.id;
        let twins = (before.layer(id), after.layer(id));
        let moved = old_order.iter().position(|&other| other == id)
            != new_order.iter().position(|&other| other == id);
        match twins {
            (Some(old), Some(new)) if !moved && look(&old.info) == look(&new.info) => {
                for (index, changed) in changed.iter_mut().enumerate() {
                    *changed |= !same_tile(old.tiles.get(index), new.tiles.get(index));
                }
            }
            _ => layer.tiles.filled().for_each(|(index, _)| changed[index] = true),
        }
    }
    (0..count).filter(|&index| changed[index]).collect()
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
    tiles: Vec<(u32, usize, Kept)>,
    list: Option<List>,
    selection: Option<Option<Arc<Mask>>>,
    size: Option<[u32; 2]>,
    /// How many of the tiles, from the front, are packed.
    packed: usize,
    /// The state of the drawing that taking or repeating this step leads to.
    state: u64,
}

impl Step {
    fn bytes(&self) -> usize {
        self.tiles.iter().map(|(.., kept)| kept.bytes()).sum()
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
        let Change { tiles, list, selection, size } = change;
        let tiles = tiles.into_iter().map(|(id, i, tile)| (id, i, Kept::new(tile))).collect();
        let step = Step { tiles, list, selection, size, packed: 0, state: self.state };
        self.bytes += step.bytes();
        self.done.push_back(step);
        self.state = self.next_state;
        self.next_state += 1;
        // The newest step always stays, even if it is huge.
        while self.bytes > self.most_bytes && self.done.len() > 1 {
            self.bytes -= self.done.pop_front().map_or(0, |step| step.bytes());
        }
    }

    /// The last step goes on, such as a slider that is still moving. It stays one step, but the
    /// drawing has another state now.
    pub fn go_on(&mut self) {
        self.state = self.next_state;
        self.next_state += 1;
    }

    /// Takes the last step back. Returns whether there was one.
    pub fn undo(&mut self, document: &mut Document) -> bool {
        let Some(mut step) = self.done.pop_back() else { return false };
        self.swap(&mut step, document);
        self.undone.push(step);
        true
    }

    /// Repeats the last step that was taken back.
    pub fn redo(&mut self, document: &mut Document) -> bool {
        let Some(mut step) = self.undone.pop() else { return false };
        self.swap(&mut step, document);
        self.done.push_back(step);
        true
    }

    /// Exchanges what a step keeps with what is in the drawing. That turns undo into redo and
    /// the other way round.
    fn swap(&mut self, step: &mut Step, document: &mut Document) {
        self.bytes -= step.bytes();
        let now = step.list.is_some().then(|| List::of(document));
        // With another size nothing stays at its place, so everything is exchanged.
        let everything = step.size.map(|other| {
            step.size = Some(size(document));
            let layers = document.layers.iter();
            let tiles = layers.flat_map(|layer| {
                let filled = layer.tiles.filled();
                filled.map(|(i, tile)| (layer.info.id, i, Kept::Plain(Arc::clone(tile))))
            });
            let tiles: Vec<_> = tiles.collect();
            document.empty_with_size(other);
            tiles
        });
        // Layers that come back have to be there before their pixels.
        for info in step.list.iter().flat_map(|list| &list.layers) {
            if document.layer(info.id).is_none() {
                let tiles = document.no_tiles();
                document.layers.push(Layer { info: info.clone(), tiles });
            }
        }
        for (layer, index, kept) in &mut step.tiles {
            let layer = document.layer_mut(*layer).expect("a step knows its layers");
            let tile = std::mem::replace(kept, Kept::Nothing).tile();
            *kept = Kept::new(layer.tiles.set(*index, tile));
        }
        if let Some(everything) = everything {
            step.tiles = everything;
        }
        if let Some(list) = std::mem::replace(&mut step.list, now) {
            let mut layers = std::mem::take(&mut document.layers);
            for info in list.layers {
                let place = layers.iter().position(|layer| layer.info.id == info.id);
                let tiles = layers.swap_remove(place.expect("added above")).tiles;
                document.layers.push(Layer { info, tiles });
            }
            document.active = document.place_of(list.active).unwrap_or(0);
        }
        if let Some(selection) = &mut step.selection {
            std::mem::swap(selection, &mut document.selection);
        }
        step.packed = 0;
        std::mem::swap(&mut self.state, &mut step.state);
        self.bytes += step.bytes();
    }

    /// Packs one more tile, for when there is nothing else to do. The newest steps stay as they
    /// are, so undo is instant. Returns whether there was something to pack.
    pub fn pack_some(&mut self) -> bool {
        // Packed steps come first, then the others.
        let not_packed = |step: &&mut Step| step.packed < step.tiles.len();
        let steps = self.done.iter_mut().rev().skip(STAY_PLAIN);
        let Some(step) = steps.take_while(not_packed).last() else { return false };
        let kept = &mut step.tiles[step.packed].2;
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
        let id = layer.info.id;
        let mut tile = layer.tiles.get(index).cloned().unwrap_or_else(Tile::empty);
        Tile::change(&mut tile).fill(pixel([value, value, value, 255]));
        let before = vec![(index, layer.tiles.set(index, Some(tile)))];
        history.push(Change::on_layer(id, before));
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
            assert!(history.undo(&mut document));
            assert_eq!(&(look(&document), history.state()), old);
            history.pack_some();
        }
        assert!(!history.can_undo() && !history.undo(&mut document));
        assert!(document.layers[0].tiles.is_empty());
        for new in &looks[1..] {
            assert!(history.redo(&mut document));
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
    /// Everything about a drawing, to compare.
    type Whole = ([u32; 2], List, Vec<Vec<Option<u64>>>, Option<Mask>);

    fn whole(document: &Document) -> Whole {
        let stamps = |layer: &Layer| {
            (0..layer.tiles.len()).map(|i| layer.tiles.get(i).map(|tile| tile.stamp())).collect()
        };
        let selection = document.selection.as_deref().cloned();
        (
            size(document),
            List::of(document),
            document.layers.iter().map(stamps).collect(),
            selection,
        )
    }

    #[test]
    fn everything_about_layers_can_be_undone() {
        let mut document = Document::new(256, 256).unwrap();
        let mut history = History::default();
        paint(&mut document, &mut history, 1, 50);
        let steps: [fn(&mut Document); 13] = [
            |document| document.new_layer(),
            |document| {
                document.layers[1].tiles.set(2, Some(Tile::from_pixels(&[7; TILE * TILE])));
            },
            |document| document.layers[1].info.opacity = 0.5,
            |document| document.copy_layer(),
            |document| document.move_layer(1, 2),
            |document| document.selection = Some(Mask::everything(256, 256).into()),
            |document| assert!(document.delete_layer()),
            |document| assert!(document.merge_down() || document.delete_layer()),
            |document| document.selection = None,
            |document| *document = document.cropped([10, 20, 140, 90]),
            |document| *document = document.resized(500, 300).unwrap(),
            |document| document.new_layer(),
            |document| {
                document.delete_layer();
                *document = document.cropped([0, 0, 1, 1]);
            },
        ];
        let mut looks = vec![whole(&document)];
        for step in steps {
            let before = document.clone();
            step(&mut document);
            history.push(Change::between(&before, &document).unwrap());
            looks.push(whole(&document));
        }
        for _ in 0..2 {
            for old in looks.iter().rev().skip(1) {
                assert!(history.undo(&mut document));
                assert_eq!(&whole(&document), old);
                while history.pack_some() {}
            }
            for new in &looks[1..] {
                assert!(history.redo(&mut document));
                assert_eq!(&whole(&document), new);
            }
        }
        assert!(Change::between(&document.clone(), &document).is_none());
    }

    #[test]
    fn only_what_looks_different_is_shown_again() {
        let mut document = Document::new(256, 256).unwrap();
        for i in 0..2 {
            document.new_layer();
            document.layers[i].tiles.set(i, Some(Tile::empty()));
        }
        let changed = |change: fn(&mut Document)| {
            let mut after = document.clone();
            change(&mut after);
            look_changes(&document, &after)
        };
        assert!(changed(|_| {}).is_empty());
        assert!(changed(|d| d.new_layer()).is_empty());
        assert!(changed(|d| d.layers[0].info.name.clear()).is_empty());
        assert_eq!(changed(|d| d.layers[1].info.opacity = 0.1), [1]);
        assert_eq!(changed(|d| drop(d.layers[2].tiles.set(3, Some(Tile::empty())))), [3]);
        assert_eq!(changed(|d| d.move_layer(1, 1)), [0, 1]);
        assert_eq!(changed(|d| drop(d.layers.remove(0))), [0]);
    }
}
