//! The panel with the layers. The upper ones are on top, as in the drawing.

use canvas::{Blend, Folder, LayerInfo};
use egui::containers::menu::{MenuButton, MenuConfig};
use egui::{Align, ComboBox, Id, Layout, PopupCloseBehavior, Slider, TextEdit, Ui};

use crate::edit::Edit;
use crate::icons::{self, Icon};
use crate::keys::COMMAND;
use crate::shared::Status;
use crate::studio::Action;

pub const WIDE: f32 = 196.0;

pub fn show(ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    let wide = ui.available_width().max(WIDE);
    ui.set_width(wide);
    let layers = &status.layers;
    let Some(place) = layers.iter().position(|layer| layer.id == status.active_layer) else {
        return;
    };
    let active = &layers[place];
    let is_chosen = |layer: &LayerInfo| layer.id == active.id || status.chosen.contains(&layer.id);
    let many = layers.iter().filter(|layer| is_chosen(layer)).count();
    let mut edits = Vec::new();
    ui.horizontal(|ui| {
        let help = "A new layer above this one";
        if icons::button(ui, icons::PLAIN, Icon::New, "New layer", help).clicked() {
            edits.push(Edit::NewLayer);
        }
        let help = if many > 1 { "Doubles these layers" } else { "Doubles this layer" };
        if icons::button(ui, icons::PLAIN, Icon::Copy, "Copy layer", help).clicked() {
            edits.push(Edit::CopyLayer);
        }
        let more = layers.len() > many;
        let help = if many > 1 { "Deletes these layers" } else { "Deletes this layer" };
        let help = format!("{help}. Undo brings back what was there.");
        if icons::button(ui, icons::when(more), Icon::Bin, "Remove layer", &help).clicked() {
            edits.push(Edit::DeleteLayer);
        }
    });
    ui.separator();
    about(ui, active, place, status, &mut edits);
    ui.horizontal(|ui| {
        let mut button = |on: bool, icon: Icon, text: &str, help: &str, edit: Edit| {
            if icons::button(ui, icons::when(on), icon, text, help).clicked() {
                edits.push(edit);
            }
        };
        let up = Edit::MoveLayer(active.id, place + 1);
        // The highest one can still leave its folder.
        button(
            many == 1 && (place + 1 < layers.len() || active.folder > 0),
            Icon::Up,
            "Layer up",
            "Over the next layer",
            up,
        );
        let down = if place > 0 {
            Edit::MoveLayer(active.id, place - 1)
        } else {
            Edit::PutInFolder(active.id, 0)
        };
        button(
            many == 1 && (place > 0 || active.folder > 0),
            Icon::Down,
            "Layer down",
            "Under the next layer",
            down,
        );
        button(
            place > 0 || many > 1,
            Icon::MergeDown,
            "Merge down",
            if many > 1 {
                "One layer out of all that are chosen"
            } else {
                "One layer out of this and the one below"
            },
            Edit::MergeDown,
        );
        if many > 1 {
            let help = "Move, Copy, Remove, Merge and folders are for all of them";
            ui.weak(format!("{many} layers")).on_hover_text(help);
        }
    });
    ui.separator();
    egui::ScrollArea::vertical().id_salt("layers").show(ui, |ui| {
        ui.set_width(wide);
        let mut last = 0;
        for layer in layers.iter().rev() {
            let folder = status.folders.iter().find(|folder| folder.id == layer.folder);
            if let Some(folder) = folder.filter(|folder| folder.id != last) {
                header(ui, folder, layers, &mut edits, actions);
            }
            last = layer.folder;
            if folder.is_some_and(|folder| is_closed(ui, folder.id)) {
                continue;
            }
            ui.horizontal(|ui| {
                if folder.is_some() {
                    ui.add_space(14.0);
                }
                if eye(ui, layer.shown) {
                    edits.push(Edit::Show(layer.id, !layer.shown));
                }
                let locked = if layer.locked { " (locked)" } else { "" };
                let name = some_name(&layer.name);
                let clipped = if layer.clipped { "\u{21b3} " } else { "" };
                let row = egui::Button::selectable(
                    layer.id == active.id,
                    format!("{clipped}{name}{locked}"),
                )
                .truncate();
                // Those that are not drawn on are paler.
                let color = ui.visuals().selection.bg_fill.gamma_multiply(0.45);
                let also = layer.id != active.id && is_chosen(layer);
                let row = if also { row.fill(color) } else { row };
                let left = Layout::left_to_right(Align::Center).with_main_justify(true);
                let row = ui.with_layout(left.with_main_align(Align::Min), |ui| ui.add(row)).inner;
                let row = row.on_hover_text(format!(
                    "{COMMAND} and a click take more layers, Shift all up to here"
                ));
                if row.clicked() {
                    let held = ui.input(|input| input.modifiers);
                    let chosen = layers.iter().filter(|layer| is_chosen(layer));
                    let mut chosen: Vec<_> = chosen.map(|layer| layer.id).collect();
                    if held.command {
                        if !is_chosen(layer) {
                            chosen.push(layer.id);
                        } else if many > 1 {
                            chosen.retain(|&id| id != layer.id);
                        }
                        actions.push(Action::Together(chosen));
                    } else if held.shift {
                        let there = layers.iter().position(|other| other.id == layer.id);
                        let there = there.unwrap_or(place);
                        let all = &layers[place.min(there)..=place.max(there)];
                        actions.push(Action::Together(all.iter().map(|layer| layer.id).collect()));
                    } else if layer.id != active.id || many > 1 {
                        actions.push(Action::Activate(layer.id));
                    }
                }
            });
        }
    });
    actions.extend(edits.into_iter().map(Action::Edit));
}

