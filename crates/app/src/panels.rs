//! The panels around the canvas.

use std::sync::LazyLock;

use brush::Kind;
use canvas::{Adjust, Edge, Turn};
use egui::containers::menu::{MenuButton, MenuConfig};
use egui::{
    Button, Color32, ComboBox, DragValue, Key, Label, Modal, PopupCloseBehavior, Response,
    RichText, ScrollArea, Slider, TextStyle, Ui,
};
use project::ExportAs;
use render::{FrameRate, FrameStats};

use crate::colors::{self, Colors};
use crate::cropping::Frame;
use crate::edit::Edit;
use crate::keys::{ALT, COMMAND, ENTER};
use crate::layers;
use crate::maker::{self, Maker};
use crate::shared::{BIGGEST_BRUSH, Question, SMALLEST_BRUSH, Settings, Show, Status, Tool};
use crate::shelf::OwnBrush;
use crate::studio::{Action, Answer};

const FIXED_RATES: [u32; 6] = [60, 120, 144, 160, 180, 240];

/// Where the panels remember what is typed.
const RESIZING: &str = "other size of the drawing";

/// What to do when no pressure arrives. The script that makes the preset is only for Windows.
const PEN_HELP: &str = if cfg!(target_os = "macos") {
    "OpenTabletDriver has to run, and macOS has to allow it in System Settings > \
     Privacy & Security. Then draw a line with the pen."
} else {
    "In OpenTabletDriver choose File > Presets > Drawing, then draw a line."
};

/// On a Mac the bar at the bottom also has to work on a screen that stands upright: there is no
/// room for a note at its end, so the note takes the place of the meter for a moment.
const UPRIGHT: bool = cfg!(target_os = "macos");

/// How to look around. A Mac has its trackpad besides.
const VIEW_HELP: &str = if cfg!(target_os = "macos") {
    "Zoom: pinch, wheel, or Cmd and two fingers\n\
     Turn: turn two fingers, Shift+wheel, or R and drag\n\
     Move: two fingers, or Space and drag\n\
     Only the drawing, without bars: Tab"
} else {
    "Zoom: wheel\nTurn: Shift+wheel, or R and drag\nMove: Space and drag\n\
     Only the drawing, without bars: Tab"
};

pub struct Facts {
    pub status: Status,
    /// Refreshes of the screen that the window is on.
    pub screen_hz: Option<f64>,
    pub zoom: f64,
    pub angle: f64,
    /// Left and right are exchanged.
    pub mirrored: bool,
    pub size: [u32; 2],
    /// What stays when it is cropped.
    pub crop: Option<Frame>,
    /// The pointer is over the canvas.
    pub over_canvas: bool,
    /// `Alt` is down, so a click takes a color.
    pub picking: bool,
    /// The hand moves the drawing.
    pub moving: bool,
    /// The brushes that the user made.
    pub shelf: Vec<OwnBrush>,
    /// How hard the pen pressed the last time, if one that knows it was ever here.
    pub pen: Option<f32>,
}

impl Facts {
    pub fn new(status: Status, show: &Show, shelf: Vec<OwnBrush>, over_canvas: bool) -> Self {
        let view = show.motion.view();
        Self {
            status,
            screen_hz: show.screen_hz,
            zoom: view.zoom,
            angle: view.angle,
            mirrored: view.mirrored,
            size: show.size,
            crop: show.crop,
            over_canvas,
            picking: show.picking,
            moving: show.moving,
            shelf,
            pen: show.pen,
        }
    }
}

/// The color and the layers need more than this. Below it they scroll together.
const LOW: f32 = 440.0;

pub fn show(
    ui: &mut Ui,
    settings: &mut Settings,
    maker: &mut Maker,
    colors: &mut Colors,
    actions: &mut Vec<Action>,
    facts: &Facts,
) {
    if settings.alone {
        alone(ui, settings, actions, facts);
    } else {
        bars(ui, settings, maker, colors, actions, facts);
    }
    if let Some(question) = &facts.status.question {
        ask(ui, question, actions);
    } else if facts.moving {
        ui.set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if facts.over_canvas && !egui::Popup::is_any_open(ui) {
        ui.set_cursor_icon(egui::CursorIcon::Crosshair);
    }
}

/// Only the drawing is seen. But some tools can't be used without their row, and a note is there
/// to be read.
fn alone(ui: &mut Ui, settings: &mut Settings, actions: &mut Vec<Action>, facts: &Facts) {
    if settings.tool.has_end() {
        egui::Panel::top("tools").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| about_tool(ui, settings, actions, facts));
        });
    }
    if let Some((text, left)) = note(facts) {
        // Each text has an area of its own: egui keeps the width of what an area showed last,
        // and a longer note would be squeezed into that.
        let area = egui::Area::new(egui::Id::unique(("note", text))).interactable(false);
        area.anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -16.0)).show(ui, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| ui.strong(text));
        });
        ui.request_repaint_after(left);
    }
}

fn bars(
    ui: &mut Ui,
    settings: &mut Settings,
    maker: &mut Maker,
    colors: &mut Colors,
    actions: &mut Vec<Action>,
    facts: &Facts,
) {
    egui::Panel::top("tools").show(ui, |ui| {
        ui.horizontal_wrapped(|ui| tools(ui, settings, actions, facts));
        ui.horizontal_wrapped(|ui| about_tool(ui, settings, actions, facts));
    });
    egui::Panel::bottom("status").show(ui, |ui| {
        // An upright screen of a Mac can be too narrow for one line.
        let all = |ui: &mut Ui| status(ui, settings, actions, facts);
        if UPRIGHT {
            ui.horizontal_wrapped(all)
        } else {
            ui.horizontal(all)
        };
    });
    if settings.colors || settings.layers {
        egui::Panel::right("layers").resizable(false).show(ui, |ui| {
            let low = settings.colors && settings.layers && ui.available_height() < LOW;
            let mut both = |ui: &mut Ui| {
                if settings.colors {
                    ui.scope(|ui| colors::show(ui, settings, colors));
                    ui.separator();
                }
                if settings.layers {
                    layers::show(ui, &facts.status, actions);
                }
            };
            if low {
                egui::ScrollArea::vertical().id_salt("low").show(ui, both);
            } else {
                both(ui);
            }
        });
    }
    if settings.maker {
        egui::Panel::right("maker").resizable(false).show(ui, |ui| {
            maker::show(ui, settings, maker, actions, &facts.shelf);
        });
    } else {
        maker.close();
    }
}

