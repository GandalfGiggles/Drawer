//! What is done with several layers in one go.

use rayon::prelude::*;

use crate::document::{Document, Layer, LayerInfo};
use crate::flat::{Blend, clipped_into, see_through};
use crate::folder::Folder;
use crate::lift::{Piece, Placement};
use crate::tile::{Tile, Tiles};

impl Document {
    /// The places of all layers that are chosen, from the lowest on. The active one always is.
    pub fn chosen(&self) -> Vec<usize> {
        let is_chosen =
            |&i: &usize| i == self.active || self.also.contains(&self.layers[i].info.id);
        (0..self.layers.len()).filter(is_chosen).collect()
    }

    pub fn chosen_ids(&self) -> Vec<u32> {
        self.chosen().into_iter().map(|place| self.layers[place].info.id).collect()
    }

    /// The active one stays active if it is among them, or else the highest one gets it.
    pub fn choose(&mut self, ids: &[u32]) {
        let is_there = |layer: &Layer| ids.contains(&layer.info.id);
        if !is_there(self.active_layer()) {
            let Some(highest) = self.layers.iter().rposition(is_there) else { return };
            self.active = highest;
        }
        self.also = ids.to_vec();
    }

    /// The copies are chosen afterwards. Of a whole folder there is a new one, and what is
    /// clipped goes with its layer, so that everything looks as it belongs together.
    pub fn copy_chosen(&mut self) {
        let chosen = self.chosen();
        if chosen.len() < 2 {
            return self.copy_layer();
        }
        let is_chosen = |place: &usize| chosen.contains(place);
        let (mut layers, mut copies, mut active) = (Vec::new(), Vec::new(), 0);
        let mut free = self.layers.iter().map(|layer| layer.info.id).max().unwrap_or(0) + 1;
        let mut free_folder = self.folders.iter().map(|folder| folder.id).max().unwrap_or(0) + 1;
        let mut copy = |layers: &mut Vec<Layer>, place: usize, change: &dyn Fn(&mut LayerInfo)| {
            let mut layer = self.layers[place].clone();
            layer.info.id = free;
            layer.info.name.push_str(" copy");
            change(&mut layer.info);
            if place == self.active {
                active = layers.len();
            }
            copies.push(free);
            free += 1;
            layers.push(layer);
        };
        let mut folders = Vec::new();
        let mut start = 0;
        while start < self.layers.len() {
            let run = self.run_of(start);
            let folder = self.folder(self.layers[start].info.folder);
            if let Some(folder) = folder.filter(|_| run.clone().all(|i| is_chosen(&i))) {
                let id = free_folder;
                free_folder += 1;
                folders.push(Folder { id, name: format!("{} copy", folder.name), ..*folder });
                layers.extend_from_slice(&self.layers[run.clone()]);
                run.clone().for_each(|i| copy(&mut layers, i, &|info| info.folder = id));
                start = run.end;
                continue;
            }
            let group = self.group_of(start);
            if is_chosen(&group.start) {
                layers.extend_from_slice(&self.layers[group.clone()]);
                for i in group.clone().filter(is_chosen) {
                    let clipped = i != group.start;
                    copy(&mut layers, i, &|info| info.clipped = clipped);
                }
            } else {
                for i in group.clone() {
                    layers.push(self.layers[i].clone());
                    if is_chosen(&i) {
                        copy(&mut layers, i, &|_| {});
                    }
                }
            }
            start = group.end;
        }
        (self.layers, self.active, self.also) = (layers, active, copies);
        self.folders.append(&mut folders);
    }

    /// One layer has to stay. Otherwise nothing happens.
    pub fn delete_chosen(&mut self) -> bool {
        let ids = self.chosen_ids();
        if ids.len() == self.layers.len() {
            return false;
        }
        for id in ids.into_iter().rev() {
            self.active = self.place_of(id).unwrap_or(self.active);
            self.delete_layer();
        }
        self.also.clear();
        true
    }

    /// Puts all that are chosen into this folder, or out of theirs with 0. Their order stays.
    pub fn put_chosen_in_folder(&mut self, folder: u32) {
        let mut ids = self.chosen_ids();
        if folder == 0 {
            ids.reverse();
        }
        ids.into_iter().for_each(|id| self.put_in_folder(id, folder));
    }

    /// A folder around all that are chosen.
    pub fn new_folder_for_chosen(&mut self) {
        let ids = self.chosen_ids();
        self.new_folder(ids[0]);
        let folder = self.layer(ids[0]).map_or(0, |layer| layer.info.folder);
        ids[1..].iter().for_each(|&id| self.put_in_folder(id, folder));
    }