fn some_name(name: &str) -> &str {
    if name.trim().is_empty() { "(no name)" } else { name }
}

/// Which folders are closed only matters here. It is no part of the drawing.
fn closed(folder: u32) -> Id {
    Id::unique(("closed folder", folder))
}

fn is_closed(ui: &Ui, folder: u32) -> bool {
    ui.data(|data| data.get_temp(closed(folder))).unwrap_or(false)
}

/// Returns whether it was clicked. Of what is hidden there is only a pale eye.
fn eye(ui: &mut Ui, shown: bool) -> bool {
    let help = if shown { "Click to hide it" } else { "Hidden. Click to show it" };
    icons::eye(ui, shown, help).clicked()
}

fn header(
    ui: &mut Ui,
    folder: &Folder,
    layers: &[LayerInfo],
    edits: &mut Vec<Edit>,
    actions: &mut Vec<Action>,
) {
    ui.horizontal(|ui| {
        if eye(ui, folder.shown) {
            edits.push(Edit::ShowFolder(folder.id, !folder.shown));
        }
        let is_closed = is_closed(ui, folder.id);
        let (sign, help) = if is_closed {
            ("\u{23f5}", "Open the folder")
        } else {
            ("\u{23f7}", "Close the folder")
        };
        if ui.small_button(sign).on_hover_text(help).clicked() {
            ui.data_mut(|data| data.insert_temp(closed(folder.id), !is_closed));
        }
        // Several things are changed there, so clicks don't close it.
        let stays = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        let name = egui::RichText::new(some_name(&folder.name)).strong();
        MenuButton::new(name).config(stays).ui(ui, |ui| {
            ui.set_width(WIDE);
            if let Some(name) = name_field(ui, ("name of a folder", folder.id), &folder.name) {
                edits.push(Edit::FolderName(folder.id, name));
            }
            if let Some(much) = opacity(ui, folder.opacity, "How strongly the folder is seen") {
                edits.push(Edit::FolderOpacity(folder.id, much));
            }
            ui.horizontal(|ui| {
                for (text, help, edit) in [
                    ("Folder up", "With all its layers", Edit::MoveFolder(folder.id, true)),
                    ("Folder down", "With all its layers", Edit::MoveFolder(folder.id, false)),
                ] {
                    if ui.button(text).on_hover_text(help).clicked() {
                        edits.push(edit);
                    }
                }
            });
            let help = "To move, copy, remove or merge all that is in it";
            if ui.button("Take all its layers").on_hover_text(help).clicked() {
                let inside = layers.iter().filter(|layer| layer.folder == folder.id);
                actions.push(Action::Together(inside.map(|layer| layer.id).collect()));
                ui.close();
            }
            if ui.button("Remove the folder").on_hover_text("Its layers stay").clicked() {
                edits.push(Edit::RemoveFolder(folder.id));
                ui.close();
            }
        });
    });
}

