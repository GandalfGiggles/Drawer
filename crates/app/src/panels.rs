//! The panels around the canvas.

use std::sync::LazyLock;

use brush::{Brush, Kind};
use canvas::{Adjust, Edge};
use egui::{
    Button, Color32, ComboBox, DragValue, Key, Label, Modal, Popup, PopupCloseBehavior, Response,
    RichText, ScrollArea, Slider, TextStyle, Ui,
};
use project::ExportAs;
use render::{FrameRate, FrameStats};

use crate::colors::Colors;
use crate::cropping::Frame;
use crate::docks;
use crate::edit::Edit;
use crate::icons::{self, Icon, chosen};
use crate::keys::{ALT, ENTER};
use crate::maker::Maker;
use crate::menus;
use crate::shared::{
    BIGGEST_BRUSH, CROSSHAIR_SIZES, Crosshair, Middle, Question, SMALLEST_BRUSH, Settings, Show,
    Status, Thumbnail, Tool,
};
use crate::shelf::{self, OwnBrush};
use crate::shortcuts::{self, Shortcuts};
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
     Move: two fingers, or Space and drag"
} else {
    "Zoom: wheel\nTurn: Shift+wheel, or R and drag\nMove: Space and drag"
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
    /// Which key does what.
    pub keys: Shortcuts,
    /// How hard the pen pressed the last time, if one that knows it was ever here.
    pub pen: Option<f32>,
}

impl Facts {
    pub fn new(
        status: Status,
        show: &Show,
        shelf: Vec<OwnBrush>,
        keys: Shortcuts,
        over_canvas: bool,
    ) -> Self {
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
            keys,
            pen: show.pen,
        }
    }

    /// What helps to understand a button: its key, if it has one, and this.
    fn hint(&self, action: &Action, help: &str) -> String {
        let key = self.keys.key_of(action);
        match (key.as_str(), help) {
            ("", _) => help.to_owned(),
            (_, "") => key,
            _ => format!("{key}. {help}"),
        }
    }
}

/// Nothing appears if there is nothing to say.
fn with_help(response: Response, help: &str) -> Response {
    if help.is_empty() { response } else { response.on_hover_text(help) }
}

pub fn show(
    ui: &mut Ui,
    settings: &mut Settings,
    maker: &mut Maker,
    colors: &mut Colors,
    actions: &mut Vec<Action>,
    facts: &Facts,
) -> (Option<Thumbnail>, Vec<egui::Rect>) {
    let (mut thumbnail, mut over) = (None, Vec::new());
    if settings.alone {
        alone(ui, settings, actions, facts);
    } else {
        over = bars(ui, settings, maker, colors, actions, facts);
        if settings.thumbnail {
            thumbnail = small_window(ui, settings, actions);
        }
    }
    brush_menu(ui, settings, actions, facts);
    if let Some(question) = &facts.status.question {
        ask(ui, question, actions, facts);
    } else if facts.moving {
        ui.set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if facts.over_canvas && !egui::Popup::is_any_open(ui) {
        ui.set_cursor_icon(pointer(settings, facts));
    }
    (thumbnail, over)
}

/// In pixels of the screen: left, top, right and bottom.
pub fn sides(place: egui::Rect, pixels_per_point: f32) -> [f64; 4] {
    [place.left(), place.top(), place.right(), place.bottom()]
        .map(|side| f64::from(side * pixels_per_point))
}

/// The window of the thumbnail. The display draws what is in it, so there is only a hole here.
fn small_window(
    ui: &mut Ui,
    settings: &mut Settings,
    actions: &mut Vec<Action>,
) -> Option<Thumbnail> {
    const USUAL: egui::Vec2 = egui::vec2(240.0, 210.0);
    let free = ui.available_rect_before_wrap();
    let usual = egui::Rect::from_min_size(
        egui::pos2(free.left() + 12.0, free.bottom() - USUAL.y - 12.0),
        USUAL,
    );
    let place = settings.thumbnail_place.map_or(usual, |[left, top, wide, high]| {
        egui::Rect::from_min_size(egui::pos2(left, top), egui::vec2(wide, high))
    });
    let scale = ui.pixels_per_point();
    let window = egui::Window::new("Thumbnail")
        .title_bar(false)
        .frame(egui::Frame::NONE)
        .fade_in(false)
        .fade_out(false)
        .resizable(true)
        .default_rect(place)
        .min_size([170.0, 100.0])
        .max_size(free.size().max(egui::vec2(170.0, 100.0)))
        .constrain_to(free);
    let shown = window.show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let whole = ui.available_rect_before_wrap();
        egui::Frame::new().fill(ui.visuals().panel_fill).inner_margin(4.0).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut settings.thumbnail_gray, "Black and white")
                    .on_hover_text("Only in here. The big one has its own switch.");
                let right = egui::Layout::right_to_left(egui::Align::Center);
                ui.with_layout(right, |ui| {
                    if ui.button("\u{d7}").on_hover_text("Close").clicked() {
                        settings.thumbnail = false;
                    }
                });
            });
        });
        let sense = egui::Sense::click_and_drag();
        let (hole, response) = ui.allocate_exact_size(ui.available_size(), sense);
        let line = ui.visuals().window_stroke;
        ui.painter().rect_stroke(whole, 0.0, line, egui::StrokeKind::Inside);
        // Not all the time while it is held, only when there is something new.
        let news = ui.input(|i| i.pointer.any_pressed() || i.pointer.delta() != egui::Vec2::ZERO);
        if (response.is_pointer_button_down_on() && news) || response.clicked() {
            let place = response.interact_pointer_pos();
            actions
                .extend(place.map(|at| Action::LookAt([at.x, at.y].map(|v| f64::from(v * scale)))));
        }
        hole
    })?;
    let whole = shown.response.rect;
    // Where the hand has put it, not where a panel that opened pushes it for a while.
    let moved = ui.input(|i| i.pointer.any_down() || i.pointer.any_released());
    if moved {
        settings.thumbnail_place = Some([whole.left(), whole.top(), whole.width(), whole.height()]);
    }
    // Its edge can be taken from outside too.
    Some(Thumbnail { whole: sides(whole.expand(4.0), scale), hole: sides(shown.inner?, scale) })
}

