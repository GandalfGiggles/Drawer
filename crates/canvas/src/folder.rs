//! Folders for layers, and layers that are clipped to others. Both only say how layers belong
//! together: all of them stay in one list.

use std::ops::Range;

use crate::document::{Document, Layer};

/// Holds layers together, to hide them or make them weaker in one go. What is in it goes together
/// with everything below as if there was no folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    /// Never 0.
    pub id: u32,
    pub name: String,
    pub shown: bool,
    /// From 0 to 1.
    pub opacity: f32,
}

impl Document {
    pub fn folder(&self, id: u32) -> Option<&Folder> {
        self.folders.iter().find(|folder| folder.id == id)
    }

    pub fn folder_mut(&mut self, id: u32) -> Option<&mut Folder> {
        self.folders.iter_mut().find(|folder| folder.id == id)
    }

    /// The layers around this one that are in the same folder, or that are all in none.
    pub(crate) fn run_of(&self, place: usize) -> Range<usize> {
        let folder = self.layers[place].info.folder;
        let other = |layer: &Layer| layer.info.folder != folder;
        let start = self.layers[..place].iter().rposition(other).map_or(0, |i| i + 1);
        let end = self.layers[place..].iter().position(other);
        start..end.map_or(self.layers.len(), |i| place + i)
    }

    /// The layer that this one is clipped to, and all that are clipped to it. The lowest layer of
    /// a folder, or of the drawing, can't be clipped to anything.
    pub fn group_of(&self, place: usize) -> Range<usize> {
        let run = self.run_of(place);
        let clipped = |layer: &Layer| layer.info.clipped;
        let below = &self.layers[run.start..=place];
        let start = below.iter().rposition(|layer| !clipped(layer)).unwrap_or(0) + run.start;
        let end = end_of_group(&self.layers[start..run.end]);
        start..start + end
    }

    /// Whether something that is painted on it can be seen.
    pub fn is_seen(&self, place: usize) -> bool {
        let info = &self.layers[place].info;
        let base = &self.layers[self.group_of(place).start].info;
        let folder = self.folder(info.folder).is_none_or(|f| f.shown && f.opacity > 0.0);
        folder && [info, base].iter().all(|info| info.shown && info.opacity > 0.0)
    }

    pub(crate) fn forget_empty_folders(&mut self) {
        let layers = &self.layers;
        self.folders.retain(|folder| layers.iter().any(|layer| layer.info.folder == folder.id));
    }

    /// Does something with the order. The active layer stays active.
    fn arrange(&mut self, how: impl FnOnce(&mut Self)) {
        let active = self.active_layer().info.id;
        how(self);
        self.active = self.place_of(active).unwrap_or(0);
        self.forget_empty_folders();
    }

    /// Moves a layer to another place, counted from the lowest. One step up or down can also lead
    /// into a folder, or out of it.
    pub fn move_layer(&mut self, id: u32, place: usize) {
        self.arrange(|document| {
            let Some(now) = document.place_of(id) else { return };
            let own = document.layers[now].info.folder;
            let folder_at = |document: &Self, place: Option<usize>| {
                place.and_then(|i| document.layers.get(i)).map(|layer| layer.info.folder)
            };
            let next = (place == now + 1 || place + 1 == now).then_some(place);
            if let Some(next) = next {
                let there = folder_at(document, Some(next)).unwrap_or(0);
                if there != own {
                    // Through the wall of a folder. The order stays.
                    document.layers[now].info.folder = if own == 0 { there } else { 0 };
                    return;
                }
            }
            let layer = document.layers.remove(now);
            let place = place.min(document.layers.len());
            document.layers.insert(place, layer);
            let around = [place.checked_sub(1), Some(place + 1)];
            let [below, above] = around.map(|place| folder_at(document, place).unwrap_or(0));
            document.layers[place].info.folder = match () {
                () if below == above => below,
                () if own == below || own == above => own,
                () => 0,
            };
        });
    }

    /// Puts a layer on top of a folder, or with 0 above the one that it was in.
    pub fn put_in_folder(&mut self, id: u32, folder: u32) {
        self.arrange(|document| {
            let Some(now) = document.place_of(id) else { return };
            let last = |document: &Self, folder: u32| {
                document.layers.iter().rposition(|layer| layer.info.folder == folder)
            };
            let own = document.layers[now].info.folder;
            if own == folder {
                return;
            }
            let end = last(document, if folder == 0 { own } else { folder }).unwrap_or(now);
            let mut layer = document.layers.remove(now);
            layer.info.folder = folder;
            document.layers.insert(if now <= end { end } else { end + 1 }, layer);
        });
    }