fn tools(ui: &mut Ui, settings: &mut Settings, actions: &mut Vec<Action>, facts: &Facts) {
    // So all of them fit into one row on the screen of a small laptop.
    ui.spacing_mut().item_spacing.x = 6.0;
    let mut button = |ui: &mut Ui, on: bool, text: &str, keys: &str, action: Action| {
        let help = format!("{COMMAND}+{keys}");
        if ui.add_enabled(on, Button::new(text)).on_hover_text(help).clicked() {
            actions.push(action);
        }
    };
    button(ui, true, "New", "N", Action::New);
    button(ui, true, "Open", "O", Action::Open);
    button(ui, true, "Save", "S", Action::Save);
    let again = format!("Shift+E. {COMMAND}+E does the same once more");
    button(ui, true, "Export", &again, Action::Export);
    ui.separator();
    button(ui, facts.status.can_undo, "Undo", "Z", Action::Undo);
    button(ui, facts.status.can_redo, "Redo", "Shift+Z", Action::Redo);
    ui.separator();
    let brush = settings.brush;
    let draws = settings.tool == Tool::Draw;
    let mut picked = None;
    for (number, kind) in Kind::ALL.into_iter().enumerate() {
        let name = match kind {
            Kind::Ink => "Ink",
            Kind::Soft => "Soft",
            Kind::Textured => "Textured",
            Kind::Pencil => "Pencil",
            Kind::Own => "My brush",
        };
        let on = draws && brush.kind == kind && !brush.erases;
        let help = format!(
            "{}\nShift and a click: a straight line from where the last one ended",
            number + 1
        );
        if ui.selectable_label(on, name).on_hover_text(help).clicked() {
            picked = Some(Action::Choose(kind));
        }
    }
    let own = draws && brush.kind == Kind::Own && !brush.erases;
    if ui
        .selectable_label(own || settings.maker, "My brushes")
        .on_hover_text("Make brushes and choose one. 5 takes the one you had last.")
        .clicked()
    {
        settings.maker ^= true;
    }
    if ui
        .selectable_label(draws && brush.erases, "Eraser")
        .on_hover_text("E, and once more to draw again. It erases with the brush you had.")
        .clicked()
    {
        picked = Some(Action::Eraser);
    }
    let [r, g, b] = settings.brush.color;
    let swatch = Button::new("").fill(Color32::from_rgb(r, g, b));
    let help = "The color. A click opens or closes its panel. X goes back to the one before.";
    if ui.add(swatch.min_size(ui.spacing().interact_size)).on_hover_text(help).clicked() {
        settings.colors ^= true;
    }
    if ui
        .selectable_label(settings.picking || facts.picking, "Pick")
        .on_hover_text(format!(
            "Take a color from the drawing: I and click, or hold {ALT} and click."
        ))
        .clicked()
    {
        picked = Some(Action::Pick);
    }
    ui.separator();
    let selects = |what: &str| format!("{what} Shift adds, {ALT} takes away.");
    for (tool, name, help) in [
        (Tool::Fill, "Fill", "G. Fills everything of one color. A selection is a border.".into()),
        (Tool::Box, "Box", selects("M. Selects a rectangle.")),
        (Tool::Lasso, "Lasso", selects("L. Selects what you go around.")),
        (Tool::Wand, "Wand", selects("W. Selects everything of one color.")),
        (Tool::Move, "Move", "V. Moves, scales and turns the layer, or what is selected.".into()),
    ] {
        if ui.selectable_label(settings.tool == tool, name).on_hover_text(help).clicked() {
            picked = Some(Action::Use(tool));
        }
    }
    // The edge can be changed several times, so clicks don't close it.
    let stays = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let menu = MenuButton::new("Selection").config(stays);
    menu.ui(ui, |ui| selection(ui, settings, actions, facts));
    MenuButton::new("Picture").ui(ui, |ui| picture(ui, actions));
    ui.separator();
    if ui.selectable_label(settings.layers, "Layers").clicked() {
        settings.layers ^= true;
    }
    actions.extend(picked);
}

fn selection(ui: &mut Ui, settings: &mut Settings, actions: &mut Vec<Action>, facts: &Facts) {
    let before = actions.len();
    for (text, help, keys, action) in [
        ("Copy", "What is selected on the layer, or all of it", "C", Action::Copy),
        ("Copy as seen", "With all layers and the paper", "Shift+C", Action::CopyAsSeen),
        ("Cut", "Copies it and takes it away", "X", Action::Cut),
        ("Paste", "As a new layer", "V", Action::Paste),
    ] {
        let button = Button::new(text).shortcut_text(format!("{COMMAND}+{keys}"));
        if ui.add(button).on_hover_text(help).clicked() {
            actions.push(action);
        }
    }
    ui.separator();
    let there = facts.status.has_selection;
    let layer = if there { "it" } else { "the whole layer" };
    let clear = if there { "Clear what is in it" } else { "Clear the layer" };
    for (on, text, help, keys, action) in [
        (true, "Select all", "", format!("{COMMAND}+A"), Action::Edit(Edit::SelectAll)),
        (
            true,
            "Select what is painted",
            "Everything on this layer. Then a brush stays inside of its shape, on any layer.",
            String::new(),
            Action::Edit(Edit::SelectPainted),
        ),
        (there, "Select nothing", "", format!("{COMMAND}+D"), Action::Edit(Edit::SelectNothing)),
        (
            there,
            "Turn around",
            "What was not selected, and only that",
            format!("{COMMAND}+Shift+I"),
            Action::Edit(Edit::InvertSelection),
        ),
        (true, &format!("Fill {layer}"), "", String::new(), Action::FillSelection),
        (true, clear, "", "Delete".to_owned(), Action::Edit(Edit::Clear)),
    ] {
        let button = ui.add_enabled(on, Button::new(text).shortcut_text(keys));
        if !help.is_empty() {
            button.clone().on_hover_text(help);
        }
        if button.clicked() {
            actions.push(action);
        }
    }
    if actions.len() > before {
        ui.close();
    }
    ui.separator();
    ui.add_enabled_ui(there, |ui| {
        ui.horizontal(|ui| {
            ui.label("Edge");
            let by = DragValue::new(&mut settings.edge).range(1..=100).suffix(" px");
            ui.add(by).on_hover_text("By how much: drag, or click to type");
            for (text, help, edge) in [
                ("Bigger", "Moves the edge out", Edge::Bigger as fn(usize) -> Edge),
                ("Smaller", "Moves the edge in", Edge::Smaller),
                ("Softer", "Makes a slope of the edge, so what is painted fades", Edge::Softer),
            ] {
                if ui.button(text).on_hover_text(help).clicked() {
                    actions.push(Action::Edit(Edit::Edge(edge(settings.edge))));
                }
            }
        });
    });
}

fn picture(ui: &mut Ui, actions: &mut Vec<Action>) {
    for (text, help, keys, action) in [
        (
            "Brightness and colors",
            "Of the layer, or of what is selected on it",
            format!("{COMMAND}+U"),
            Action::Use(Tool::Adjust),
        ),
        (
            "Crop",
            "Cuts off what is around a box. It begins at the selection.",
            "C".to_owned(),
            Action::Use(Tool::Crop),
        ),
        (
            "Resize",
            "Makes the whole drawing bigger or smaller, with all layers",
            format!("{COMMAND}+{ALT}+I"),
            Action::Resize,
        ),
        (
            "Turn left",
            "The whole drawing, with all layers",
            String::new(),
            Action::Edit(Edit::Turn(Turn::Left)),
        ),
        (
            "Turn right",
            "The whole drawing, with all layers",
            String::new(),
            Action::Edit(Edit::Turn(Turn::Right)),
        ),
        (
            "Flip sideways",
            "The whole drawing, with all layers. To see it in a mirror only for a moment, press H.",
            String::new(),
            Action::Edit(Edit::Turn(Turn::Over)),
        ),
        (
            "Add a picture",
            "As a new layer. Or drop the file into the window.",
            format!("{COMMAND}+Shift+O"),
            Action::Place,
        ),
    ] {
        if ui.add(Button::new(text).shortcut_text(keys)).on_hover_text(help).clicked() {
            actions.push(action);
        }
    }
}

/// Done and Cancel, for tools that have an end.
fn ends(ui: &mut Ui, actions: &mut Vec<Action>) {
    for (text, help, action) in
        [("Done", ENTER, Action::PutDown), ("Cancel", "Esc", Action::PutBack)]
    {
        if ui.button(text).on_hover_text(help).clicked() {
            actions.push(action);
        }
    }
}

/// Begins another row if there is less space than this in the row. A slider doesn't do that by
/// itself: it would go on outside the window.
fn need(ui: &mut Ui, width: f32) {
    if ui.available_size_before_wrap().x < width {
        ui.end_row();
        // Or the first word would stand higher than what comes after it.
        ui.set_row_height(ui.spacing().interact_size.y);
    }
}