    /// Makes one layer of all that are chosen, or says why not.
    pub fn merge_chosen(&mut self) -> Result<(), &'static str> {
        let chosen = self.chosen();
        let (lowest, highest) = (chosen[0], chosen[chosen.len() - 1]);
        if !chosen.iter().all(|&place| self.is_seen(place)) {
            return Err("One of these layers is hidden");
        }
        let group = self.group_of(lowest);
        let one_group = group.contains(&highest);
        if one_group && group.start == lowest {
            // What was clipped stays inside.
            for &place in &chosen[1..] {
                let high = &self.layers[place];
                let tiles = self.make_tiles(|index| {
                    let low = self.layers[lowest].tiles.get(index)?;
                    Some(clipped_into(low, high, index))
                });
                self.layers[lowest].tiles = tiles;
            }
            self.keep_one(&chosen, lowest);
            return Ok(());
        }
        if !one_group {
            for &place in &chosen {
                let group = self.group_of(place);
                if !chosen.contains(&group.start) {
                    return Err("One of them is clipped to a layer that is not chosen");
                }
                if !group.clone().all(|place| chosen.contains(&place)) {
                    return Err("Choose what is clipped to these layers too");
                }
            }
        }
        let folder = self.layers[highest].info.folder;
        let same_folder = chosen.iter().all(|&place| self.layers[place].info.folder == folder);
        let mut alone = self.only(&chosen, |place| self.layers[place].tiles.clone());
        if same_folder {
            // It is still weakened by the folder afterwards.
            alone.folders.clear();
            alone.layers.iter_mut().for_each(|layer| layer.info.folder = 0);
        }
        let low = &self.layers[lowest].info;
        let info = LayerInfo {
            folder,
            clipped: one_group,
            blend: low.blend,
            ..LayerInfo::new(low.id, low.name.clone())
        };
        self.layers[highest] = Layer { info, tiles: alone.seen_through() };
        self.keep_one(&chosen, highest);
        if !same_folder {
            let id = self.active_layer().info.id;
            self.put_in_folder(id, 0);
        }
        Ok(())
    }

    /// Of the chosen ones only this one stays, and is active.
    fn keep_one(&mut self, chosen: &[usize], one: usize) {
        for &place in chosen.iter().rev().filter(|&&place| place != one) {
            self.layers.remove(place);
        }
        self.active = one - chosen.iter().filter(|&&place| place < one).count();
        self.also.clear();
        self.forget_empty_folders();
    }

    /// A drawing with nothing but these layers, and with this on them.
    fn only(&self, chosen: &[usize], tiles: impl Fn(usize) -> Tiles) -> Self {
        let mut alone = self.clone();
        alone.layers.clear();
        for &place in chosen {
            let mut info = self.layers[place].info.clone();
            info.clipped &= chosen.contains(&self.group_of(place).start);
            alone.layers.push(Layer { info, tiles: tiles(place) });
        }
        (alone.active, alone.selection) = (0, None);
        alone
    }

    /// All layers in one, without the paper.
    fn seen_through(&self) -> Tiles {
        self.make_tiles(|index| {
            let something = self.layers.iter().any(|layer| layer.tiles.get(index).is_some());
            let tile = something.then(|| Tile::from_pixels(&see_through(self, index)));
            tile.filter(|tile| !tile.is_empty())
        })
    }

    fn make_tiles(
        &self,
        make: impl Fn(usize) -> Option<std::sync::Arc<Tile>> + Send + Sync,
    ) -> Tiles {
        let mut tiles = self.no_tiles();
        let made: Vec<_> = (0..tiles.len()).into_par_iter().map(make).collect();
        for (index, tile) in made.into_iter().enumerate() {
            tiles.set(index, tile);
        }
        tiles
    }
}

/// What was lifted from one or several layers and goes the same way.
pub struct Load {
    /// With the numbers of their layers.
    pieces: Vec<(u32, Piece)>,
    /// If there are several: how all of them look in one, and the drawing without them. That one
    /// has an empty active layer where they are.
    shown: Option<(Piece, Document)>,
}