/// All brushes at the pointer, after a click with the right button on the drawing.
fn brush_menu(ui: &mut Ui, settings: &mut Settings, actions: &mut Vec<Action>, facts: &Facts) {
    let id = egui::Id::unique("menu of brushes");
    let opens = ui.input(|i| i.pointer.secondary_clicked() && !i.pointer.primary_down())
        && facts.over_canvas
        && !facts.moving
        && facts.status.question.is_none()
        // What is moved must be put down first.
        && !settings.tool.has_end();
    if opens {
        let at = ui.input(|i| i.pointer.interact_pos()).unwrap_or_default();
        ui.data_mut(|data| data.insert_temp(id, at));
        Popup::open_id(ui.ctx(), id);
    }
    let at = ui.data(|data| data.get_temp::<egui::Pos2>(id)).unwrap_or_default();
    let popup = Popup::new(id, ui.ctx().clone(), at, ui.layer_id())
        .open_memory(None)
        .kind(egui::PopupKind::Menu)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    let mut picked = None;
    popup.show(|ui| {
        ui.set_width(4.0 * icons::CELL + 3.0 * 4.0 + 12.0);
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        ui.horizontal(|ui| {
            for (icon, name, on, action) in [
                (Icon::Eraser, "Eraser", settings.brush.erases, Action::Eraser),
                (Icon::Smudge, "Smudge", settings.brush.smudges, Action::Smudge),
            ] {
                let on = on && settings.tool == Tool::Draw;
                let help = facts.hint(&action, "With the brush you had");
                if icons::button(ui, chosen(on), icon, name, &help).clicked() {
                    picked = Some(action);
                }
            }
            ui.strong(name_of_tool(settings, facts));
        });
        ui.horizontal(|ui| {
            size(ui, settings, facts);
            opacity(ui, settings);
        });
        ui.separator();
        ScrollArea::vertical().id_salt("all brushes").max_height(330.0).show(ui, |ui| {
            let brush = settings.brush;
            let draws = settings.tool == Tool::Draw;
            ui.horizontal_wrapped(|ui| {
                for kind in Kind::ALL.into_iter().filter(|kind| *kind != Kind::Own) {
                    let look = chosen(draws && brush.kind == kind);
                    let picture = Brush { kind, ..brush };
                    if icons::brush_cell(ui, look, picture, name_of(kind)).clicked() {
                        picked = Some(Action::Choose(kind));
                    }
                }
            });
            let mut some = |ui: &mut Ui, folder: &str| {
                ui.horizontal_wrapped(|ui| {
                    for own in facts.shelf.iter().filter(|own| own.folder == folder) {
                        let on = draws && brush.kind == Kind::Own && settings.own == own.id;
                        let picture = Brush { kind: Kind::Own, recipe: own.recipe, ..brush };
                        let name = if own.name.trim().is_empty() { "(no name)" } else { &own.name };
                        if icons::brush_cell(ui, chosen(on), picture, name).clicked() {
                            picked = Some(Action::ChooseOwn(own.id));
                        }
                    }
                });
            };
            some(ui, "");
            for folder in shelf::folders(&facts.shelf) {
                ui.label(&folder);
                some(ui, &folder);
            }
        });
        if picked.is_some() {
            ui.close();
        }
    });
    actions.extend(picked);
}

/// The pointer over the drawing. What Drawer draws there itself replaces it.
fn pointer(settings: &Settings, facts: &Facts) -> egui::CursorIcon {
    if settings.hides_pointer() && !facts.picking {
        egui::CursorIcon::None
    } else {
        egui::CursorIcon::Crosshair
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
) -> Vec<egui::Rect> {
    if menus::IN_WINDOW {
        egui::Panel::top("menus").show(ui, |ui| {
            menus::show(ui, facts.status.for_menus(settings.edge), &facts.keys, actions);
        });
    }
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
    docks::show(ui, settings, &mut docks::Inside { maker, colors, actions, facts })
}

fn tools(ui: &mut Ui, settings: &mut Settings, actions: &mut Vec<Action>, facts: &Facts) {
    // So all of them fit into one row on the screen of a small laptop.
    ui.spacing_mut().item_spacing.x = 4.0;
    let brush = settings.brush;
    let draws = settings.tool == Tool::Draw;
    let mut picked = None;
    for kind in Kind::ALL {
        let on = draws && brush.kind == kind && !(brush.erases || brush.smudges);
        let line = "Shift and a click: a straight line from where the last one ended.";
        let help = facts.hint(&Action::Choose(kind), line);
        let picture = Brush { kind, ..brush };
        if icons::brush_button(ui, chosen(on), picture, name_of(kind), &help).clicked() {
            picked = Some(Action::Choose(kind));
        }
    }
    let own = draws && brush.kind == Kind::Own && !(brush.erases || brush.smudges);
    let help = match facts.keys.key_of(&Action::Choose(Kind::Own)) {
        key if key.is_empty() => "Make brushes and choose one.".to_owned(),
        key => format!("Make brushes and choose one. {key} takes the one you had last."),
    };
    let look = chosen(own || settings.maker);
    if icons::button(ui, look, Icon::Brushes, "My brushes", &help).clicked() {
        settings.maker ^= true;
    }
    let help = "Once more to draw again. It erases with the brush you had.";
    let help = facts.hint(&Action::Eraser, help);
    if icons::button(ui, chosen(draws && brush.erases), Icon::Eraser, "Eraser", &help).clicked() {
        picked = Some(Action::Eraser);
    }
    let help = "Pulls paint along like a finger, with the brush you had. Once more to draw again.";
    let help = facts.hint(&Action::Smudge, help);
    if icons::button(ui, chosen(draws && brush.smudges), Icon::Smudge, "Smudge", &help).clicked() {
        picked = Some(Action::Smudge);
    }
    let [r, g, b] = settings.brush.color;
    let swatch = Button::new("").fill(Color32::from_rgb(r, g, b));
    let mut help = "The color. A click opens or closes its panel.".to_owned();
    let before = facts.keys.key_of(&Action::ColorBefore);
    if !before.is_empty() {
        help = format!("{help} {before} goes back to the one before.");
    }
    if ui.add(swatch.min_size(ui.spacing().interact_size)).on_hover_text(help).clicked() {
        settings.colors ^= true;
    }
    let help = format!("The next click takes a color from the drawing. Or hold {ALT} and click.");
    let help = facts.hint(&Action::Pick, &help);
    let look = chosen(settings.picking || facts.picking);
    if icons::button(ui, look, Icon::Pick, "Pick", &help).clicked() {
        picked = Some(Action::Pick);
    }
    ui.separator();
    let selects = |what: &str| format!("{what} Shift adds, {ALT} takes away.");
    for (tool, icon, name, help) in [
        (
            Tool::Fill,
            Icon::Fill,
            "Fill",
            "Fills everything of one color. A selection is a border.".into(),
        ),
        (Tool::Box, Icon::Box, "Box", selects("Selects a rectangle.")),
        (Tool::Ellipse, Icon::Ellipse, "Ellipse", selects("Selects something round.")),
        (Tool::Lasso, Icon::Lasso, "Lasso", selects("Selects what you go around.")),
        (
            Tool::Polygon,
            Icon::Polygon,
            "Polygon",
            selects("Selects what is between corners: click one after the other."),
        ),
        (
            Tool::Paint,
            Icon::Paint,
            "Paint a selection",
            format!("Selects what you paint over. {ALT} takes away."),
        ),
        (Tool::Wand, Icon::Wand, "Wand", selects("Selects everything of one color.")),
        (
            Tool::Move,
            Icon::Move,
            "Move",
            "Moves, scales and turns the layer, or what is selected.".into(),
        ),
    ] {
        let help = facts.hint(&Action::Use(tool), &help);
        if icons::button(ui, chosen(settings.tool == tool), icon, name, &help).clicked() {
            picked = Some(Action::Use(tool));
        }
    }
    if icons::button(ui, chosen(settings.layers), Icon::Layers, "Layers", "").clicked() {
        settings.layers ^= true;
    }
    actions.extend(picked);
}

/// The edge of what is selected. It often needs more than one click.
fn about_edge(ui: &mut Ui, settings: &mut Settings, actions: &mut Vec<Action>, facts: &Facts) {
    if !facts.status.has_selection {
        return;
    }
    ui.separator();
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

fn name_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Ink => "Ink",
        Kind::Soft => "Soft",
        Kind::Textured => "Textured",
        Kind::Pencil => "Pencil",
        Kind::Own => "My brush",
    }
}