fn about_colors(ui: &mut Ui, adjust: &mut Adjust) {
    ui.spacing_mut().slider_width = 90.0;
    for (name, help, value, most, unit) in [
        ("Brightness", "Black stays black, white stays white", &mut adjust.brightness, 100.0, ""),
        ("Contrast", "Between dark and light", &mut adjust.contrast, 100.0, ""),
        ("Saturation", "How strong the colors are", &mut adjust.saturation, 100.0, ""),
        ("Warmth", "Left bluer, right more yellow", &mut adjust.warmth, 100.0, ""),
        ("Hue", "Turns all colors into others", &mut adjust.hue, 180.0, "\u{b0}"),
    ] {
        // Only the hue is not a part of something.
        let whole = if unit.is_empty() { most } else { 1.0 };
        let mut shown = (*value * whole).round();
        need(ui, 220.0);
        ui.label(name).on_hover_text(help);
        let slider = Slider::new(&mut shown, -most..=most).suffix(unit).max_decimals(0);
        if ui.add(slider).on_hover_text(help).changed() {
            *value = shown.round() / whole;
        }
    }
    if ui.add_enabled(!adjust.is_nothing(), Button::new("All to 0")).clicked() {
        *adjust = Adjust::default();
    }
}

/// The second row: what can be set for the tool that is used.
fn about_tool(ui: &mut Ui, settings: &mut Settings, actions: &mut Vec<Action>, facts: &Facts) {
    match settings.tool {
        Tool::Draw => about_brush(ui, settings, facts),
        Tool::Fill => {
            about_color(ui, settings);
            opacity(ui, settings);
        }
        Tool::Wand => about_color(ui, settings),
        Tool::Box | Tool::Lasso => {
            ui.label(format!(
                "Drag to select. Shift adds, {ALT} takes away, a click selects nothing."
            ));
        }
        Tool::Move => {
            ends(ui, actions);
            for (text, help, action) in [
                ("Flip sideways", "Left becomes right", Action::Flip([true, false])),
                ("Flip upside down", "Top becomes bottom", Action::Flip([false, true])),
            ] {
                if ui.button(text).on_hover_text(help).clicked() {
                    actions.push(action);
                }
            }
            ui.label("Drag inside to move, a handle to scale, outside to turn.").on_hover_text(
                "With Shift, corners change the shape too, and it turns in steps of 15\u{b0}.\n\
                 Arrow keys move it by one pixel, with Shift by ten.",
            );
        }
        Tool::Adjust => {
            ends(ui, actions);
            about_colors(ui, &mut settings.adjust);
        }
        Tool::Crop => {
            ends(ui, actions);
            if let Some([left, top, right, bottom]) = facts.crop {
                together(ui, format!("{} \u{d7} {}", right - left, bottom - top));
            }
            ui.label("Drag a handle, or drag a new box. What is dark will be cut off.");
        }
    }
    ui.separator();
    let mut button = |ui: &mut Ui, text: &str, keys: &str, action: Action| {
        if ui.button(text).on_hover_text(format!("{COMMAND}+{keys}")).clicked() {
            actions.push(action);
        }
    };
    button(ui, "Fit", "0", Action::Fit);
    button(ui, "100%", "1", Action::FullSize);
    let help = "H. Shows everything as in a mirror, where mistakes are easy to see. The drawing \
                itself stays as it is.";
    if ui.selectable_label(facts.mirrored, "Mirror").on_hover_text(help).clicked() {
        actions.push(Action::Mirror);
    }
    together(ui, format!("{}   {:.0}\u{b0}", percent(facts.zoom), degrees(facts.angle)))
        .on_hover_text(VIEW_HELP);
}

/// From 0 to 359.
fn degrees(angle: f64) -> f64 {
    // Adding 0 makes "-0" into "0".
    angle.to_degrees().rem_euclid(360.0).round() % 360.0 + 0.0
}

fn about_color(ui: &mut Ui, settings: &mut Settings) {
    let mut percent = settings.alike.tolerance * 100.0;
    let slider = Slider::new(&mut percent, 0.0..=100.0).suffix("%").max_decimals(0);
    ui.label("Similar colors");
    if ui
        .add(slider)
        .on_hover_text("0%: only exactly the same color. More: also similar ones.")
        .changed()
    {
        settings.alike.tolerance = percent / 100.0;
    }
    ui.checkbox(&mut settings.alike.all_layers, "Look at all layers")
        .on_hover_text("On: lines on other layers are borders too. Off: only this layer counts.");
}

fn opacity(ui: &mut Ui, settings: &mut Settings) {
    let mut percent_opacity = settings.brush.opacity * 100.0;
    let opacity = DragValue::new(&mut percent_opacity).range(1.0..=100.0).suffix("%");
    if ui.add(opacity.max_decimals(0)).on_hover_text("Opacity: drag, or click to type").changed() {
        settings.brush.opacity = percent_opacity / 100.0;
    }
}

fn about_brush(ui: &mut Ui, settings: &mut Settings, facts: &Facts) {
    let size = Slider::new(&mut settings.brush.size, SMALLEST_BRUSH..=BIGGEST_BRUSH);
    ui.add(size.logarithmic(true).suffix(" px").max_decimals(0)).on_hover_text("Size: [ and ]");
    opacity(ui, settings);
    let stays = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    MenuButton::new("Pressure").config(stays).ui(ui, |ui| pressure(ui, settings, facts.pen));
}

fn pressure(ui: &mut Ui, settings: &mut Settings, pen: Option<f32>) {
    ui.label("Pen").on_hover_text(
        "Left: a light touch is enough. Right: you have to press harder.\n\
         In the middle: exactly what the tablet says.",
    );
    ui.horizontal(|ui| {
        ui.label("Light hand");
        ui.add(Slider::new(&mut settings.firmness, -1.0..=1.0).show_value(false));
        ui.label("Firm hand");
    });
    match pen {
        Some(pressure) => ui.label(format!("The tablet sends pressure: {:.0}%", pressure * 100.0)),
        None => ui.label("No pressure has arrived from a tablet yet.").on_hover_text(PEN_HELP),
    };
    ui.separator();
    ui.label("Mouse");
    ui.checkbox(&mut settings.speed_pressure, "Thinner when quick")
        .on_hover_text("Makes up pressure from the speed of the mouse, so lines get thin ends.");
}

/// A label that goes to the next row as a whole. Others are torn if a row is too short for them.
fn together(ui: &mut Ui, text: String) -> Response {
    ui.add(Label::new(text).extend())
}

fn percent(zoom: f64) -> String {
    let percent = zoom * 100.0;
    if percent < 10.0 { format!("{percent:.1}%") } else { format!("{percent:.0}%") }
}

/// What the user should know right now, and for how much longer.
fn note(facts: &Facts) -> Option<(&str, std::time::Duration)> {
    let note = facts.status.note.as_ref()?;
    let left = note.until.saturating_duration_since(std::time::Instant::now());
    (!left.is_zero()).then_some((&note.text, left))
}

fn status(ui: &mut Ui, settings: &mut Settings, actions: &mut Vec<Action>, facts: &Facts) {
    let note = note(facts);
    // Always as wide, so nothing beside it jumps.
    if let Some((text, _)) = note.filter(|_| UPRIGHT) {
        ui.strong(RichText::new(as_wide_as_the_meter(text)).monospace());
    } else {
        ui.monospace(meter_text(facts.status.stats)).on_hover_text(format!(
            "work: making the picture. brush: drawing the line, at the same time.\n\
             lag: from the hand to the finished picture. The screen itself comes on top.\n{}",
            facts.status.graphics
        ));
    }
    ui.separator();
    ui.label("Frame rate");
    frame_rate(ui, &mut settings.frame_rate, facts.screen_hz);
    ui.checkbox(&mut settings.keep_drawing, "Keep drawing to measure")
        .on_hover_text("Off: Drawer rests when nothing changes, and the computer stays cool.");
    ui.separator();
    together(ui, format!("{} \u{d7} {}", facts.size[0], facts.size[1]));
    if ui.button("About").on_hover_text("Version, folder and licences").clicked() {
        actions.push(Action::About);
    }
    if let Some((text, left)) = note {
        if !UPRIGHT {
            ui.separator();
            ui.strong(text);
        }
        ui.request_repaint_after(left);
    }
}

