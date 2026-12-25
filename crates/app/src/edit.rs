//! What the user does to a drawing, apart from strokes. All of it can be undone.

use brush::{clear, fill};
use canvas::{Alike, Blend, Document, Edge, Join, LayerInfo, Mask, TILE, Turn, flood};

use crate::cropping::Frame;

/// The color reaches so far under the edge of a line. Lines are soft there.
const UNDER_LINES: usize = 2;

/// Layers are meant by their number.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    NewLayer,
    CopyLayer,
    DeleteLayer,
    MergeDown,
    /// To this place, counted from the lowest.
    MoveLayer(u32, usize),
    Name(u32, String),
    Show(u32, bool),
    Lock(u32, bool),
    Opacity(u32, f32),
    Blend(u32, Blend),
    /// Everything of one color, from this place.
    Fill {
        place: [f64; 2],
        alike: Alike,
        color: [u8; 3],
        opacity: f32,
    },
    /// The whole selection.
    FillSelection {
        color: [u8; 3],
        opacity: f32,
    },
    Clear,
    /// What is inside of a line.
    Select {
        corners: Vec<[f64; 2]>,
        join: Join,
    },
    SelectAlike {
        place: [f64; 2],
        alike: Alike,
        join: Join,
    },
    /// What is on the active layer.
    SelectPainted,
    SelectAll,
    SelectNothing,
    InvertSelection,
    /// Another edge for the selection.
    Edge(Edge),
    /// Only this part stays.
    Crop(Frame),
    /// Everything gets bigger or smaller.
    Resize([u32; 2]),
    /// Everything is turned or flipped.
    Turn(Turn),
}

/// More than that for all layers together is too much for most computers.
const MOST_BYTES: f64 = 2e9;

impl Edit {
    /// If the same comes again right away, it belongs to the same step: a slider that moves, or
    /// somebody who writes.
    pub fn series(&self) -> Option<(u8, u32)> {
        match self {
            Self::Opacity(id, _) => Some((0, *id)),
            Self::Name(id, _) => Some((1, *id)),
            _ => None,
        }
    }

    /// Or says why not.
    pub fn run(self, document: &mut Document) -> Result<(), &'static str> {
        let [width, height] = [document.width(), document.height()];
        let selection = document.selection.clone();
        let selected =
            || selection.as_deref().cloned().unwrap_or_else(|| Mask::everything(width, height));
        match self {
            Self::NewLayer => document.new_layer(),
            Self::CopyLayer => document.copy_layer(),
            Self::DeleteLayer => {
                document.delete_layer().then_some(()).ok_or("A drawing needs one layer")?;
            }
            Self::MergeDown => {
                let below = document.active.checked_sub(1).ok_or("There is no layer below")?;
                if !(document.active_layer().info.shown && document.layers[below].info.shown) {
                    return Err("One of the two layers is hidden");
                }
                document.merge_down();
            }
            Self::MoveLayer(id, place) => document.move_layer(id, place),
            Self::Name(id, name) => with(document, id, |info| info.name = name),
            Self::Show(id, shown) => with(document, id, |info| info.shown = shown),
            Self::Lock(id, locked) => with(document, id, |info| info.locked = locked),
            Self::Opacity(id, much) => with(document, id, |info| info.opacity = much),
            Self::Blend(id, blend) => with(document, id, |info| info.blend = blend),
            Self::Fill { place, alike, color, opacity } => {
                can_paint(document)?;
                let Some(area) = flood(document, place, alike) else { return Ok(()) };
                let mut edge = area.grown(UNDER_LINES);
                if let Some(selection) = &selection {
                    edge = edge.within(selection);
                    let area = area.within(selection);
                    fill(document, &area, &edge, color, opacity);
                } else {
                    fill(document, &area, &edge, color, opacity);
                }
            }
            Self::FillSelection { color, opacity } => {
                can_paint(document)?;
                let area = selected();
                fill(document, &area, &area, color, opacity);
            }
            Self::Clear => {
                can_paint(document)?;
                if document.active_layer().info.locked {
                    return Err("This layer is locked");
                }
                clear(document, &selected());
            }
            Self::Select { corners, join } => {
                select(document, Mask::polygon(width, height, &corners), join);
            }
            Self::SelectAlike { place, alike, join } => {
                // What is selected already is no wall here.
                let old = document.selection.take();
                let new = flood(document, place, alike);
                document.selection = old;
                select(document, new.unwrap_or_else(|| Mask::nothing(width, height)), join);
            }
            Self::SelectPainted => {
                let new = Mask::painted(width, height, &document.active_layer().tiles);
                // Nobody would see where it is.
                let seen = new.has_outline();
                seen.then_some(()).ok_or("There is nothing on this layer, or it is too faint")?;
                document.selection = Some(new.into());
            }
            Self::SelectAll => document.selection = Some(Mask::everything(width, height).into()),
            Self::SelectNothing => document.selection = None,
            Self::InvertSelection => {
                let new = selection.ok_or("Nothing is selected")?.inverted();
                document.selection = (!new.is_empty()).then(|| new.into());
            }
            Self::Edge(edge) => {
                let new = selection.ok_or("Nothing is selected")?.with_edge(edge);
                new.has_outline().then_some(()).ok_or("Nothing would be left of the selection")?;
                document.selection = Some(new.into());
            }
            Self::Crop(frame) => *document = document.cropped(frame),
            Self::Turn(turn) => *document = document.turned(turn),
            Self::Resize(size) if size == [width, height] => {}
            Self::Resize([wide, high]) => {
                let tiles: usize = document.layers.iter().map(|l| l.tiles.filled().count()).sum();
                let ratio = |new: u32, old: u32| f64::from(new) / f64::from(old);
                let bigger = ratio(wide, width) * ratio(high, height);
                if (tiles * TILE * TILE * 4) as f64 * bigger > MOST_BYTES {
                    return Err("That would need too much memory");
                }
                *document = document.resized(wide, high).map_err(|_| "That size is impossible")?;
            }
        }
        Ok(())
    }
}

fn with(document: &mut Document, id: u32, change: impl FnOnce(&mut LayerInfo)) {
    if let Some(layer) = document.layer_mut(id) {
        change(&mut layer.info);
    }
}

fn select(document: &mut Document, new: Mask, join: Join) {
    let new = Mask::joined(document.selection.as_deref(), new, join);
    document.selection = (!new.is_empty()).then(|| new.into());
}

/// Nobody wants to draw without seeing it.
pub fn can_paint(document: &Document) -> Result<(), &'static str> {
    let info = &document.active_layer().info;
    (info.shown && info.opacity > 0.0).then_some(()).ok_or("This layer is hidden")
}