/// What is in the hand, in words.
fn name_of_tool(settings: &Settings, facts: &Facts) -> String {
    match settings.tool {
        Tool::Draw if settings.brush.erases => "Eraser".to_owned(),
        Tool::Draw if settings.brush.smudges => "Smudge".to_owned(),
        Tool::Draw => {
            let own = facts.shelf.iter().find(|brush| brush.id == settings.own);
            match own.filter(|own| settings.brush.kind == Kind::Own && !own.name.trim().is_empty())
            {
                Some(own) if own.name.chars().count() > 20 => {
                    own.name.chars().take(19).chain(['\u{2026}']).collect()
                }
                Some(own) => own.name.clone(),
                None => name_of(settings.brush.kind).to_owned(),
            }
        }
        Tool::Adjust => "Brightness and colors".to_owned(),
        Tool::Paint => "Paint a selection".to_owned(),
        tool => format!("{tool:?}"),
    }
}

/// The second row: what can be set for the tool that is used.
fn about_tool(ui: &mut Ui, settings: &mut Settings, actions: &mut Vec<Action>, facts: &Facts) {
    ui.add(Label::new(RichText::new(name_of_tool(settings, facts)).strong()).extend());
    match settings.tool {
        Tool::Draw => about_brush(ui, settings, facts),
        Tool::Fill => {
            about_color(ui, settings);
            opacity(ui, settings);
        }
        Tool::Wand => {
            about_color(ui, settings);
            about_edge(ui, settings, actions, facts);
        }
        Tool::Polygon => {
            ends(ui, actions);
            ui.label("Click the corners. The first one again closes it, Undo takes one back.");
            about_edge(ui, settings, actions, facts);
        }
        Tool::Paint => {
            let size = Slider::new(&mut settings.select_size, SMALLEST_BRUSH..=BIGGEST_BRUSH);
            let size = size.logarithmic(true).suffix(" px").max_decimals(0);
            ui.add(size).on_hover_text(size_help(facts));
            ui.label(format!("Paint to select, {ALT} takes away."));
            about_edge(ui, settings, actions, facts);
        }
        Tool::Box | Tool::Ellipse | Tool::Lasso => {
            ui.label(format!(
                "Drag to select. Shift adds, {ALT} takes away, a click selects nothing."
            ));
            about_edge(ui, settings, actions, facts);
        }
        Tool::Move => {
            ends(ui, actions);
            let help = facts.hint(&Action::Warp, "Bends it: sixteen points can be pulled.");
            if icons::button(ui, chosen(settings.warp), Icon::Warp, "Warp", &help).clicked() {
                actions.push(Action::Warp);
            }
            for (icon, text, help, action) in [
                (
                    Icon::FlipSideways,
                    "Flip sideways",
                    "Left becomes right",
                    Action::Flip([true, false]),
                ),
                (
                    Icon::FlipOver,
                    "Flip upside down",
                    "Top becomes bottom",
                    Action::Flip([false, true]),
                ),
            ] {
                if icons::button(ui, icons::PLAIN, icon, text, help).clicked() {
                    actions.push(action);
                }
            }
            let help = if settings.warp {
                "Pull a point to bend it, drag between them to move, outside to turn."
            } else {
                "Drag inside to move, a handle to scale, outside to turn."
            };
            ui.label(help).on_hover_text(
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
    let help = facts.hint(&Action::Fit, "The whole drawing fits into the window");
    if icons::button(ui, icons::PLAIN, Icon::Fit, "Fit", &help).clicked() {
        actions.push(Action::Fit);
    }
    if with_help(ui.button("100%"), &facts.hint(&Action::FullSize, "")).clicked() {
        actions.push(Action::FullSize);
    }
    let help = "Shows everything as in a mirror, where mistakes are easy to see. The drawing \
                itself stays as it is.";
    let help = facts.hint(&Action::Mirror, help);
    if icons::button(ui, chosen(facts.mirrored), Icon::Mirror, "Mirror", &help).clicked() {
        actions.push(Action::Mirror);
    }
    let help = "Shows the drawing in black and white, to see light and dark. Its colors stay: \
                they are only not seen, and a picked, saved or exported color is the real one.";
    let help = facts.hint(&Action::Gray, help);
    let small = facts.hint(&Action::Thumbnail, "The whole drawing in a small window");
    let look = chosen(settings.thumbnail);
    if icons::button(ui, look, Icon::Thumbnail, "Thumbnail", &small).clicked() {
        actions.push(Action::Thumbnail);
    }
    if icons::button(ui, chosen(settings.gray), Icon::Gray, "Black and white", &help).clicked() {
        actions.push(Action::Gray);
    }
    together(ui, format!("{}   {:.0}\u{b0}", percent(facts.zoom), degrees(facts.angle)))
        .on_hover_text(match facts.keys.key_of(&Action::Alone) {
            key if key.is_empty() => VIEW_HELP.to_owned(),
            key => format!("{VIEW_HELP}\nOnly the drawing, without bars: {key}"),
        });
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
    ui.label("Close gaps");
    let gap = Slider::new(&mut settings.alike.gap, 0..=100).suffix(" px");
    ui.add(gap).on_hover_text("Holes in a line up to this wide are no way out. 0: every hole is.");
    ui.checkbox(&mut settings.alike.all_layers, "Look at all layers")
        .on_hover_text("On: lines on other layers are borders too. Off: only this layer counts.");
}

fn opacity(ui: &mut Ui, settings: &mut Settings) {
    let mut percent_opacity = settings.brush.opacity * 100.0;
    let opacity = DragValue::new(&mut percent_opacity).range(1.0..=100.0).suffix("%");
    let help = if settings.brush.smudges && settings.tool == Tool::Draw {
        "Strength, so how far paint is pulled: drag, or click to type"
    } else {
        "Opacity: drag, or click to type"
    };
    if ui.add(opacity.max_decimals(0)).on_hover_text(help).changed() {
        settings.brush.opacity = percent_opacity / 100.0;
    }
}

fn size(ui: &mut Ui, settings: &mut Settings, facts: &Facts) {
    let size = Slider::new(&mut settings.brush.size, SMALLEST_BRUSH..=BIGGEST_BRUSH);
    ui.add(size.logarithmic(true).suffix(" px").max_decimals(0)).on_hover_text(size_help(facts));
}

fn about_brush(ui: &mut Ui, settings: &mut Settings, facts: &Facts) {
    size(ui, settings, facts);
    opacity(ui, settings);
    menu(ui, Icon::Pressure, "Pressure", |ui| pressure(ui, settings, facts.pen));
    menu(ui, Icon::Crosshair, "Crosshair", |ui| crosshair(ui, &mut settings.crosshair));
}

/// A button that opens something with several things to set, so clicks don't close it.
fn menu(ui: &mut Ui, icon: Icon, name: &str, content: impl FnOnce(&mut Ui)) {
    let button = icons::button(ui, icons::PLAIN, icon, name, "");
    let stays = PopupCloseBehavior::CloseOnClickOutside;
    Popup::menu(&button).close_behavior(stays).show(content);
}

fn size_help(facts: &Facts) -> String {
    let keys = [Action::Smaller, Action::Bigger].map(|action| facts.keys.key_of(&action));
    match keys.each_ref().map(String::as_str) {
        ["", ""] => "Size".to_owned(),
        ["", key] | [key, ""] => format!("Size: {key}"),
        [smaller, bigger] => format!("Size: {smaller} and {bigger}"),
    }
}

/// What is seen at the pointer while a brush is in the hand.
fn crosshair(ui: &mut Ui, crosshair: &mut Crosshair) {
    ui.checkbox(&mut crosshair.ring, "Ring as big as the brush");
    ui.separator();
    ui.label("In the middle");
    ui.set_max_width(290.0);
    ui.horizontal_wrapped(|ui| {
        for (middle, name, help) in [
            (Middle::Cross, "Cross", "The one of the system. It follows the hand quickest."),
            (Middle::OpenCross, "Open cross", "What is right under it can still be seen."),
            (Middle::DottedCross, "Cross and dot", "An open cross with a dot in the middle"),
            (Middle::ThinCross, "Thin cross", "Two lines through the middle"),
            (Middle::Slanted, "X", "The same, slanted"),
            (Middle::Circle, "Circle", "Always as big, whatever the brush is"),
            (Middle::Square, "Square", "Always as big, whatever the brush is"),
            (Middle::Arrow, "Arrow", "Its tip is where you paint"),
            (Middle::Dot, "Dot", "Covers the least"),
            (Middle::Nothing, "Nothing", "Only the ring. If there is none to see, a dot."),
        ] {
            ui.selectable_value(&mut crosshair.middle, middle, name).on_hover_text(help);
        }
    });
    let own = !matches!(crosshair.middle, Middle::Cross | Middle::Nothing);
    let size = Slider::new(&mut crosshair.size, CROSSHAIR_SIZES).max_decimals(0).text("Size");
    ui.add_enabled(own, size);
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
    if ui.button("Keys").on_hover_text("Choose which key does what").clicked() {
        actions.push(Action::Shortcuts);
    }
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
fn ask(ui: &mut Ui, question: &Question, actions: &mut Vec<Action>, facts: &Facts) {
    let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    let mut answer = None;
    Modal::new(egui::Id::unique("question")).show(ui, |ui| {
        let most = ui.ctx().content_rect().width() - 40.0;
        let about = matches!(question, Question::About { .. });
        let keys = matches!(question, Question::Shortcuts);
        ui.set_width(match () {
            () if about => most.min(720.0),
            () if keys => most.min(460.0),
            () => 330.0,
        });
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
            Question::Shortcuts => {
                ui.heading("Which key does what");
                shortcut_list(ui, &facts.keys, actions);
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

fn shortcut_list(ui: &mut Ui, keys: &Shortcuts, actions: &mut Vec<Action>) {
    let say = match keys.waiting {
        _ if !keys.said.is_empty() => &keys.said,
        Some(_) => "Press the new key now, also with Shift or others. Esc leaves it as it was.",
        None => "Click a key to change it. A key that something else has goes over to this one.",
    };
    // Always as high, so nothing below it jumps.
    ui.horizontal(|ui| ui.label(say));
    ui.horizontal(|ui| {
        let all = Button::new("All as at first");
        if ui.add_enabled(!keys.is_usual(), all).clicked() {
            actions.push(Action::UsualKey(None));
        }
    });
    ui.separator();
    let most = (ui.ctx().content_rect().height() - 260.0).clamp(80.0, 460.0);
    let mut index = 0;
    ScrollArea::vertical().auto_shrink([false, true]).max_height(most).show(ui, |ui| {
        for (group, shortcuts) in shortcuts::ALL {
            ui.add_space(6.0);
            ui.strong(*group);
            for shortcut in *shortcuts {
                ui.horizontal(|ui| {
                    let size = egui::vec2(210.0, ui.spacing().interact_size.y);
                    let left = egui::Layout::left_to_right(egui::Align::Center);
                    ui.allocate_ui_with_layout(size, left, |ui| {
                        ui.set_min_width(size.x);
                        ui.label(shortcut.name);
                    });
                    let waits = keys.waiting == Some(index);
                    let key = keys.key(index);
                    let text = match key.as_str() {
                        _ if waits => "Press a key",
                        "" => "none",
                        key => key,
                    };
                    let button = Button::new(text).selected(waits).min_size([130.0, 0.0].into());
                    if ui.add(button).clicked() {
                        actions.push(Action::WaitForKey((!waits).then_some(index)));
                    }
                    if !key.is_empty() && ui.button("\u{d7}").on_hover_text("No key").clicked() {
                        actions.push(Action::NoKey(index));
                    }
                    let back = "The key that it had at first";
                    if keys.is_changed(index) && ui.button("Undo").on_hover_text(back).clicked() {
                        actions.push(Action::UsualKey(Some(index)));
                    }
                });
                index += 1;
            }
        }
    });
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
    use crate::colors;
    use crate::shared::{Note, RECENT};
    use crate::shared::{Picker, Sliders};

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
        keys: Shortcuts,
        actions: Vec<Action>,
        thumbnail: Option<Thumbnail>,
        /// The panels over the drawing.
        over: Vec<egui::Rect>,
        question: Option<Question>,
        layers: Vec<LayerInfo>,
        note: Option<Note>,
        width: f32,
        height: f32,
        time: f64,
        /// Where the square and the bar with the hues are.
        meshes: Vec<egui::Rect>,
        over_canvas: bool,
    }

    impl Bar {
        fn new() -> Self {
            Self {
                context: egui::Context::default(),
                settings: Settings::default(),
                maker: Maker::default(),
                colors: Colors::default(),
                shelf: Vec::new(),
                keys: Shortcuts::default(),
                actions: Vec::new(),
                thumbnail: None,
                over: Vec::new(),
                question: None,
                layers: [(1, "Paint"), (2, "Lines"), (3, "Light")]
                    .map(|(id, name)| LayerInfo::new(id, name.to_owned()))
                    .to_vec(),
                note: None,
                width: 1280.0,
                height: 800.0,
                time: 0.0,
                meshes: Vec::new(),
                over_canvas: false,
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
            let over = self.over_canvas;
            let facts = Facts::new(status, &shown, self.shelf.clone(), self.keys.clone(), over);
            let mut actions = Vec::new();
            let (mut thumbnail, mut over) = (None, Vec::new());
            let output = self.context.run_ui(input, |ui| {
                actions.clear();
                let Self { settings, maker, colors, .. } = self;
                (thumbnail, over) = show(ui, settings, maker, colors, &mut actions, &facts);
            });
            (self.thumbnail, self.over) = (thumbnail, over);
            self.actions.extend(actions);
            // Buttons with a picture come first.
            let mut texts: Vec<_> =
                self.context.data_mut(|data| data.remove_temp(egui::Id::NULL)).unwrap_or_default();
            self.meshes.clear();
            for shape in output.shapes {
                texts_in(&shape.shape, &mut texts);
                if let egui::Shape::Mesh(mesh) = &shape.shape {
                    // The lines on the buttons of brushes are smaller.
                    let place = mesh.calc_bounds();
                    self.meshes.extend((place.width() > 100.0).then_some(place));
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
        for (menu, text) in
            [("File", "New"), ("File", "Open"), ("File", "Save"), ("File", "Export")]
                .into_iter()
                .chain([("Edit", "Undo"), ("Edit", "Redo")])
        {
            bar.click(menu);
            bar.click(text);
        }
        // An entry that is off leaves the menu open.
        bar.click("Edit");
        for text in ["Fit", "100%", "Mirror", "Thumbnail", "Black and white", "About"] {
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
            Action::Mirror,
            Action::Thumbnail,
            Action::Gray,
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
        bar.settings.picker = Picker::Box;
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
        bar.drag(&[at(square, 0.05, -0.1)]);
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
    fn a_color_can_be_chosen_with_the_wheel() {
        let mut bar = Bar::new();
        let near = |color: [u8; 3], wanted: [u8; 3]| {
            assert!((0..3).all(|i| color[i].abs_diff(wanted[i]) <= 6), "{color:?} {wanted:?}");
        };
        for (name, right) in [("Color wheel", 0.0), ("Color triangle", 0.35)] {
            bar.click(name);
            bar.settings.brush.color = [200, 30, 40];
            bar.rest();
            let ring = bar.meshes[0];
            let at = |x: f32, y: f32| ring.center() + egui::vec2(x, y) * ring.width() / 2.0;
            // Around the ring to a third, through the middle, and it stays the hue.
            bar.drag(&[at(0.9, 0.0), at(0.1, 0.1), at(-0.45, 0.78)]);
            near(bar.settings.brush.color, [30, 200, 35]);
            // From inside, far out over the ring, only the rest changes.
            bar.drag(&[at(0.0, 0.0), at(5.0 - right, right - 5.0)]);
            let [r, g, b] = bar.settings.brush.color;
            assert!(g > 250 && r.abs_diff(b) <= 8, "{name}: {r} {g} {b}");
        }
        bar.click("Color box");
        assert_eq!(bar.settings.picker, Picker::Box);
        // Sliders for both kinds of numbers.
        bar.click("Color sliders");
        bar.settings.brush.color = [200, 100, 50];
        bar.rest();
        let red = |bar: &Bar| bar.meshes[2];
        bar.click("RGB");
        bar.rest();
        let place = red(&bar);
        bar.drag(&[place.center(), place.left_center()]);
        assert_eq!(bar.settings.brush.color, [0, 100, 50]);
        bar.click("HSV");
        bar.rest();
        let light = bar.meshes[4];
        bar.drag(&[light.center(), light.right_center() + egui::vec2(9.0, 0.0)]);
        near(bar.settings.brush.color, [0, 255, 128]);
        bar.click("Color sliders");
        // Mixes: from the color of now to white.
        bar.click("Mix colors");
        bar.rest();
        let mix = bar.meshes[2];
        let before = bar.settings.brush.color;
        bar.drag(&[mix.center(), mix.right_center() + egui::vec2(9.0, 0.0)]);
        assert_eq!(bar.settings.brush.color, [255; 3]);
        bar.drag(&[mix.center(), mix.left_center() - egui::vec2(2.0, 0.0)]);
        assert_eq!(bar.settings.brush.color, before);
    }

    /// Where the name of a panel stands. A button with a picture can have the same one.
    fn title(bar: &mut Bar, name: &str) -> egui::Pos2 {
        let texts = bar.rest();
        texts.iter().rfind(|(text, _)| text == name).unwrap().1.center()
    }

    #[test]
    fn panels_can_be_moved_and_made_bigger_and_closed() {
        use docks::{Dock, Panel, USUAL_SPOTS, USUAL_WIDTHS};
        let mut bar = Bar::new();
        bar.rest();
        assert!(bar.over.is_empty());
        for panel in Panel::ALL {
            panel.open(&mut bar.settings, true);
            let begin = title(&mut bar, panel.name());
            let spot = |bar: &Bar| bar.settings.spots[panel as usize];
            // Out over the drawing. It stays under the hand, and there for good.
            let to = egui::pos2(500.0, 200.0);
            bar.drag(&[begin, begin + egui::vec2(-9.0, 9.0), egui::pos2(600.0, 300.0), to]);
            assert_eq!(spot(&bar).dock, Dock::Free, "{panel:?}");
            assert!((title(&mut bar, panel.name()) - to).length() < 12.0, "{panel:?}");
            let [there] = bar.over[..] else { panic!("{:?}", bar.over) };
            assert!(there.contains(to));
            bar.rest();
            assert_eq!(bar.over, [there]);

            // Bigger by its corner, and never bigger than the window or too small.
            let corner = there.max - egui::vec2(6.0, 6.0);
            bar.drag(&[corner, corner + egui::vec2(30.0, 40.0)]);
            let grown = bar.over[0].size() - there.size();
            assert!((grown - egui::vec2(30.0, 40.0)).length() < 2.0, "{grown:?}");
            assert_eq!(bar.over[0].min, there.min);
            let corner = bar.over[0].max - egui::vec2(6.0, 6.0);
            bar.drag(&[corner, corner + egui::vec2(3000.0, 3000.0)]);
            // It is returned with an edge of two points.
            assert!(bar.over[0].right() <= 1282.0 && bar.over[0].bottom() <= 802.0);
            let corner = bar.over[0].max - egui::vec2(6.0, 6.0);
            bar.drag(&[corner, bar.over[0].min]);
            assert!(bar.over[0].width() > 200.0 && bar.over[0].height() > 100.0);

            // To the left side, where its width can be changed, and stays.
            let begin = title(&mut bar, panel.name());
            bar.drag(&[begin, egui::pos2(300.0, 300.0), egui::pos2(10.0, 300.0)]);
            assert_eq!(spot(&bar).dock, Dock::Left);
            assert!(bar.over.is_empty() && title(&mut bar, panel.name()).x < 200.0);
            let width = if panel == Panel::Brushes { 2 } else { 0 };
            let edge = bar.settings.widths[width] - 2.0;
            bar.drag(&[egui::pos2(edge, 500.0), egui::pos2(edge + 60.0, 500.0)]);
            let wide = bar.settings.widths[width];
            assert!((wide - edge - 60.0).abs() < 4.0, "{panel:?} {wide}");
            bar.rest();
            assert_eq!(bar.settings.widths[width], wide);

            // Closed and brought back it is at the same place.
            bar.click(&format!("Close {}", panel.name()));
            assert!(!panel.is_open(&bar.settings));
            panel.open(&mut bar.settings, true);
            assert!(title(&mut bar, panel.name()).x < 200.0);
            // And back by hand.
            let begin = title(&mut bar, panel.name());
            let right = bar.width - 5.0;
            bar.drag(&[begin, egui::pos2(500.0, 300.0), egui::pos2(right, 300.0)]);
            assert_eq!(spot(&bar).dock, Dock::Right);
            panel.open(&mut bar.settings, false);
        }
        bar.click("Panels");
        bar.click("All panels to their usual places");
        assert_eq!(bar.actions.pop(), Some(Action::UsualPanels));
        let mut bar = Bar::new();
        assert_eq!((bar.settings.spots, bar.settings.widths), (USUAL_SPOTS, USUAL_WIDTHS));
        // What is inside works there too.
        let begin = title(&mut bar, "Layers");
        bar.drag(&[begin, egui::pos2(500.0, 200.0), egui::pos2(400.0, 200.0)]);
        bar.click("Paint");
        assert_eq!(bar.actions.pop(), Some(Action::Activate(1)));
        // In a window that became small it is still inside.
        (bar.width, bar.height) = (700.0, 420.0);
        bar.rest();
        assert!(bar.over[0].right() <= 702.0 && bar.over[0].bottom() <= 422.0, "{:?}", bar.over);
    }

    #[test]
    fn in_a_low_window_the_layers_can_still_be_reached() {
        for height in [400.0, 480.0, 560.0, 640.0] {
            let mut bar = Bar { height, ..Bar::new() };
            bar.settings.color_sliders = Sliders::Rgb;
            bar.settings.color_mixes = true;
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
            assert!(has("Done") && has("Cancel") && !has("File") && !has("Layers"), "{texts:?}");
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
        assert!(place("Layers").top() < place("Pick").bottom());
        assert!(place("Fit").top() > place("Pick").bottom());
    }

    #[test]
    fn short_words_are_never_torn() {
        for width in (640..=1920).step_by(8) {
            let mut bar = Bar { width: width as f32, ..Bar::new() };
            for tool in [Tool::Draw, Tool::Fill, Tool::Box, Tool::Move, Tool::Adjust, Tool::Crop] {
                bar.settings.tool = tool;
                for (text, place) in bar.rest() {
                    let torn = text.len() < 30 && place.height() > 23.0;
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
        bar.click("Fit");
        bar.click("Keep drawing to measure");
        assert!(bar.settings.speed_pressure && bar.settings.keep_drawing);
    }

    #[test]
    fn a_right_click_on_the_drawing_shows_all_brushes() {
        let mut bar = Bar::new();
        let own = |id, name: &str, folder: &str| OwnBrush {
            id,
            folder: folder.to_owned(),
            ..OwnBrush::new(&[], name.to_owned(), brush::Recipe::NEW, 20.0, 1.0)
        };
        bar.shelf = vec![own(7, "Grass", ""), own(8, "Bark", "Trees")];
        let click = |bar: &mut Bar, pos: egui::Pos2| {
            bar.frame(vec![egui::Event::PointerMoved(pos)]);
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            // A quick click arrives in one piece.
            if pos.x < 700.0 {
                bar.frame(vec![button(true), button(false)]);
            } else {
                bar.frame(vec![button(true)]);
                bar.frame(vec![button(false)]);
            }
            bar.rest()
        };
        let has = |texts: &[(String, egui::Rect)], name: &str| texts.iter().any(|(t, _)| t == name);
        // On the panels it does nothing.
        assert!(!has(&click(&mut bar, egui::pos2(600.0, 400.0)), "Bark"));
        bar.over_canvas = true;
        for (name, wanted) in [("Bark", Action::ChooseOwn(8)), ("Grass", Action::ChooseOwn(7))] {
            // Also in a corner, where it has to move to fit.
            for at in [egui::pos2(600.0, 400.0), egui::pos2(1000.0, 760.0)] {
                let texts = click(&mut bar, at);
                let place = &texts.iter().find(|(text, _)| text == name).expect("a brush").1;
                assert!(egui::Rect::everything_above(800.0).contains_rect(*place));
                bar.click(name);
                assert_eq!(bar.actions.pop(), Some(wanted.clone()));
                assert!(!has(&bar.rest(), "Trees"));
            }
        }
        // While something is moved, that comes first.
        bar.settings.tool = Tool::Move;
        assert!(!has(&click(&mut bar, egui::pos2(600.0, 400.0)), "Bark"));
    }

    #[test]
    fn the_crosshair_can_be_chosen() {
        let mut bar = Bar::new();
        let facts = |picking| {
            let show = Show { picking, ..Default::default() };
            Facts::new(Status::default(), &show, Vec::new(), Shortcuts::default(), true)
        };
        assert_eq!(pointer(&bar.settings, &facts(false)), egui::CursorIcon::Crosshair);
        bar.click("Crosshair");
        bar.click("Ring as big as the brush");
        for (text, middle) in [
            ("Open cross", Middle::OpenCross),
            ("Cross and dot", Middle::DottedCross),
            ("Thin cross", Middle::ThinCross),
            ("X", Middle::Slanted),
            ("Circle", Middle::Circle),
            ("Square", Middle::Square),
            ("Arrow", Middle::Arrow),
            ("Dot", Middle::Dot),
            ("Nothing", Middle::Nothing),
        ] {
            // The menu stays open, so they can be tried one after the other.
            bar.click(text);
            assert_eq!(bar.settings.crosshair, Crosshair { ring: false, middle, size: 16.0 });
            assert_eq!(pointer(&bar.settings, &facts(false)), egui::CursorIcon::None);
            // To take a color, or with another tool, it is there again.
            assert_eq!(pointer(&bar.settings, &facts(true)), egui::CursorIcon::Crosshair);
            let filling = Settings { tool: Tool::Fill, ..bar.settings };
            assert_eq!(pointer(&filling, &facts(false)), egui::CursorIcon::Crosshair);
        }
        bar.click("Cross");
        assert_eq!(bar.settings.crosshair.middle, Middle::Cross);
    }

    #[test]
    fn a_brush_can_be_made() {
        let mut bar = Bar::new();
        bar.click("My brushes");
        bar.click("Brush from a picture");
        assert_eq!(bar.actions.pop(), Some(Action::BrushFromPicture));
        bar.click("New brush");
        assert_eq!(bar.actions, [Action::NewBrush]);
        let recipe = bar.settings.brush.recipe;
        bar.shelf.push(OwnBrush {
            id: 9,
            name: "Leaf".into(),
            folder: String::new(),
            recipe,
            size: 20.0,
            opacity: 1.0,
        });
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
        bar.click("Close My brushes");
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
        bar.click("Close My brushes");
        assert!(!bar.settings.maker);
    }

    #[test]
    fn brushes_can_be_sorted_into_folders() {
        let mut bar = Bar::new();
        bar.settings.maker = true;
        let recipe = bar.settings.brush.recipe;
        for (id, name, folder) in
            [(1, "Fur", "Animals"), (2, "Leaf", ""), (3, "Scales", "Animals"), (4, "Skin", "")]
        {
            let (name, folder) = (name.to_owned(), folder.to_owned());
            bar.shelf.push(OwnBrush { id, name, folder, recipe, size: 20.0, opacity: 1.0 });
        }
        let sees = |bar: &mut Bar, name: &str| bar.rest().iter().any(|(text, _)| text == name);
        // As the studio does it.
        let obey = |bar: &mut Bar| {
            for action in std::mem::take(&mut bar.actions) {
                match action {
                    Action::ChooseOwn(id) => {
                        let own = bar.shelf.iter().find(|own| own.id == id).unwrap();
                        bar.settings.choose_own(own);
                    }
                    Action::PutBrush(id, folder) => {
                        bar.shelf.iter_mut().find(|own| own.id == id).unwrap().folder = folder;
                    }
                    Action::RenameFolder(old, new) => {
                        crate::shelf::rename_folder(&mut bar.shelf, &old, &new);
                    }
                    other => panic!("{other:?}"),
                }
            }
        };
        let folders = |bar: &Bar| -> Vec<String> {
            bar.shelf.iter().map(|brush| brush.folder.clone()).collect()
        };
        // A folder is closed until somebody opens it.
        assert!(sees(&mut bar, "Animals (2)") && sees(&mut bar, "Leaf"));
        assert!(!sees(&mut bar, "Fur"));
        bar.click("Animals (2)");
        assert!(sees(&mut bar, "Fur") && sees(&mut bar, "Scales"));

        // A new folder gets its name at once, and shows what is in it.
        bar.click("Leaf");
        obey(&mut bar);
        bar.click("No folder");
        bar.click("New folder");
        obey(&mut bar);
        assert_eq!(folders(&bar), ["Animals", "Folder 1", "Animals", ""]);
        assert!(sees(&mut bar, "Folder 1 (1)") && sees(&mut bar, "Leaf"));
        bar.frame(vec![egui::Event::Text("Trees".into())]);
        bar.frame(vec![key(Key::Enter)]);
        bar.rest();
        obey(&mut bar);
        assert_eq!(folders(&bar), ["Animals", "Trees", "Animals", ""]);
        assert!(sees(&mut bar, "Trees (1)"));

        // Escape leaves the name, and choosing another brush keeps what was written.
        bar.click("Rename");
        bar.frame(vec![egui::Event::Text("Wood".into())]);
        bar.frame(vec![key(Key::Escape)]);
        bar.rest();
        assert!(bar.actions.is_empty(), "{:?}", bar.actions);
        bar.click("Rename");
        bar.frame(vec![egui::Event::Text("Wood".into())]);
        bar.click("Skin");
        obey(&mut bar);
        bar.rest();
        obey(&mut bar);
        assert_eq!(folders(&bar), ["Animals", "Wood", "Animals", ""]);

        // Into one that is there already, which opens for it, and out again.
        bar.click("Animals (2)");
        // It closes softly.
        bar.rest();
        assert!(!sees(&mut bar, "Fur"));
        bar.click("No folder");
        bar.click("Animals");
        obey(&mut bar);
        assert_eq!(folders(&bar), ["Animals", "Wood", "Animals", "Animals"]);
        assert!(sees(&mut bar, "Animals (3)") && sees(&mut bar, "Skin"));
        bar.click("Take apart");
        obey(&mut bar);
        assert_eq!(folders(&bar), ["", "Wood", "", ""]);
        assert!(!sees(&mut bar, "Animals (3)") && sees(&mut bar, "Fur"));
    }

    fn key(key: Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn the_thumbnail_can_be_moved_and_used() {
        let mut bar = Bar::new();
        assert_eq!(bar.thumbnail, None);
        bar.settings.thumbnail = true;
        bar.rest();
        let first = bar.thumbnail.unwrap();
        let [left, top, right, bottom] = first.hole;
        assert!(right - left > 200.0 && bottom - top > 140.0, "{first:?}");
        assert_eq!(bar.settings.thumbnail_place, None);

        // A click in it goes there, and so does the hand while it stays down.
        let at = |x: f64, y: f64| egui::pos2(x as f32, y as f32);
        let [x, y] = [(left + right) / 2.0, (top + bottom) / 2.0];
        bar.drag(&[at(x, y), at(x + 30.0, y)]);
        assert_eq!(bar.actions, [Action::LookAt([x, y]), Action::LookAt([x + 30.0, y])]);
        bar.actions.clear();
        assert_eq!(bar.thumbnail, Some(first));

        // It is moved by its upper edge, but not out of the space between the panels.
        let handle = at(right - 60.0, top - 10.0);
        bar.drag(&[handle, handle + egui::vec2(100.0, -80.0), handle + egui::vec2(200.0, -150.0)]);
        let there = bar.thumbnail.unwrap().hole;
        assert!((there[0] - left - 200.0).abs() < 2.0, "{there:?}");
        assert!((there[1] - top + 150.0).abs() < 2.0, "{there:?}");
        assert!((there[2] - there[0] - right + left).abs() < 1.0, "{there:?}");
        assert!(bar.actions.is_empty());
        let corner = at(there[2] - 1.0, there[3] - 1.0);
        let to = [corner + egui::vec2(40.0, 30.0), corner + egui::vec2(80.0, 60.0)];
        bar.drag(&[corner, to[0], to[1]]);
        let bigger = bar.thumbnail.unwrap().hole;
        assert!((bigger[2] - there[2] - 80.0).abs() < 3.0, "{bigger:?}");
        assert!((bigger[3] - there[3] - 60.0).abs() < 3.0, "{bigger:?}");
        // The next time it is there again.
        let mut next = Bar { settings: bar.settings, ..Bar::new() };
        next.rest();
        let again = next.thumbnail.unwrap().hole;
        assert!((0..4).all(|i| (again[i] - bigger[i]).abs() < 2.0), "{again:?} {bigger:?}");
        // Also in a window that is too small for that.
        let mut small = Bar { width: 640.0, height: 420.0, settings: bar.settings, ..Bar::new() };
        small.rest();
        let whole = small.thumbnail.unwrap().whole;
        assert!(whole[2] <= 645.0 && whole[3] <= 425.0 && whole[0] >= -4.0, "{whole:?}");

        bar.settings.gray = false;
        let texts = bar.rest();
        let switch = texts.iter().rfind(|(text, _)| text == "Black and white").unwrap().1.center();
        bar.drag(&[switch]);
        assert!(bar.settings.thumbnail_gray && !bar.settings.gray);
        bar.click("\u{d7}");
        assert!(!bar.settings.thumbnail && bar.thumbnail.is_none());
    }

    #[test]
    fn keys_can_be_chosen() {
        let mut bar = Bar::new();
        bar.click("Keys");
        assert_eq!(bar.actions.pop(), Some(Action::Shortcuts));
        let place = |action: &Action| shortcuts::all().position(|s| s.action == *action).unwrap();
        let pencil = place(&Action::Choose(Kind::Pencil));
        bar.question = Some(Question::Shortcuts);
        // The first ones are seen without scrolling.
        bar.click("4");
        assert_eq!(bar.actions.pop(), Some(Action::WaitForKey(Some(pencil))));
        bar.keys.waiting = Some(pencil);
        bar.click("Press a key");
        assert_eq!(bar.actions.pop(), Some(Action::WaitForKey(None)));
        let p = winit::keyboard::Key::Character("p".into());
        bar.keys.hear(&p, winit::keyboard::ModifiersState::empty());
        assert!(bar.rest().iter().any(|(text, _)| text == "P"));
        bar.click("All as at first");
        assert_eq!(bar.actions.pop(), Some(Action::UsualKey(None)));
        // The one of the bar comes first in the list, but the question lies over it.
        let texts = bar.rest();
        let undo = texts.iter().rfind(|(text, _)| text == "Undo").unwrap().1.center();
        for event in [egui::Event::PointerMoved(undo), button(undo, true), button(undo, false)] {
            bar.frame(vec![event]);
            bar.rest();
        }
        assert_eq!(bar.actions.pop(), Some(Action::UsualKey(Some(pencil))));
        // Also on a small screen everything can be reached.
        for (width, height) in [(640.0, 400.0), (1280.0, 800.0)] {
            (bar.width, bar.height) = (width, height);
            for (text, place) in bar.rest().iter().filter(|(text, _)| text == "Close") {
                assert!(place.right() < width && place.bottom() < height, "{text}: {place:?}");
            }
        }
        bar.click("Close");
        assert_eq!(bar.actions.pop(), Some(Action::Answer(Answer::Cancel)));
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
        for text in ["Ink", "Soft", "Textured", "Pencil", "Eraser", "Smudge", "Pick"] {
            bar.click(text);
        }
        let mut wanted: Vec<_> = Kind::ALL.into_iter().map(Action::Choose).collect();
        wanted.extend([Action::Eraser, Action::Smudge, Action::Pick]);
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
            bar.click("Edit");
            bar.click(text);
            assert_eq!(bar.actions.pop(), Some(action));
            assert!(!bar.rest().iter().any(|(there, _)| there == text), "{text} closes the menu");
        }
        // The edge often needs more than one click.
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
            ("New layer", None),
            ("Copy layer", Some(Edit::CopyLayer)),
            ("Remove layer", Some(Edit::DeleteLayer)),
            ("Layer up", Some(Edit::MoveLayer(2, 2))),
            ("Layer down", Some(Edit::MoveLayer(2, 0))),
            ("Merge down", Some(Edit::MergeDown)),
            ("Lock", Some(Edit::Lock(2, true))),
            ("Clip", Some(Edit::Clip(2, true))),
        ] {
            bar.click(text);
            let wanted = edit.map_or(Action::Edit(Edit::NewLayer), Action::Edit);
            assert_eq!(bar.actions.pop(), Some(wanted));
        }
        bar.click("Paint");
        assert_eq!(bar.actions.pop(), Some(Action::Activate(1)));
        bar.click("Normal");
        bar.click("Multiply (shadow)");
        assert_eq!(bar.actions.pop(), Some(Action::Edit(Edit::Blend(2, Blend::Multiply))));
        bar.click("In no folder");
        bar.click("In a new folder");
        assert_eq!(bar.actions.pop(), Some(Action::Edit(Edit::NewFolder(2))));
        assert!(bar.actions.is_empty());
        bar.click("Layers");
        assert!(!bar.settings.layers);
    }

    #[test]
    fn several_layers_can_be_chosen() {
        let mut bar = Bar::new();
        let hold = |bar: &mut Bar, modifiers| {
            bar.frame(vec![egui::Event::ModifiersChanged(modifiers)]);
        };
        for held in [egui::Modifiers::COMMAND, egui::Modifiers::SHIFT] {
            hold(&mut bar, held);
            bar.click("Paint");
            let Some(Action::Together(mut ids)) = bar.actions.pop() else { panic!("{held:?}") };
            ids.sort_unstable();
            assert_eq!(ids, [1, 2]);
        }
        hold(&mut bar, egui::Modifiers::NONE);
        bar.click("Paint");
        assert_eq!(bar.actions.pop(), Some(Action::Activate(1)));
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