fn frame_rate(ui: &mut Ui, rate: &mut FrameRate, screen_hz: Option<f64>) {
    let name = |rate: FrameRate| match (rate, screen_hz) {
        (FrameRate::MatchScreen, Some(hz)) => format!("Match screen ({hz:.0} Hz)"),
        (FrameRate::MatchScreen, None) => "Match screen".to_owned(),
        (FrameRate::Fixed(rate), _) => format!("{rate} fps"),
        (FrameRate::BatterySaver, _) => "Battery saver".to_owned(),
        (FrameRate::Unlimited, _) => "Unlimited".to_owned(),
    };
    ComboBox::from_id_salt("frame rate")
        .width(150.0)
        .height(300.0)
        .selected_text(name(*rate))
        .show_ui(ui, |ui| {
            let fixed = FIXED_RATES.map(FrameRate::Fixed);
            let others = [FrameRate::BatterySaver, FrameRate::Unlimited];
            for choice in [FrameRate::MatchScreen].into_iter().chain(fixed).chain(others) {
                ui.selectable_value(rate, choice, name(choice));
            }
        });
    if let FrameRate::Fixed(rate) = rate {
        ui.add(DragValue::new(rate).range(10..=1000)).on_hover_text("Any other number");
    }
}

fn meter_text(stats: Option<FrameStats>) -> String {
    let text = stats.map(|s| {
        let lag = s.lag_ms.map_or("    -".to_owned(), |lag| format!("{lag:>5.1}"));
        format!(
            "{:>5.0} fps  slowest {:>5.1} ms  work {:>4.1}  brush {:>4.1}  lag {lag}",
            s.fps, s.slowest_ms, s.work_ms, s.brush_ms
        )
    });
    as_wide_as_the_meter(&text.unwrap_or_else(|| "resting".to_owned()))
}

fn as_wide_as_the_meter(text: &str) -> String {
    format!("{text:<64}")
}

/// Lies over everything until it is answered.
fn ask(ui: &mut Ui, question: &Question, actions: &mut Vec<Action>) {
    let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    let mut answer = None;
    Modal::new(egui::Id::unique("question")).show(ui, |ui| {
        let most = ui.ctx().content_rect().width() - 40.0;
        let about = matches!(question, Question::About { .. });
        ui.set_width(if about { most.min(720.0) } else { 330.0 });
        let mut buttons = |ui: &mut Ui, buttons: &[(&str, Answer)]| {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                for (i, (text, meaning)) in buttons.iter().enumerate() {
                    if ui.button(*text).clicked() || (i == 0 && enter) {
                        answer = Some(*meaning);
                    }
                }
            });
        };
        match question {
            Question::Unsaved => {
                ui.heading("Save the drawing first?");
                ui.label("Otherwise what you drew since the last save is lost.");
                let all = [
                    ("Save", Answer::Save),
                    ("Don't save", Answer::DontSave),
                    ("Cancel", Answer::Cancel),
                ];
                buttons(ui, &all);
            }
            Question::NewSize(size) => {
                ui.heading("New drawing");
                let id = egui::Id::unique("size of a new drawing");
                let mut size = ui.data(|data| data.get_temp(id)).unwrap_or(*size);
                ui.horizontal(|ui| {
                    let most = 1..=canvas::MAX_SIDE;
                    ui.add(DragValue::new(&mut size[0]).range(most.clone()).suffix(" px"));
                    ui.label("wide,");
                    ui.add(DragValue::new(&mut size[1]).range(most).suffix(" px"));
                    ui.label("high");
                });
                ui.data_mut(|data| data.insert_temp(id, size));
                buttons(ui, &[("Create", Answer::Create(size)), ("Cancel", Answer::Cancel)]);
            }
            Question::Resize(old) => {
                ui.heading("Resize the drawing");
                let id = egui::Id::unique(RESIZING);
                let (mut size, mut keeps) =
                    ui.data(|data| data.get_temp(id)).unwrap_or((*old, true));
                let mut changed = [false; 2];
                ui.horizontal(|ui| {
                    for (i, name) in ["wide,", "high"].into_iter().enumerate() {
                        let side = DragValue::new(&mut size[i]).range(1..=canvas::MAX_SIDE);
                        changed[i] = ui.add(side.suffix(" px")).changed();
                        ui.label(name);
                    }
                });
                changed[0] |= ui.checkbox(&mut keeps, "Keep the shape").changed();
                if let Some(i) = changed.iter().position(|&changed| changed && keeps) {
                    let ratio = f64::from(size[i]) / f64::from(old[i]);
                    let other = (f64::from(old[1 - i]) * ratio).round();
                    size[1 - i] = other.clamp(1.0, f64::from(canvas::MAX_SIDE)) as u32;
                }
                ui.label(format!("Now it is {} \u{d7} {}.", old[0], old[1]));
                ui.data_mut(|data| data.insert_temp(id, (size, keeps)));
                buttons(ui, &[("Resize", Answer::Resize(size)), ("Cancel", Answer::Cancel)]);
            }
            Question::Export => {
                ui.heading("Export a picture");
                ui.label("A PNG keeps every pixel. A JPEG is smaller, for sending it.");
                let all = [
                    ("PNG with the paper", Answer::Export(ExportAs::Paper)),
                    ("PNG, see-through", Answer::Export(ExportAs::SeeThrough)),
                    ("JPEG", Answer::Export(ExportAs::Small)),
                    ("Cancel", Answer::Cancel),
                ];
                buttons(ui, &all);
            }
            Question::Recover { name, minutes } => {
                ui.heading("Bring your drawing back?");
                let ago = match minutes {
                    0 => "less than a minute ago".to_owned(),
                    1..120 => format!("{minutes} min ago"),
                    _ => format!("{} hours ago", minutes / 60),
                };
                ui.label(format!(
                    "Drawer was not closed properly. It still has {name}, as it was {ago}."
                ));
                let all = [
                    ("Restore", Answer::Restore),
                    ("Not now", Answer::Cancel),
                    ("Delete it", Answer::Delete),
                ];
                buttons(ui, &all);
            }
            Question::About { folder } => {
                ui.heading(concat!("Drawer ", env!("CARGO_PKG_VERSION")));
                if !folder.is_empty() {
                    ui.label(format!("Your settings and brushes are in {folder}"));
                }
                ui.add_space(8.0);
                licences(ui);
                buttons(ui, &[("Close", Answer::Cancel)]);
            }
            Question::TwoVersions { yours, other } => {
                ui.heading("There are two versions now");
                ui.label(format!(
                    "Something else has changed this file since you opened it. Your drawing is \
                     saved as {yours}. The other version is beside it, as {other}."
                ));
                buttons(ui, &[("OK", Answer::Cancel)]);
            }
            Question::Problem(text) => {
                ui.heading("That did not work");
                ui.label(text);
                buttons(ui, &[("OK", Answer::Cancel)]);
            }
        }
    });
    if escape {
        answer = Some(Answer::Cancel);
    }
    if answer.is_some() {
        // The next new drawing starts with the size of the one that is there then.
        ui.data_mut(|data| {
            data.remove::<[u32; 2]>(egui::Id::unique("size of a new drawing"));
            data.remove::<([u32; 2], bool)>(egui::Id::unique(RESIZING));
        });
    }
    actions.extend(answer.map(Action::Answer));
}

// Each system has other libraries. Made by `scripts/licences.ps1` and `scripts/licences-mac.py`.
#[cfg(not(target_os = "macos"))]
const LICENCES: &str = include_str!("../licences.txt");
#[cfg(target_os = "macos")]
const LICENCES: &str = include_str!("../licences-mac.txt");

