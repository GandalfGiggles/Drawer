//! Undo and redo. Each step keeps only the tiles that it changed.

use std::collections::VecDeque;
use std::sync::Arc;

use rayon::prelude::*;

use crate::document::{Document, Layer, LayerInfo};
use crate::folder::Folder;
use crate::mask::{Cover, Mask};
use crate::pack::{pack, pack_cover, unpack, unpack_cover};
use crate::tile::{TILE, Tile};

/// Memory for undo. Older steps are packed, so this is enough for thousands of lines.
const MOST_BYTES: usize = 400 << 20;
const PLAIN_BYTES: usize = TILE * TILE * 4;
/// So many of the newest steps are not packed, as long as there is enough memory.
const STAY_PLAIN: usize = 3;
/// How many tiles are packed together if there is too much, or unpacked together.
const TOGETHER: usize = 256;

/// What is known about the layers, and which one is active.
#[derive(Clone, Debug, PartialEq)]
struct List {
    layers: Vec<LayerInfo>,
    folders: Vec<Folder>,
    active: u32,
}

impl List {
    fn of(document: &Document) -> Self {
        let layers = document.layers.iter().map(|layer| layer.info.clone()).collect();
        let folders = document.folders.clone();
        Self { layers, folders, active: document.active_layer().info.id }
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
        let now = List::of(after);
        let list = Some(List::of(before))
            .filter(|list| (&list.layers, &list.folders) != (&now.layers, &now.folders));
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
    // Also what it is clipped to, and its folder.
    let look = |document: &Document, info: &LayerInfo| {
        let place = document.place_of(info.id).expect("it is from there");
        let base = document.group_of(place).start;
        let base = (base != place).then(|| document.layers[base].info.id);
        let folder = document.folder(info.folder).map(|folder| (folder.shown, folder.opacity));
        (info.shown, info.opacity, info.blend, base, folder)
    };
    for layer in before.layers.iter().chain(&after.layers) {
        let id = layer.info.id;
        let twins = (before.layer(id), after.layer(id));
        let moved = old_order.iter().position(|&other| other == id)
            != new_order.iter().position(|&other| other == id);
        match twins {
            (Some(old), Some(new))
                if !moved && look(before, &old.info) == look(after, &new.info) =>
            {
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

    /// Returns how many bytes it needed before and needs now.
    fn pack(&mut self) -> [usize; 2] {
        let before = self.bytes();
        if let Self::Plain(tile) = self {
            *self = Self::Packed { stamp: tile.stamp(), bytes: pack(tile.pixels()).into() };
        }
        [before, self.bytes()]
    }

    fn unpack(&mut self) {
        if let Self::Packed { stamp, bytes } = self {
            let pixels = unpack(bytes).expect("undo was packed by Drawer itself");
            *self = Self::Plain(Tile::with_stamp(&pixels, *stamp));
        }
    }

    fn tile(mut self) -> Option<Arc<Tile>> {
        self.unpack();
        match self {
            Self::Plain(tile) => Some(tile),
            _ => None,
        }
    }
}

/// A selection. One of something with many colors is nearly as big as a layer.
struct KeptMask {
    mask: Option<Arc<Mask>>,
    /// The tiles that are packed. Meanwhile the mask has nothing there.
    packed: Vec<(usize, Box<[u8]>)>,
}

impl KeptMask {
    fn new(mask: Option<Arc<Mask>>) -> Self {
        Self { mask, packed: Vec::new() }
    }

    fn tiles(&self) -> &[Cover] {
        self.mask.as_ref().map_or(&[], |mask| mask.tiles())
    }

    fn bytes(&self) -> usize {
        let plain = self.tiles().iter().map(|cover| match cover {
            Cover::Part(pixels) => pixels.len(),
            Cover::Nothing | Cover::Full => 0,
        });
        plain.sum::<usize>() + self.packed.iter().map(|(_, bytes)| bytes.len()).sum::<usize>()
    }

    /// Returns how many bytes that tile needed before and needs now.
    fn pack(&mut self, index: usize) -> [usize; 2] {
        let Some(mask) = &mut self.mask else { return [0; 2] };
        let Cover::Part(pixels) = mask.tile(index) else { return [0; 2] };
        let (before, packed) = (pixels.len(), pack_cover(pixels));
        let bytes = [before, packed.len()];
        Arc::make_mut(mask).exchange(index, Cover::Nothing);
        self.packed.push((index, packed));
        bytes
    }

    fn mask(mut self) -> Option<Arc<Mask>> {
        for (index, bytes) in self.packed {
            let pixels = unpack_cover(&bytes).expect("undo was packed by Drawer itself");
            let mask = Arc::make_mut(self.mask.as_mut().expect("it had this tile"));
            mask.exchange(index, Cover::Part(pixels.into()));
        }
        self.mask
    }
}

struct Step {
    tiles: Vec<(u32, usize, Kept)>,
    list: Option<List>,
    selection: Option<KeptMask>,
    size: Option<[u32; 2]>,
    /// How many of the tiles, from the front, are packed. Those of the selection come last.
    packed: usize,
    /// The state of the drawing that taking or repeating this step leads to.
    state: u64,
}

impl Step {
    fn bytes(&self) -> usize {
        let tiles: usize = self.tiles.iter().map(|(.., kept)| kept.bytes()).sum();
        tiles + self.selection.as_ref().map_or(0, KeptMask::bytes)
    }

    fn is_packed(&self) -> bool {
        self.packed >= self.tiles.len() + self.selection.as_ref().map_or(0, |s| s.tiles().len())
    }

    /// Packs the next tiles, at most so many. Returns how many bytes they needed before and need
    /// now.
    fn pack(&mut self, most: usize) -> [usize; 2] {
        let first = self.packed;
        if first >= self.tiles.len() {
            self.packed += 1;
            let index = first - self.tiles.len();
            return self.selection.as_mut().map_or([0; 2], |selection| selection.pack(index));
        }
        let tiles = &mut self.tiles[first..];
        let count = tiles.len().min(most);
        self.packed += count;
        match &mut tiles[..count] {
            // Not worth asking other threads.
            [(.., kept)] => kept.pack(),
            tiles => {
                let sums = tiles.par_iter_mut().map(|(.., kept)| kept.pack());
                sums.reduce(|| [0; 2], |a, b| [a[0] + b[0], a[1] + b[1]])
            }
        }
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
        let selection = selection.map(KeptMask::new);
        let step = Step { tiles, list, selection, size, packed: 0, state: self.state };
        self.bytes += step.bytes();
        self.done.push_back(step);
        self.state = self.next_state;
        self.next_state += 1;
        self.squeeze();
        // The newest step always stays, even if it is huge.
        while self.bytes > self.most_bytes && self.done.len() > 1 {
            self.bytes -= self.done.pop_front().map_or(0, |step| step.bytes());
        }
    }

    /// Whatever can be packed is packed before anything has to be forgotten.
    fn squeeze(&mut self) {
        while self.bytes > self.most_bytes && self.pack_next(TOGETHER) {}
    }

    /// The last step goes on, such as a slider that is still moving. It stays one step, but the
    /// drawing has another state now.
    pub fn go_on(&mut self) {
        self.state = self.next_state;
        self.next_state += 1;
    }

    /// Takes the last step back. Returns whether there was one. Nothing is forgotten here: what is
    /// taken back could be the newest state of the drawing.
    pub fn undo(&mut self, document: &mut Document) -> bool {
        let Some(mut step) = self.done.pop_back() else { return false };
        self.swap(&mut step, document);
        self.undone.push(step);
        self.squeeze();
        true
    }

    /// Repeats the last step that was taken back.
    pub fn redo(&mut self, document: &mut Document) -> bool {
        let Some(mut step) = self.undone.pop() else { return false };
        self.swap(&mut step, document);
        self.done.push_back(step);
        self.squeeze();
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
        if step.packed > TOGETHER {
            step.tiles.par_iter_mut().for_each(|(.., kept)| kept.unpack());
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
            document.folders = list.folders;
            document.active = document.place_of(list.active).unwrap_or(0);
        }
        if let Some(selection) = &mut step.selection {
            let now = KeptMask::new(document.selection.take());
            document.selection = std::mem::replace(selection, now).mask();
        }
        step.packed = 0;
        std::mem::swap(&mut self.state, &mut step.state);
        self.bytes += step.bytes();
    }

    /// Packs one more tile, for when there is nothing else to do. The next steps to take back or
    /// to repeat stay as they are, so that is instant, unless there is too much already. Returns
    /// whether there was something to pack.
    pub fn pack_some(&mut self) -> bool {
        self.pack_next(1)
    }

    fn pack_next(&mut self, most: usize) -> bool {
        let stay = if self.bytes > self.most_bytes { 0 } else { STAY_PLAIN };
        // In both, packed steps come first, then the others.
        let step = oldest_plain(self.done.iter_mut().rev().skip(stay))
            .or_else(|| oldest_plain(self.undone.iter_mut().rev().skip(stay)));
        let Some(step) = step else { return false };
        let [before, now] = step.pack(most);
        self.bytes = self.bytes + now - before;
        true
    }
}

/// From the newest step on.
fn oldest_plain<'a>(steps: impl Iterator<Item = &'a mut Step>) -> Option<&'a mut Step> {
    steps.take_while(|step| !step.is_packed()).last()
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

    fn real_bytes(history: &History) -> usize {
        history.done.iter().chain(&history.undone).map(Step::bytes).sum()
    }

    /// Numbers that can't be packed.
    fn noise(seed: u32) -> impl FnMut() -> u32 {
        let mut number = seed.wrapping_mul(2) + 1;
        move || {
            number ^= number << 13;
            number ^= number >> 17;
            number ^= number << 5;
            number
        }
    }

    #[test]
    fn memory_has_a_limit() {
        let mut document = Document::new(256, 256).unwrap();
        let mut history = History::with_memory(10 * PLAIN_BYTES);
        for i in 0..50 {
            let mut number = noise(i);
            let layer = &mut document.layers[0];
            let id = layer.info.id;
            let pixels = std::array::from_fn(|_| number());
            let before = layer.tiles.set(i as usize % 4, Some(Tile::from_pixels(&pixels)));
            history.push(Change::on_layer(id, vec![(i as usize % 4, before)]));
            assert_eq!(history.bytes, real_bytes(&history));
            assert!(history.bytes <= 10 * PLAIN_BYTES);
        }
        assert!((9..=10).contains(&history.done.len()), "{}", history.done.len());
    }

    #[test]
    fn what_can_be_packed_is_not_forgotten() {
        let mut document = Document::new(256, 256).unwrap();
        let mut history = History::with_memory(10 * PLAIN_BYTES);
        for i in 0..100 {
            paint(&mut document, &mut history, i % 4, i as u8);
        }
        let newest = look(&document);
        assert_eq!(history.done.len(), 100);
        // The limit also holds on the way back and forth, with and without pauses.
        for pauses in [false, true] {
            for step in [History::undo, History::redo] {
                while step(&mut history, &mut document) {
                    while pauses && history.pack_some() {}
                    assert_eq!(history.bytes, real_bytes(&history));
                    assert!(history.bytes <= 10 * PLAIN_BYTES, "{}", history.bytes);
                }
                assert_eq!(history.done.len() + history.undone.len(), 100);
            }
            assert_eq!(look(&document), newest);
        }
    }

    #[test]
    fn selections_count_too_and_come_back_exactly() {
        let mut document = Document::new(700, 300).unwrap();
        let mut history = History::default();
        let mut looks = vec![None];
        for i in 0..8 {
            let before = document.clone();
            // A few tiles are full, some are empty, and some have an edge everywhere.
            let mask = Mask::from_pixels(700, 300, |x, y| match x / TILE {
                0 => true,
                1 | 2 => (x * x + y * 7) % (i + 5) < 2,
                _ => false,
            });
            document.selection = Some(mask.clone().into());
            looks.push(Some(mask));
            history.push(Change::between(&before, &document).unwrap());
        }
        // The last one is in the drawing, and the first step has none. The full tile at the bottom
        // ends in the middle, so seven have an edge.
        let plain = 7 * 7 * TILE * TILE;
        assert_eq!((history.bytes, real_bytes(&history)), (plain, plain));
        while history.pack_some() {}
        assert_eq!(history.bytes, real_bytes(&history));
        assert!(history.bytes < plain * 3 / 4, "{} of {plain}", history.bytes);
        for _ in 0..2 {
            for old in looks.iter().rev().skip(1) {
                assert!(history.undo(&mut document));
                assert_eq!(document.selection.as_deref(), old.as_ref());
                while history.pack_some() {}
            }
            for new in &looks[1..] {
                assert!(history.redo(&mut document));
                assert_eq!(document.selection.as_deref(), new.as_ref());
                while history.pack_some() {}
            }
            assert_eq!(history.bytes, real_bytes(&history));
        }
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