impl Load {
    /// What is selected on the chosen layers, or all of it. `None` if there is nothing.
    pub fn lift(document: &Document) -> Option<Self> {
        let chosen = document.chosen();
        if chosen.len() < 2 {
            return Self::one(document, Piece::lift(document));
        }
        let mut one = document.clone();
        let mut pieces: Vec<(u32, Piece)> = Vec::new();
        for &place in &chosen {
            one.active = place;
            // Hidden ones come along too.
            pieces.extend(Piece::lift(&one).map(|piece| (document.layers[place].info.id, piece)));
        }
        let bounds = pieces
            .iter()
            .map(|(_, piece)| piece.bounds())
            .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])?;
        let piece_of = |place: usize| {
            let id = document.layers[place].info.id;
            pieces.iter().find(|piece| piece.0 == id).map(|piece| &piece.1)
        };
        let alone = document.only(&chosen, |place| {
            piece_of(place).map_or_else(|| document.no_tiles(), |piece| piece.tiles().clone())
        });
        let mut without = document.clone();
        for &place in &chosen {
            for (index, tile) in piece_of(place).map_or(&[][..], Piece::rest) {
                without.layers[place].tiles.set(*index, tile.clone());
            }
        }
        // Above everything that is clipped to the highest one, so that nothing else is.
        without.active = document.group_of(chosen[chosen.len() - 1]).end;
        let blend = alone.layers.iter().find(|layer| layer.info.shown);
        let blend = blend.map_or(Blend::Normal, |layer| layer.info.blend);
        let info = LayerInfo { blend, ..LayerInfo::new(u32::MAX, String::new()) };
        without.layers.insert(without.active, Layer { info, tiles: document.no_tiles() });

        let mut from: Vec<_> =
            pieces.iter().flat_map(|(_, piece)| piece.rest()).map(|rest| rest.0).collect();
        from.sort_unstable();
        from.dedup();
        let shown = Piece::made_of(bounds, alone.seen_through(), from);
        for (i, (_, piece)) in pieces.iter_mut().enumerate() {
            piece.goes_with(bounds, i == 0);
        }
        Some(Self { pieces, shown: Some((shown, without)) })
    }

    /// Something from the active layer alone that stays where it is.
    pub fn lift_in_place(document: &Document) -> Option<Self> {
        Self::one(document, Piece::lift_in_place(document))
    }

    fn one(document: &Document, piece: Option<Piece>) -> Option<Self> {
        Some(Self { pieces: vec![(document.active_layer().info.id, piece?)], shown: None })
    }

    /// How it looks.
    pub fn piece(&self) -> &Piece {
        self.shown.as_ref().map_or(&self.pieces[0].1, |shown| &shown.0)
    }

    /// If it is from several layers: the drawing to show below and above it.
    pub fn without(&self) -> Option<&Document> {
        self.shown.as_ref().map(|shown| &shown.1)
    }

    /// Puts everything on the layer that it is from.
    pub fn land(&self, document: &mut Document, placement: Placement) {
        let active = document.active;
        for (id, piece) in &self.pieces {
            if let Some(place) = document.place_of(*id) {
                document.active = place;
                piece.land(document, placement);
            }
        }
        document.active = active;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flat::on_paper;
    use crate::tile::{TILE, pixel, pixel_parts};

    /// Names from the lowest on, with folder, and ' for what is clipped.
    fn order(document: &Document) -> String {
        let one = |layer: &Layer| {
            let clipped = if layer.info.clipped { "'" } else { "" };
            format!("{}{}{clipped}", layer.info.name, layer.info.folder)
        };
        document.layers.iter().map(one).collect::<Vec<_>>().join(" ")
    }

    /// Five layers, each with a column of its own and one row that all share.
    fn five() -> Document {
        let mut document = Document::new(300, 200).unwrap();
        document.layers[0].info.name = "a".to_owned();
        for (id, name) in (2..).zip(["b", "c", "d", "e"]) {
            document.add_layer(id, name.to_owned());
        }
        for (i, layer) in document.layers.iter_mut().enumerate() {
            let mut tile = Tile::empty();
            let shade = 40 * i as u8;
            for (at, there) in Tile::change(&mut tile).iter_mut().enumerate() {
                if at % TILE == 10 * i + 5 || at / TILE == 30 {
                    *there = pixel([shade, 200 - shade, 90, 160]);
                }
            }
            layer.tiles.set(0, Some(tile));
        }
        document
    }

    fn look(document: &Document) -> Vec<[u8; 4]> {
        on_paper(document, 0).iter().map(|&pixel| pixel_parts(pixel)).collect()
    }

    fn looks_like(a: &[[u8; 4]], b: &[[u8; 4]]) -> bool {
        a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| a.abs_diff(*b) <= 3)
    }

    #[test]
    fn several_can_be_chosen() {
        let mut document = five();
        document.choose(&[2, 4]);
        assert_eq!((document.active, document.chosen()), (3, vec![1, 3]));
        document.choose(&[1, 4, 5]);
        assert_eq!((document.active, document.chosen()), (3, vec![0, 3, 4]));
        // Nothing is no choice, and what is gone does not count.
        document.choose(&[]);
        document.choose(&[77]);
        assert_eq!(document.chosen_ids(), [1, 4, 5]);
        document.also.push(77);
        assert_eq!(document.chosen_ids(), [1, 4, 5]);
    }

    #[test]
    fn copies_belong_together_like_the_originals() {
        let mut document = five();
        document.layers[2].info.clipped = true;
        document.choose(&[2, 3, 5]);
        let before = document.active_layer().info.name.clone();
        document.copy_chosen();
        assert_eq!(order(&document), "a0 b0 c0' b copy0 c copy0' d0 e0 e copy0");
        assert_eq!(document.active_layer().info.name, before + " copy");
        assert_eq!(document.chosen(), [3, 4, 7]);

        // A folder, and a layer that is clipped to one that stays.
        let mut document = five();
        document.new_folder(1);
        document.put_in_folder(2, 1);
        document.layers[3].info.clipped = true;
        document.choose(&[1, 2, 4]);
        document.copy_chosen();
        assert_eq!(order(&document), "a1 b1 a copy2 b copy2 c0 d0' d copy0' e0");
        assert_eq!(document.folders[1].name, "Folder 1 copy");
    }

    #[test]
    fn several_are_deleted_but_never_all() {
        let mut document = five();
        document.choose(&[2, 3, 5]);
        assert!(document.delete_chosen());
        assert_eq!((order(&document), document.chosen()), ("a0 d0".to_owned(), vec![0]));
        document.choose(&[1, 4]);
        assert!(!document.delete_chosen());
        assert_eq!(document.layers.len(), 2);
    }

    #[test]
    fn several_go_into_a_folder_in_their_order() {
        let mut document = five();
        document.choose(&[1, 3, 4]);
        document.new_folder_for_chosen();
        assert_eq!(order(&document), "a1 c1 d1 b0 e0");
        document.put_chosen_in_folder(0);
        assert_eq!(order(&document), "a0 c0 d0 b0 e0");
        document.new_folder(2);
        document.put_chosen_in_folder(1);
        assert_eq!(order(&document), "b1 a1 c1 d1 e0");
    }

    #[test]
    fn merging_several_looks_the_same() {
        let merge = |change: &dyn Fn(&mut Document), chosen: &[u32]| {
            let mut document = five();
            change(&mut document);
            document.choose(chosen);
            let before = look(&document);
            document.merge_chosen().map(|()| {
                assert!(looks_like(&look(&document), &before), "{}", order(&document));
                assert_eq!(document.chosen().len(), 1);
                (order(&document), document.active)
            })
        };
        let is = |text: &str, active| Ok((text.to_owned(), active));
        assert_eq!(merge(&|_| (), &[2, 3, 4]), is("a0 b0 e0", 1));
        let clips = |document: &mut Document| {
            document.layers[1].info.clipped = true;
            document.layers[2].info.clipped = true;
            document.layers[2].info.opacity = 0.6;
        };
        // Into the layer that they are clipped to, and only those that are clipped.
        assert_eq!(merge(&clips, &[1, 2]), is("a0 c0' d0 e0", 0));
        assert_eq!(merge(&clips, &[1, 2, 3, 4]), is("a0 e0", 0));
        assert!(merge(&clips, &[1, 2, 4]).is_err());
        assert!(merge(&clips, &[3, 4]).is_err());
        assert!(merge(&|document| document.layers[1].info.shown = false, &[2, 3]).is_err());
        // The strength of a folder is not lost, whether it stays or not.
        let folder = |document: &mut Document| {
            document.new_folder(2);
            document.put_in_folder(3, 1);
            document.put_in_folder(4, 1);
            document.folders[0].opacity = 0.5;
        };
        assert_eq!(merge(&folder, &[2, 3]), is("a0 b1 d1 e0", 1));
        assert_eq!(merge(&folder, &[1, 2, 3, 4]), is("a0 e0", 0));
    }

    #[test]
    fn several_are_moved_together() {
        let mut document = five();
        document.layers[2].info.clipped = true;
        document.choose(&[2, 3]);
        let load = Load::lift(&document).unwrap();
        let bounds = load.piece().bounds();
        assert_eq!(bounds, [0, 0, TILE, TILE]);
        // What is shown below, with the piece on top, is what was there before.
        let mut shown = load.without().unwrap().clone();
        let active = shown.active;
        shown.layers[active].tiles = load.piece().tiles().clone();
        assert!(looks_like(&look(&shown), &look(&document)));

        let mut placement = Placement::at_home(bounds);
        placement.middle[0] += 100.0;
        let before = document.clone();
        load.land(&mut document, placement);
        for (place, layer) in document.layers.iter().enumerate() {
            let by = if place == 1 || place == 2 { 100 } else { 0 };
            let at = 10 * place + 5;
            assert_eq!(
                layer.tiles.pixel(at + by, 5),
                before.layers[place].tiles.pixel(at, 5),
                "{place}"
            );
        }
        assert_eq!(document.active, before.active);
    }
}