/// Whoever gave their work to Drawer wants this to be in every copy of it.
fn licences(ui: &mut Ui) {
    static LINES: LazyLock<Vec<&str>> = LazyLock::new(|| LICENCES.lines().collect());
    let height = ui.text_style_height(&TextStyle::Monospace);
    let most = (ui.ctx().content_rect().height() - 220.0).clamp(80.0, 420.0);
    // Only the lines that can be seen are laid out.
    let area = ScrollArea::both().auto_shrink(false).max_height(most);
    area.show_rows(ui, height, LINES.len(), |ui, rows| {
        for line in &LINES[rows] {
            ui.add(Label::new(RichText::new(*line).monospace()).extend());
        }
    });
}

#[cfg(test)]
mod tests {
    use brush::Shape;
    use canvas::{Blend, LayerInfo};

    use super::*;
    use crate::shared::{Note, RECENT};

    fn some_stats(fps: f64, slowest_ms: f64, work_ms: f64, lag_ms: Option<f64>) -> FrameStats {
        FrameStats { fps, slowest_ms, work_ms, brush_ms: work_ms, lag_ms }
    }

    #[test]
    fn the_meter_is_always_as_wide() {
        let widths = [
            Some(some_stats(160.0, 6.3, 0.4, None)),
            Some(some_stats(2400.0, 123.4, 12.3, Some(123.4))),
            None,
        ]
        .map(|s| meter_text(s).chars().count());
        assert_eq!(widths, [widths[0]; 3]);
    }

    #[test]
    fn the_angle_is_never_minus_0() {
        let nearly = std::f64::consts::TAU - 0.001;
        for (angle, text) in [(-0.0, "0"), (-1e-9, "0"), (-0.1, "354"), (1.0, "57"), (nearly, "0")]
        {
            assert_eq!(format!("{:.0}", degrees(angle)), text, "{angle}");
        }
    }

    /// The panels with a mouse, but without a window.
    struct Bar {
        context: egui::Context,
        settings: Settings,
        maker: Maker,
        colors: Colors,
        shelf: Vec<OwnBrush>,
        actions: Vec<Action>,
        question: Option<Question>,
        layers: Vec<LayerInfo>,
        note: Option<Note>,
        width: f32,
        height: f32,
        time: f64,
        /// Where the square and the bar with the hues are.
        meshes: Vec<egui::Rect>,
    }

    impl Bar {
        fn new() -> Self {
            Self {
                context: egui::Context::default(),
                settings: Settings::default(),
                maker: Maker::default(),
                colors: Colors::default(),
                shelf: Vec::new(),
                actions: Vec::new(),
                question: None,
                layers: [(1, "Paint"), (2, "Lines"), (3, "Light")]
                    .map(|(id, name)| LayerInfo::new(id, name.to_owned()))
                    .to_vec(),
                note: None,
                width: 1280.0,
                height: 800.0,
                time: 0.0,
                meshes: Vec::new(),
            }
        }

        /// Returns every text and where it is.
        fn frame(&mut self, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
            self.time += 0.006;
            let size = egui::vec2(self.width, self.height);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let status = Status {
                stats: Some(some_stats(160.0, 6.8, 0.9, Some(5.0))),
                can_undo: true,
                question: self.question.clone(),
                layers: self.layers.clone(),
                active_layer: 2,
                has_selection: true,
                note: self.note.clone(),
                ..Default::default()
            };
            let shown = Show { screen_hz: Some(160.0), size: [4000, 3000], ..Default::default() };
            let facts = Facts::new(status, &shown, self.shelf.clone(), false);
            let mut actions = Vec::new();
            let output = self.context.run_ui(input, |ui| {
                actions.clear();
                let Self { settings, maker, colors, .. } = self;
                show(ui, settings, maker, colors, &mut actions, &facts);
            });
            self.actions.extend(actions);
            let mut texts = Vec::new();
            self.meshes.clear();
            for shape in output.shapes {
                texts_in(&shape.shape, &mut texts);
                if let egui::Shape::Mesh(mesh) = &shape.shape {
                    self.meshes.push(mesh.calc_bounds());
                }
            }
            texts
        }

        fn rest(&mut self) -> Vec<(String, egui::Rect)> {
            (0..12).map(|_| self.frame(Vec::new())).last().unwrap()
        }

        fn drag(&mut self, places: &[egui::Pos2]) {
            for (i, &pos) in places.iter().enumerate() {
                self.frame(vec![egui::Event::PointerMoved(pos)]);
                if i == 0 {
                    self.frame(vec![button(pos, true)]);
                }
            }
            self.frame(vec![button(*places.last().unwrap(), false)]);
            self.rest();
        }

        fn click(&mut self, text: &str) {
            let texts = self.rest();
            let place = texts.iter().find(|(there, _)| there == text);
            let pos = place.unwrap_or_else(|| panic!("no {text} in {texts:?}")).1.center();
            for event in [egui::Event::PointerMoved(pos), button(pos, true), button(pos, false)] {
                self.frame(vec![event]);
                self.rest();
            }
        }
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn texts_in(shape: &egui::Shape, texts: &mut Vec<(String, egui::Rect)>) {
        match shape {
            egui::Shape::Text(text) => {
                texts.push((text.galley.text().to_owned(), text.visual_bounding_rect()));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts_in(shape, texts)),
            _ => {}
        }
    }

    #[test]
    fn every_button_does_its_job() {
        let mut bar = Bar::new();
        for text in ["New", "Open", "Save", "Export", "Undo", "Redo", "Fit", "100%", "About"] {
            bar.click(text);
        }
        // Redo is off, because there is nothing to repeat.
        let wanted = [
            Action::New,
            Action::Open,
            Action::Save,
            Action::Export,
            Action::Undo,
            Action::Fit,
            Action::FullSize,
            Action::About,
        ];
        assert_eq!(bar.actions, wanted);
    }

    #[test]
    fn what_is_pasted_or_typed_after_a_click_takes_the_place_of_the_number() {
        let pasted = ["#ff8800", "   #ff8800 "].map(|text| egui::Event::Paste(text.into()));
        for event in pasted.into_iter().chain([egui::Event::Text("f80".into())]) {
            let mut bar = Bar::new();
            bar.settings.brush.color = [200, 30, 40];
            bar.click("c81e28");
            bar.frame(vec![event]);
            bar.rest();
            assert_eq!(bar.settings.brush.color, [255, 136, 0]);
        }
    }