    /// A folder around this layer.
    pub fn new_folder(&mut self, layer: u32) {
        self.put_in_folder(layer, 0);
        let id = self.folders.iter().map(|folder| folder.id).max().unwrap_or(0) + 1;
        let is_free = |name: &String| self.folders.iter().all(|folder| folder.name != *name);
        let name = (1..).map(|n| format!("Folder {n}")).find(is_free).expect("some number is free");
        if let Some(layer) = self.layer_mut(layer) {
            layer.info.folder = id;
            self.folders.push(Folder { id, name, shown: true, opacity: 1.0 });
        }
    }

    /// Its layers stay where they are.
    pub fn remove_folder(&mut self, id: u32) {
        for layer in self.layers.iter_mut().filter(|layer| layer.info.folder == id) {
            layer.info.folder = 0;
        }
        self.forget_empty_folders();
    }

    /// Up or down by one layer, or by a whole other folder.
    pub fn move_folder(&mut self, id: u32, up: bool) {
        self.arrange(|document| {
            let first = document.layers.iter().position(|layer| layer.info.folder == id);
            let Some(run) = first.map(|first| document.run_of(first)) else { return };
            let next = if up { Some(run.end) } else { run.start.checked_sub(1) };
            let Some(next) = next.filter(|&next| next < document.layers.len()) else { return };
            let other = match document.layers[next].info.folder {
                0 => next..next + 1,
                _ => document.run_of(next),
            };
            let all = run.start.min(other.start)..run.end.max(other.end);
            let middle = if up { run.len() } else { other.len() };
            document.layers[all].rotate_left(middle);
        });
    }
}

