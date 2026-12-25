//! The panel with the layers. The upper ones are on top, as in the drawing.

use canvas::{Blend, LayerInfo};
use egui::{Align, ComboBox, Id, Layout, Slider, TextEdit, Ui};

use crate::edit::Edit;
use crate::shared::Status;
use crate::studio::Action;

pub const WIDE: f32 = 196.0;

pub fn show(ui: &mut Ui, status: &Status, actions: &mut Vec<Action>) {
    ui.set_width(WIDE);
    let layers = &status.layers;
    let Some(place) = layers.iter().position(|layer| layer.id == status.active_layer) else {
        return;
    };
    let active = &layers[place];
    let mut edits = Vec::new();
    ui.horizontal(|ui| {
        ui.strong("Layers");
        if ui.button("New").on_hover_text("A new layer above this one").clicked() {
            edits.push(Edit::NewLayer);
        }
        if ui.button("Copy").on_hover_text("Doubles this layer").clicked() {
            edits.push(Edit::CopyLayer);
        }
        let more = layers.len() > 1;
        let delete = ui.add_enabled(more, egui::Button::new("Remove"));
        if delete.on_hover_text("Deletes this layer. Undo brings it back.").clicked() {
            edits.push(Edit::DeleteLayer);
        }
    });
    ui.separator();
    about(ui, active, &mut edits);
    ui.horizontal(|ui| {
        let mut button = |on: bool, text: &str, help: &str, edit: Edit| {
            if ui.add_enabled(on, egui::Button::new(text)).on_hover_text(help).clicked() {
                edits.push(edit);
            }
        };
        let up = Edit::MoveLayer(active.id, place + 1);
        button(place + 1 < layers.len(), "Up", "Over the next layer", up);
        let down = Edit::MoveLayer(active.id, place.saturating_sub(1));
        button(place > 0, "Down", "Under the next layer", down);
        button(place > 0, "Merge down", "One layer out of this and the one below", Edit::MergeDown);
    });
    ui.separator();
    egui::ScrollArea::vertical().id_salt("layers").show(ui, |ui| {
        ui.set_width(WIDE);
        for layer in layers.iter().rev() {
            ui.horizontal(|ui| {
                let mut shown = layer.shown;
                if ui.checkbox(&mut shown, "").on_hover_text("Visible").changed() {
                    edits.push(Edit::Show(layer.id, shown));
                }
                let locked = if layer.locked { " (locked)" } else { "" };
                let name = if layer.name.trim().is_empty() { "(no name)" } else { &layer.name };
                let row =
                    egui::Button::selectable(layer.id == active.id, format!("{name}{locked}"))
                        .truncate();
                let left = Layout::left_to_right(Align::Center).with_main_justify(true);
                let row = ui.with_layout(left.with_main_align(Align::Min), |ui| ui.add(row)).inner;
                if row.clicked() && layer.id != active.id {
                    actions.push(Action::Activate(layer.id));
                }
            });
        }
    });
    actions.extend(edits.into_iter().map(Action::Edit));
}

/// The settings of the active layer.
fn about(ui: &mut Ui, layer: &LayerInfo, edits: &mut Vec<Edit>) {
    // While somebody writes, the painter can be a moment behind.
    let id = Id::unique(("name of a layer", layer.id));
    let written = ui.data(|data| data.get_temp::<String>(id));
    let mut name = written.unwrap_or_else(|| layer.name.clone());
    let field = TextEdit::singleline(&mut name).hint_text("Name").char_limit(60);
    let field = ui.add(field.desired_width(WIDE - 8.0));
    if field.changed() {
        edits.push(Edit::Name(layer.id, name.clone()));
    }
    // Asked before, because egui must not be asked two things at once.
    let writing = field.has_focus();
    ui.data_mut(|data| {
        if writing {
            data.insert_temp(id, name);
        } else {
            data.remove::<String>(id);
        }
    });
    ui.horizontal(|ui| {
        let before = (layer.opacity * 100.0).round();
        let mut percent = before;
        let slider = Slider::new(&mut percent, 0.0..=100.0).suffix("%").max_decimals(0);
        ui.spacing_mut().slider_width = 100.0;
        ui.add(slider).on_hover_text("How strongly this layer is seen");
        // Not `changed()`: rounding counts as a change there, and that would edit all the time.
        if percent.round() != before {
            edits.push(Edit::Opacity(layer.id, percent.round() / 100.0));
        }
    });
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
        let mut locked = layer.locked;
        let help = "Paint only goes where some is already, so shapes keep their edges";
        if ui.checkbox(&mut locked, "Lock").on_hover_text(help).changed() {
            edits.push(Edit::Lock(layer.id, locked));
        }
    });
}