    #[test]
    fn a_color_can_be_chosen_in_every_way() {
        let mut bar = Bar::new();
        bar.rest();
        let [square, hues] = bar.meshes[..] else { panic!("{:?}", bar.meshes) };
        let at = |place: egui::Rect, x, y| place.lerp_inside(egui::vec2(x, y));
        // A third of the way is green, and the corner at the top right is the pure color. It
        // counts too if the hand leaves the square.
        bar.drag(&[at(hues, 0.9, 0.5), at(hues, 1.0 / 3.0, 0.5)]);
        bar.drag(&[at(square, 0.4, 0.4), at(square, 1.4, -0.3)]);
        assert_eq!(bar.settings.brush.color, [0, 255, 0]);
        bar.drag(&[at(square, 0.5, 0.5)]);
        let [r, g, b] = bar.settings.brush.color;
        assert!(r == b && r.abs_diff(64) < 3 && g.abs_diff(128) < 3, "{r} {g} {b}");
        // Black forgets nothing.
        bar.drag(&[at(square, 0.5, 0.5), at(square, 0.5, 1.0)]);
        assert_eq!(bar.settings.brush.color, [0; 3]);
        bar.drag(&[at(square, 0.5, 1.0), at(square, 0.5, 0.0)]);
        let [r, g, b] = bar.settings.brush.color;
        assert!(r == b && r.abs_diff(128) < 3 && g == 255, "{r} {g} {b}");

        // By its number. What is there is replaced.
        let select_all = egui::Event::Key {
            key: Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        bar.click(&colors::number(bar.settings.brush.color));
        bar.frame(vec![select_all.clone()]);
        // It counts at once, so whoever draws now does it in this color.
        for (text, color) in [
            ("f8", bar.settings.brush.color),
            ("0", [255, 136, 0]),
            ("0", [255, 136, 0]),
            ("1", [255, 136, 0]),
            ("7", [248, 0, 23]),
        ] {
            bar.frame(vec![egui::Event::Text(text.into())]);
            assert_eq!(bar.settings.brush.color, color, "{text}");
        }
        bar.frame(vec![select_all.clone()]);
        bar.frame(vec![egui::Event::Text("#C81E28".into())]);
        assert_eq!(bar.settings.brush.color, [200, 30, 40]);
        // Whoever chooses another way while the field is open means that one.
        bar.drag(&[at(square, 0.5, 0.0)]);
        let chosen = bar.settings.brush.color;
        assert_ne!(chosen, [200, 30, 40]);
        bar.click(&colors::number(chosen));
        bar.settings.brush.color = [200, 30, 40];
        bar.rest();
        // Also with a tap that is so quick that the finger is up again in the same picture.
        for (place, wanted) in [(at(square, 0.0, 0.0), [255; 3]), (at(square, 0.5, 1.0), [0; 3])] {
            bar.click(&colors::number(bar.settings.brush.color));
            bar.frame(vec![egui::Event::PointerMoved(place)]);
            bar.frame(vec![button(place, true), button(place, false)]);
            bar.rest();
            assert_eq!(bar.settings.brush.color, wanted);
        }
        bar.settings.brush.color = [200, 30, 40];
        bar.click("c81e28");

        // Nonsense is forgotten when the writing ends.
        bar.frame(vec![select_all]);
        bar.frame(vec![egui::Event::Text("hello".into())]);
        bar.drag(&[at(square, 0.5, -0.1)]);
        assert!(bar.rest().iter().any(|(text, _)| text == "c81e28"));

        // By one of the last ones.
        for color in [[1, 2, 3], [4, 5, 6]] {
            assert!(bar.settings.uses(color));
        }
        bar.drag(&[at(hues, 0.18, 3.4)]);
        assert_eq!(bar.settings.brush.color, [1, 2, 3]);
        bar.drag(&[at(hues, 0.05, 3.4)]);
        assert_eq!(bar.settings.brush.color, [4, 5, 6]);
        // Empty ones do nothing.
        bar.drag(&[at(hues, 0.9, 3.4)]);
        assert_eq!(bar.settings.brush.color, [4, 5, 6]);

        // The layers stay when it is closed.
        bar.settings.colors = false;
        let texts = bar.rest();
        assert!(bar.meshes.is_empty() && texts.iter().any(|(text, _)| text == "Merge down"));
        bar.settings.layers = false;
        assert!(!bar.rest().iter().any(|(text, _)| text == "Merge down"));
    }

    #[test]
    fn in_a_low_window_the_layers_can_still_be_reached() {
        for height in [400.0, 480.0, 560.0, 640.0] {
            let mut bar = Bar { height, ..Bar::new() };
            bar.rest();
            let over = egui::pos2(bar.width - 40.0, height / 2.0);
            bar.frame(vec![egui::Event::PointerMoved(over)]);
            for _ in 0..30 {
                bar.frame(vec![egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0.0, -1.0),
                    source: egui::MouseWheelSource::Wheel,
                    phase: egui::TouchPhase::Move,
                    modifiers: egui::Modifiers::NONE,
                }]);
            }
            let texts = bar.rest();
            let lowest = texts.iter().find(|(text, _)| text == "Paint").unwrap().1;
            let status = texts.iter().find(|(text, _)| text == "About").unwrap().1;
            assert!(lowest.bottom() <= status.top(), "{height}: {lowest} {status}");
        }
    }

    #[test]
    fn the_last_colors_are_kept_in_order() {
        let mut settings = Settings::default();
        let color = |i: usize| [i as u8, 0, 0];
        assert!((0..RECENT).all(|i| settings.uses(color(i))));
        let newest = std::array::from_fn(|i| Some(color(RECENT - 1 - i)));
        assert_eq!(settings.recent, newest);
        // In the first row nothing jumps around.
        assert!(!settings.uses(color(RECENT - 1)) && !settings.uses(color(RECENT / 2)));
        assert_eq!(settings.recent, newest);
        // The oldest one is used again, so another one is lost next.
        assert!(settings.uses(color(0)) && settings.uses([9, 9, 9]));
        assert_eq!(settings.recent[..3], [Some([9; 3]), Some(color(0)), Some(color(RECENT - 1))]);
        assert!(!settings.recent.contains(&Some(color(1))));
    }

    #[test]
    fn without_bars_only_what_is_needed_is_there() {
        let mut bar = Bar::new();
        bar.settings.maker = true;
        bar.settings.alone = true;
        let texts =
            |bar: &mut Bar| bar.rest().into_iter().map(|(text, _)| text).collect::<Vec<_>>();
        assert_eq!(texts(&mut bar), [""; 0]);
        bar.note = Some(Note::new("Saved"));
        assert_eq!(texts(&mut bar), ["Saved"]);
        bar.note = None;
        for tool in [Tool::Move, Tool::Adjust, Tool::Crop] {
            bar.settings.tool = tool;
            let texts = texts(&mut bar);
            let has = |part: &str| texts.iter().any(|text| text == part);
            assert!(has("Done") && has("Cancel") && !has("New") && !has("Layers"), "{texts:?}");
        }
        bar.click("Cancel");
        assert_eq!(bar.actions, [Action::PutBack]);
        bar.settings.tool = Tool::Draw;
        bar.question = Some(Question::Unsaved);
        bar.click("Don't save");
        assert_eq!(bar.actions[1..], [Action::Answer(Answer::DontSave)]);
    }

    #[test]
    fn a_long_note_without_bars_is_not_squeezed_by_the_short_one_before_it() {
        let mut bar = Bar::new();
        bar.settings.alone = true;
        bar.note = Some(Note::new("Saved"));
        bar.rest();
        let long = "There is nothing on this layer, or not in the selection";
        bar.note = Some(Note::new(long));
        let (_, place) = bar.rest().into_iter().find(|(text, _)| text == long).unwrap();
        // In one row, in the middle.
        assert!(place.height() < 20.0, "{place:?}");
        assert!((place.center().x - bar.width / 2.0).abs() < 2.0, "{place:?}");
    }