/// How many of these layers, from the lowest on, are clipped to the lowest or are it.
pub(crate) fn end_of_group(layers: &[Layer]) -> usize {
    let clipped = layers.iter().skip(1).take_while(|layer| layer.info.clipped).count();
    layers.len().min(1 + clipped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flat::on_paper;
    use crate::history::look_changes;
    use crate::tile::{TILE, Tile, pixel};

    /// The names from the lowest on, with the number of their folder.
    fn order(document: &Document) -> String {
        let one = |layer: &Layer| format!("{}{}", layer.info.name, layer.info.folder);
        document.layers.iter().map(one).collect::<Vec<_>>().join(" ")
    }

    fn five() -> Document {
        let mut document = Document::new(200, 100).unwrap();
        document.layers[0].info.name = "a".to_owned();
        for (id, name) in (2..).zip(["b", "c", "d", "e"]) {
            document.add_layer(id, name.to_owned());
        }
        document
    }

    #[test]
    fn layers_go_into_folders_and_out_again() {
        let mut document = five();
        document.active = 2;
        document.new_folder(2);
        document.put_in_folder(4, 1);
        assert_eq!((order(&document), document.active), ("a0 b1 d1 c0 e0".to_owned(), 3));
        // Step by step over the edge of the folder.
        for wanted in ["a0 b1 d1 c1 e0", "a0 b1 c1 d1 e0", "a0 c1 b1 d1 e0", "a0 c0 b1 d1 e0"] {
            let place = document.place_of(3).unwrap();
            document.move_layer(3, place - 1);
            assert_eq!(order(&document), wanted);
        }
        document.move_layer(4, 4);
        assert_eq!(order(&document), "a0 c0 b1 d0 e0");
        // The last one takes the folder with it, or a new one takes over.
        document.new_folder(2);
        assert_eq!((order(&document), document.folders.len()), ("a0 c0 b1 d0 e0".to_owned(), 1));
        document.put_in_folder(2, 0);
        assert!(document.folders.is_empty());
    }

    #[test]
    fn folders_move_as_a_whole() {
        let mut document = five();
        document.new_folder(1);
        document.put_in_folder(2, 1);
        document.new_folder(4);
        assert_eq!(order(&document), "a1 b1 c0 d2 e0");
        for (up, wanted) in [
            (false, "a1 b1 c0 d2 e0"),
            (true, "c0 a1 b1 d2 e0"),
            (true, "c0 d2 a1 b1 e0"),
            (true, "c0 d2 e0 a1 b1"),
            (true, "c0 d2 e0 a1 b1"),
            (false, "c0 d2 a1 b1 e0"),
            (false, "c0 a1 b1 d2 e0"),
        ] {
            document.move_folder(1, up);
            assert_eq!(order(&document), wanted);
        }
        document.remove_folder(1);
        assert_eq!((order(&document), document.folders.len()), ("c0 a0 b0 d2 e0".to_owned(), 1));
        document.active = 1;
        document.new_layer();
        assert_eq!(document.active_layer().info.folder, 0);
        document.active = 4;
        document.new_layer();
        assert_eq!(document.active_layer().info.folder, 2);
    }

    #[test]
    fn clipped_layers_belong_to_the_one_below() {
        let mut document = five();
        for i in [0, 2, 3] {
            document.layers[i].info.clipped = true;
        }
        let groups = |document: &Document| (0..5).map(|i| document.group_of(i)).collect::<Vec<_>>();
        assert_eq!(groups(&document), [0..1, 1..4, 1..4, 1..4, 4..5]);
        document.layers[1].info.shown = false;
        assert!(!document.is_seen(3) && document.is_seen(4));
        document.new_folder(4);
        assert_eq!(groups(&document), [0..1, 1..3, 1..3, 3..4, 4..5]);
        assert!(document.is_seen(3));
        document.folders[0].shown = false;
        assert!(!document.is_seen(3));
        // A new one between them doesn't take the others away.
        document.active = 1;
        document.new_layer();
        assert!(document.active_layer().info.clipped && document.group_of(3) == (1..4));
        document.active = 1;
        document.delete_layer();
        assert!(!document.layers[1].info.clipped && !document.layers[2].info.clipped);
    }

    /// Whatever is done to the order: tiles that are not said to look different don't.
    #[test]
    fn everything_that_looks_different_is_known() {
        let mut dice = 12_345_u64;
        let mut below = |count: usize| {
            dice ^= dice << 13;
            dice ^= dice >> 7;
            dice ^= dice << 17;
            (dice % count as u64) as usize
        };
        let mut document = five();
        for (i, layer) in document.layers.iter_mut().enumerate() {
            for tile in [i % 2, (i / 2) % 2] {
                let color = pixel([i as u8 * 50, 200 - i as u8 * 30, 90, 200]);
                layer.tiles.set(tile, Some(Tile::from_pixels(&[color; TILE * TILE])));
            }
        }
        let mut unlike = 0;
        for step in 0..600 {
            let before = document.clone();
            let id = 1 + below(5) as u32;
            let folder = document.folders.get(below(2)).map_or(0, |folder| folder.id);
            match below(9) {
                0 | 1 => document.move_layer(id, below(5)),
                2 => document.new_folder(id),
                3 => document.put_in_folder(id, folder),
                4 => document.move_folder(folder, below(2) == 0),
                5 => {
                    if let Some(folder) = document.folder_mut(folder) {
                        folder.shown = !folder.shown;
                    }
                }
                6 => {
                    if let Some(folder) = document.folder_mut(folder) {
                        folder.opacity = 1.0 - below(3) as f32 / 4.0;
                    }
                }
                7 => {
                    let info = &mut document.layer_mut(id).unwrap().info;
                    info.clipped = !info.clipped;
                }
                _ => {
                    let info = &mut document.layer_mut(id).unwrap().info;
                    info.shown = !info.shown || below(2) == 0;
                }
            }
            // The layers of a folder lie together, and there is none without layers.
            let runs = document.layers.chunk_by(|a, b| a.info.folder == b.info.folder);
            let mut runs: Vec<_> = runs.map(|r| r[0].info.folder).filter(|&id| id > 0).collect();
            let mut folders: Vec<_> = document.folders.iter().map(|folder| folder.id).collect();
            runs.sort_unstable();
            folders.sort_unstable();
            assert_eq!(runs, folders, "{step}");
            let known = look_changes(&before, &document);
            for index in 0..2 {
                let same = on_paper(&before, index) == on_paper(&document, index);
                unlike += usize::from(!same);
                assert!(same || known.contains(&index), "{step}: {index}");
            }
        }
        assert!(unlike > 100);
    }
}