/// Returns the name when it was changed.
fn name_field(ui: &mut Ui, what: (&str, u32), name: &str) -> Option<String> {
    // While somebody writes, the painter can be a moment behind.
    let id = Id::unique(what);
    let written = ui.data(|data| data.get_temp::<String>(id));
    let mut name = written.unwrap_or_else(|| name.to_owned());
    let field = TextEdit::singleline(&mut name).hint_text("Name").char_limit(60);
    let field = ui.add(field.desired_width(ui.available_width() - 8.0));
    let new = field.changed().then(|| name.clone());
    // Asked before, because egui must not be asked two things at once.
    let writing = field.has_focus();
    ui.data_mut(|data| {
        if writing {
            data.insert_temp(id, name);
        } else {
            data.remove::<String>(id);
        }
    });
    new
}

/// Returns how much it is when it was changed.
fn opacity(ui: &mut Ui, now: f32, help: &str) -> Option<f32> {
    ui.horizontal(|ui| {
        let before = (now * 100.0).round();
        let mut percent = before;
        let slider = Slider::new(&mut percent, 0.0..=100.0).suffix("%").max_decimals(0);
        ui.spacing_mut().slider_width = 100.0;
        ui.add(slider).on_hover_text(help);
        // Not `changed()`: rounding counts as a change there, and that would edit all the time.
        (percent.round() != before).then(|| percent.round() / 100.0)
    })
    .inner
}

/// The settings of the active layer.
fn about(ui: &mut Ui, layer: &LayerInfo, place: usize, status: &Status, edits: &mut Vec<Edit>) {
    if let Some(name) = name_field(ui, ("name of a layer", layer.id), &layer.name) {
        edits.push(Edit::Name(layer.id, name));
    }
    if let Some(much) = opacity(ui, layer.opacity, "How strongly this layer is seen") {
        edits.push(Edit::Opacity(layer.id, much));
    }
    ui.horizontal(|ui| {
        let name = |blend| match blend {
            Blend::Normal => "Normal",
            Blend::Multiply => "Multiply (shadow)",
            Blend::Screen => "Screen (light)",
        };
        ComboBox::from_id_salt("blend").width(130.0).selected_text(name(layer.blend)).show_ui(
            ui,
            |ui| {
                for blend in Blend::ALL {
                    if ui.selectable_label(blend == layer.blend, name(blend)).clicked() {
                        edits.push(Edit::Blend(layer.id, blend));
                    }
                }
            },
        );
        let help = "Paint only goes where some is already, so shapes keep their edges";
        if icons::button(ui, icons::chosen(layer.locked), Icon::Lock, "Lock", help).clicked() {
            edits.push(Edit::Lock(layer.id, !layer.locked));
        }
    });
    ui.horizontal(|ui| {
        let folder = status.folders.iter().find(|folder| folder.id == layer.folder);
        let name = folder.map_or("In no folder", |folder| some_name(&folder.name));
        ComboBox::from_id_salt("folder").width(130.0).truncate().selected_text(name).show_ui(
            ui,
            |ui| {
                if ui.selectable_label(folder.is_none(), "In no folder").clicked() {
                    edits.push(Edit::PutInFolder(layer.id, 0));
                }
                for folder in &status.folders {
                    let is_in = folder.id == layer.folder;
                    if ui.selectable_label(is_in, some_name(&folder.name)).clicked() {
                        edits.push(Edit::PutInFolder(layer.id, folder.id));
                    }
                }
                if ui.selectable_label(false, "In a new folder").clicked() {
                    edits.push(Edit::NewFolder(layer.id));
                }
            },
        );
        let below = place.checked_sub(1).map(|below| &status.layers[below]);
        let on = layer.clipped || below.is_some_and(|below| below.folder == layer.folder);
        let help = "This layer is only seen where the one below has paint";
        let look = icons::Look { on, chosen: layer.clipped };
        if icons::button(ui, look, Icon::Clip, "Clip", help).clicked() {
            edits.push(Edit::Clip(layer.id, !layer.clipped));
        }
    });
}