    #[test]
    fn two_colors_can_take_turns() {
        let mut settings = Settings::default();
        let (red, blue, green) = ([200, 0, 0], [0, 0, 200], [0, 200, 0]);
        let go_back = |settings: &mut Settings| {
            settings.brush.color = settings.color_before().unwrap();
            settings.brush.color
        };
        assert_eq!(settings.color_before(), None);
        // After a start only the last colors are known.
        settings.recent[0] = Some(green);
        assert_eq!(go_back(&mut settings), green);
        for color in [red, blue, red, red] {
            settings.brush.color = color;
            settings.uses(color);
        }
        // The rows would say that it was another one: nothing moves in them.
        assert_eq!(settings.recent[..3], [Some(blue), Some(red), Some(green)]);
        for color in [blue, red, blue] {
            assert_eq!(go_back(&mut settings), color);
        }
        settings.uses(blue);
        assert_eq!(go_back(&mut settings), red);
        // One that was only looked at doesn't count.
        settings.brush.color = green;
        assert_eq!([go_back(&mut settings), go_back(&mut settings)], [blue, red]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn notes_and_the_bar_at_the_bottom_fit_on_an_upright_screen() {
        for width in [640.0, 900.0, 1040.0, 1080.0, 1280.0] {
            let mut bar = Bar { width, ..Bar::new() };
            let without = bar.rest();
            bar.note = Some(Note::new("Saved a copy: my cat 12.drawer"));
            let with = bar.rest();
            for (text, place) in without.iter().chain(&with).filter(|(text, _)| !text.is_empty()) {
                assert!(place.right() <= width, "{text} ends at {} of {width}", place.right());
            }
            let has = |texts: &[(String, egui::Rect)], part: &str| {
                texts.iter().any(|(text, _)| text.contains(part))
            };
            assert!(has(&with, "my cat 12") && !has(&with, "slowest"));
            // Nothing jumps when it comes.
            let place = |texts: &[(String, egui::Rect)]| {
                texts.iter().find(|(text, _)| text == "About").unwrap().1
            };
            assert_eq!(place(&without), place(&with));
        }
    }

    #[test]
    fn everything_about_a_tool_fits_into_the_window() {
        for width in [640.0, 780.0, 900.0, 1000.0, 1040.0, 1080.0, 1280.0, 1920.0] {
            let mut bar = Bar { width, ..Bar::new() };
            for tool in [
                Tool::Draw,
                Tool::Fill,
                Tool::Wand,
                Tool::Box,
                Tool::Lasso,
                Tool::Move,
                Tool::Adjust,
                Tool::Crop,
            ] {
                bar.settings.tool = tool;
                let texts = bar.rest();
                for (text, place) in texts.iter().filter(|(text, _)| !text.is_empty()) {
                    let end = place.right();
                    assert!(end <= width, "{tool:?}: {text} ends at {end} of {width}");
                }
                assert!(texts.iter().any(|(text, _)| text == "Fit"));
                // Each word stands as high as its number, also where a new row begins.
                for pair in texts.windows(2).filter(|_| tool == Tool::Adjust) {
                    let [(name, word), (_, number)] = pair else { unreachable!() };
                    if ["Brightness", "Contrast", "Saturation", "Warmth", "Hue"].contains(&&**name)
                    {
                        let off = word.center().y - number.center().y;
                        assert!(off.abs() < 1.5, "{width}: {name} is off by {off}");
                    }
                }
            }
        }
    }

    #[test]
    fn all_tools_stand_in_one_row_on_a_small_laptop() {
        // A MacBook Air with larger text, or 1920 pixels at 150%.
        let texts = Bar { width: 1280.0, ..Bar::new() }.rest();
        let place = |name: &str| texts.iter().find(|(text, _)| text == name).unwrap().1;
        assert!(place("Layers").top() < place("New").bottom());
        assert!(place("Fit").top() > place("New").bottom());
    }

    #[test]
    fn short_words_are_never_torn() {
        for width in (640..=1920).step_by(8) {
            let mut bar = Bar { width: width as f32, ..Bar::new() };
            for tool in [Tool::Draw, Tool::Fill, Tool::Box, Tool::Move, Tool::Adjust, Tool::Crop] {
                bar.settings.tool = tool;
                for (text, place) in bar.rest() {
                    let torn = text.len() < 30 && place.height() > 20.0;
                    assert!(!torn, "{width} {tool:?}: {text}");
                }
            }
        }
    }

    #[test]
    fn the_licences_can_be_read() {
        let mut bar = Bar::new();
        bar.question = Some(Question::About { folder: "D:/Drawer data".to_owned() });
        let texts = bar.rest();
        let has = |part: &str| texts.iter().any(|(text, _)| text.contains(part));
        assert!(has("D:/Drawer data") && has("work of many others") && has("Close"));
        // Far fewer than there are, or the panels would get slow.
        assert!(texts.len() < 150, "{}", texts.len());
        for part in ["egui 0.", "winit 0.", "Font: Ubuntu Light", "The Rust Standard Library"] {
            assert!(LICENCES.contains(part), "{part}");
        }
        // The list of this system, not the one of the other.
        assert_eq!(LICENCES.contains("objc2 0."), cfg!(target_os = "macos"));
        bar.click("Close");
        assert_eq!(bar.actions, [Action::Answer(Answer::Cancel)]);
    }

    #[test]
    fn every_frame_rate_can_be_chosen() {
        let mut bar = Bar::new();
        let mut shown = "Match screen (160 Hz)".to_owned();
        for (text, rate) in [
            ("144 fps", FrameRate::Fixed(144)),
            ("Unlimited", FrameRate::Unlimited),
            ("Battery saver", FrameRate::BatterySaver),
            ("Match screen (160 Hz)", FrameRate::MatchScreen),
        ] {
            bar.click(&shown);
            bar.click(text);
            assert_eq!(bar.settings.frame_rate, rate);
            shown = text.to_owned();
        }
    }

    #[test]
    fn boxes_can_be_ticked() {
        let mut bar = Bar::new();
        bar.click("Pressure");
        bar.click("Thinner when quick");
        // The first click only closes the menu.
        bar.click("Undo");
        bar.click("Keep drawing to measure");
        assert!(bar.settings.speed_pressure && bar.settings.keep_drawing);
    }

    #[test]
    fn a_brush_can_be_made() {
        let mut bar = Bar::new();
        bar.click("My brushes");
        bar.click("New brush");
        assert_eq!(bar.actions, [Action::NewBrush]);
        let recipe = bar.settings.brush.recipe;
        bar.shelf.push(OwnBrush { id: 9, name: "Leaf".into(), recipe, size: 20.0, opacity: 1.0 });
        bar.click("Leaf");
        assert_eq!(bar.actions[1..], [Action::ChooseOwn(9)]);
        bar.settings.choose_own(&bar.shelf[0]);
        bar.actions.clear();

        bar.click("Square");
        assert_eq!(bar.settings.brush.recipe.shape, Shape::Square);
        bar.click("Drawn by me");
        let Shape::Drawn(first) = bar.settings.brush.recipe.shape else { panic!("not drawn") };
        // Draw on it with the hand. The pad is just above its buttons.
        let [x, y] = {
            let texts = bar.rest();
            let below = texts.iter().find(|(text, _)| text == "Clear").unwrap().1;
            [below.center().x, below.top() - 40.0]
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: egui::pos2(x, y),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        bar.frame(vec![egui::Event::PointerMoved(egui::pos2(x, y))]);
        bar.frame(vec![button(true)]);
        bar.frame(vec![egui::Event::PointerMoved(egui::pos2(x + 30.0, y))]);
        bar.frame(vec![button(false)]);
        bar.rest();
        let Shape::Drawn(second) = bar.settings.brush.recipe.shape else { panic!("not drawn") };
        let paint = |tip: brush::Tip| tip.pixels().iter().map(|&p| u64::from(p)).sum::<u64>();
        assert!(paint(second) > paint(first) + 100_000);
        // A quick tap makes a dot.
        let pos = egui::pos2(x, y - 25.0);
        let tap = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        bar.frame(vec![egui::Event::PointerMoved(pos)]);
        bar.frame(vec![tap(true), tap(false)]);
        let Shape::Drawn(dot) = bar.settings.brush.recipe.shape else { panic!("not drawn") };
        assert!(paint(dot) > paint(second) + 10_000, "{} {}", paint(dot), paint(second));
        bar.click("Clear");
        let Shape::Drawn(third) = bar.settings.brush.recipe.shape else { panic!("not drawn") };
        assert_eq!(paint(third), 0);

        bar.click("Make a copy");
        bar.click("Delete");
        assert_eq!(bar.actions, [Action::CopyBrush]);
        // Closing the panel is no yes, and neither is a double click.
        bar.click("Close");
        bar.settings.maker = true;
        let texts = bar.rest();
        let pos = texts.iter().find(|(text, _)| text == "Delete").unwrap().1.center();
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        bar.frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false, true, false, true, false] {
            bar.frame(vec![button(pressed)]);
        }
        assert_eq!(bar.actions, [Action::CopyBrush]);
        bar.click("Really delete it");
        assert_eq!(bar.actions[1..], [Action::DeleteBrush(9)]);
        bar.click("Close");
        assert!(!bar.settings.maker);
    }

    #[test]
    fn questions_can_be_answered() {
        for (question, text, answer) in [
            (Question::Unsaved, "Save", Answer::Save),
            (Question::Unsaved, "Don't save", Answer::DontSave),
            (Question::Unsaved, "Cancel", Answer::Cancel),
            (Question::NewSize([4000, 3000]), "Create", Answer::Create([4000, 3000])),
            (Question::Resize([4000, 3000]), "Resize", Answer::Resize([4000, 3000])),
            (Question::Problem("Oh.".to_owned()), "OK", Answer::Cancel),
            (
                Question::TwoVersions { yours: String::new(), other: String::new() },
                "OK",
                Answer::Cancel,
            ),
            (Question::Export, "PNG with the paper", Answer::Export(ExportAs::Paper)),
            (Question::Export, "PNG, see-through", Answer::Export(ExportAs::SeeThrough)),
            (Question::Export, "JPEG", Answer::Export(ExportAs::Small)),
            (Question::Recover { name: "cat".to_owned(), minutes: 3 }, "Restore", Answer::Restore),
            (Question::Recover { name: "cat".to_owned(), minutes: 3 }, "Delete it", Answer::Delete),
        ] {
            let mut bar = Bar::new();
            bar.question = Some(question);
            // The question comes after the bar, so its button is the last with this text.
            let texts = bar.rest();
            let place = texts.iter().rev().find(|(there, _)| there == text).unwrap().1;
            let button = |pressed| egui::Event::PointerButton {
                pos: place.center(),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for event in [egui::Event::PointerMoved(place.center()), button(true), button(false)] {
                bar.frame(vec![event]);
            }
            assert_eq!(bar.actions, [Action::Answer(answer)], "{text}");
        }
    }

    #[test]
    fn brushes_can_be_chosen() {
        let mut bar = Bar::new();
        for text in ["Ink", "Soft", "Textured", "Pencil", "Eraser", "Pick"] {
            bar.click(text);
        }
        let mut wanted: Vec<_> = Kind::ALL.into_iter().map(Action::Choose).collect();
        wanted.extend([Action::Eraser, Action::Pick]);
        assert_eq!(bar.actions, wanted);
    }

    #[test]
    fn tools_can_be_chosen() {
        let mut bar = Bar::new();
        for text in ["Fill", "Box", "Lasso", "Wand", "Move"] {
            bar.click(text);
        }
        let wanted = [Tool::Fill, Tool::Box, Tool::Lasso, Tool::Wand, Tool::Move].map(Action::Use);
        assert_eq!(bar.actions, wanted);
        bar.actions.clear();
        bar.settings.tool = Tool::Move;
        for text in ["Done", "Cancel", "Flip sideways", "Flip upside down"] {
            bar.click(text);
        }
        let flips = [[true, false], [false, true]].map(Action::Flip);
        assert_eq!(bar.actions[..2], [Action::PutDown, Action::PutBack]);
        assert_eq!(bar.actions[2..], flips);
        bar.actions.clear();
        for (text, action) in [
            ("Brightness and colors", Action::Use(Tool::Adjust)),
            ("Crop", Action::Use(Tool::Crop)),
            ("Resize", Action::Resize),
            ("Add a picture", Action::Place),
        ] {
            bar.click("Picture");
            bar.click(text);
            assert_eq!(bar.actions.pop(), Some(action));
        }
        bar.settings.tool = Tool::Adjust;
        bar.settings.adjust.warmth = 0.5;
        bar.click("All to 0");
        assert!(bar.settings.adjust.is_nothing());
        for tool in [Tool::Adjust, Tool::Crop] {
            bar.settings.tool = tool;
            bar.click("Done");
            bar.click("Cancel");
            assert_eq!(bar.actions, [Action::PutDown, Action::PutBack]);
            bar.actions.clear();
        }
        bar.settings.tool = Tool::Wand;
        bar.click("Look at all layers");
        assert!(!bar.settings.alike.all_layers);
        for (text, action) in [
            ("Select all", Action::Edit(Edit::SelectAll)),
            ("Select nothing", Action::Edit(Edit::SelectNothing)),
            ("Select what is painted", Action::Edit(Edit::SelectPainted)),
            ("Turn around", Action::Edit(Edit::InvertSelection)),
            ("Fill it", Action::FillSelection),
            ("Clear what is in it", Action::Edit(Edit::Clear)),
        ] {
            bar.click("Selection");
            bar.click(text);
            assert_eq!(bar.actions.pop(), Some(action));
            assert!(!bar.rest().iter().any(|(there, _)| there == text), "{text} closes the menu");
        }
        // The edge often needs more than one click.
        bar.click("Selection");
        bar.settings.edge = 7;
        for (text, edge) in [
            ("Bigger", Edge::Bigger(7)),
            ("Bigger", Edge::Bigger(7)),
            ("Smaller", Edge::Smaller(7)),
            ("Softer", Edge::Softer(7)),
        ] {
            bar.click(text);
            assert_eq!(bar.actions.pop(), Some(Action::Edit(Edit::Edge(edge))));
        }
    }

    #[test]
    fn layers_can_be_changed() {
        let mut bar = Bar::new();
        for (text, edit) in [
            ("New", None),
            ("Copy", Some(Edit::CopyLayer)),
            ("Remove", Some(Edit::DeleteLayer)),
            ("Up", Some(Edit::MoveLayer(2, 2))),
            ("Down", Some(Edit::MoveLayer(2, 0))),
            ("Merge down", Some(Edit::MergeDown)),
            ("Lock", Some(Edit::Lock(2, true))),
        ] {
            bar.click(text);
            // "New" is also a button for drawings, and that one comes first.
            assert_eq!(bar.actions.pop(), Some(edit.map_or(Action::New, Action::Edit)));
        }
        bar.click("Paint");
        assert_eq!(bar.actions.pop(), Some(Action::Activate(1)));
        bar.click("Normal");
        bar.click("Multiply (shadow)");
        assert_eq!(bar.actions.pop(), Some(Action::Edit(Edit::Blend(2, Blend::Multiply))));
        assert!(bar.actions.is_empty());
        bar.click("Layers");
        assert!(!bar.settings.layers);
    }

    #[test]
    fn looking_changes_nothing() {
        let mut bar = Bar::new();
        for tool in [Tool::Draw, Tool::Fill, Tool::Wand, Tool::Move, Tool::Adjust, Tool::Crop] {
            bar.settings.tool = tool;
            for percent in 0..=100 {
                let part = percent as f32 / 100.0;
                bar.layers[1].opacity = part;
                bar.settings.alike.tolerance = part;
                let adjust = Adjust { contrast: part, hue: percent as f32, ..Default::default() };
                bar.settings.adjust = adjust;
                bar.settings.brush.opacity = part.max(0.01);
                bar.frame(Vec::new());
                assert_eq!(bar.actions, [], "{percent}");
                assert_eq!(bar.settings.adjust, adjust);
                assert!((bar.settings.alike.tolerance - part).abs() < 1e-5);
                assert!((bar.settings.brush.opacity - part.max(0.01)).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn enter_and_escape_answer_too() {
        for (key, answer) in [(Key::Enter, Answer::Save), (Key::Escape, Answer::Cancel)] {
            let mut bar = Bar::new();
            bar.question = Some(Question::Unsaved);
            bar.rest();
            bar.frame(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
            assert_eq!(bar.actions, [Action::Answer(answer)]);
        }
    }
}
