//! The panel where the user makes brushes.

use std::sync::OnceLock;

use brush::{Brush, Grain, Kind, Recipe, Shape, Stroke, Tip};
use canvas::{Around, Document, pixel_parts};
use egui::{
    Color32, ColorImage, Pos2, Rect, Sense, Slider, TextureHandle, TextureOptions, Ui, vec2,
};
use input::StrokePoint;

use crate::icons;
use crate::shared::Settings;
use crate::shelf::{self, OwnBrush};
use crate::studio::Action;

const WIDE: f32 = 256.0;
const PREVIEW: [f32; 2] = [WIDE, 84.0];

/// What the panel has to know from one picture to the next.
#[derive(Default)]
pub struct Maker {
    /// The name that is being written, and of which brush.
    name: (u64, String),
    preview: Option<(Recipe, [u32; 2], TextureHandle)>,
    pad: Option<Pad>,
    /// This one is deleted with the next click.
    sure: Option<u64>,
    /// A folder that gets another name.
    renaming: Option<Renaming>,
    /// Something was put into this folder, so it opens.
    opens: Option<String>,
}

struct Renaming {
    /// The brush that is chosen meanwhile.
    id: u64,
    old: String,
    new: String,
    /// The field has not been there yet.
    begins: bool,
}

impl Renaming {
    fn new(id: u64, folder: String) -> Self {
        Self { id, new: folder.clone(), old: folder, begins: true }
    }
}

impl Maker {
    /// The panel is closed. The next time, deleting begins with the question again.
    pub fn close(&mut self, actions: &mut Vec<Action>) {
        self.sure = None;
        self.end_renaming(actions);
    }

    /// What was written becomes the name of the folder.
    fn end_renaming(&mut self, actions: &mut Vec<Action>) {
        if let Some(Renaming { old, new, .. }) = self.renaming.take()
            && !new.trim().is_empty()
            && new.trim() != old
        {
            actions.push(Action::RenameFolder(old, new));
        }
    }
}

/// Where the user draws a tip.
struct Pad {
    id: u64,
    pixels: Vec<u8>,
    /// Where the hand was, while it draws.
    last: Option<Pos2>,
    picture: TextureHandle,
    pen: f32,
    erases: bool,
}

pub fn show(
    ui: &mut Ui,
    settings: &mut Settings,
    maker: &mut Maker,
    actions: &mut Vec<Action>,
    shelf: &[OwnBrush],
) {
    ui.set_width(WIDE);
    ui.horizontal(|ui| {
        if ui.button("New brush").clicked() {
            actions.push(Action::NewBrush);
        }
        let help = "Choose any picture as a brush. What is dark in it paints, in the color that \
                    you have. If it is see-through around the shape, or dark around it, only the \
                    shape paints.";
        if ui.button("Brush from a picture").on_hover_text(help).clicked() {
            actions.push(Action::BrushFromPicture);
        }
    });
    ui.separator();
    let own = (settings.brush.kind == Kind::Own).then_some(settings.own);
    egui::ScrollArea::vertical().id_salt("shelf").max_height(180.0).show(ui, |ui| {
        ui.set_width(WIDE);
        let mut some = |ui: &mut Ui, folder: &str| {
            for brush in shelf.iter().filter(|brush| brush.folder == folder) {
                let name = if brush.name.trim().is_empty() { "(no name)" } else { &brush.name };
                let picture =
                    Brush { kind: Kind::Own, recipe: brush.recipe, ..Brush::ink(1.0, [0; 3]) };
                let row = ui.horizontal(|ui| {
                    let look = icons::chosen(own == Some(brush.id));
                    let picture = icons::brush_button(ui, look, picture, name, "");
                    picture.clicked() | ui.selectable_label(look.chosen, name).clicked()
                });
                if row.inner {
                    actions.push(Action::ChooseOwn(brush.id));
                }
            }
        };
        for folder in shelf::folders(shelf) {
            let inside = || shelf.iter().filter(|brush| brush.folder == folder);
            let opens = maker.opens.take_if(|opens| *opens == folder).map(|_| true);
            egui::CollapsingHeader::new(format!("{folder} ({})", inside().count()))
                .id_salt(("folder", &folder))
                .default_open(inside().any(|brush| own == Some(brush.id)))
                .open(opens)
                .show(ui, |ui| some(ui, &folder));
        }
        some(ui, "");
    });
    if maker.renaming.as_ref().is_some_and(|renaming| own != Some(renaming.id)) {
        maker.end_renaming(actions);
    }
    let Some(brush) = shelf.iter().find(|brush| own == Some(brush.id)) else {
        ui.label(if shelf.is_empty() { "You have none yet." } else { "Choose one to change it." });
        return;
    };
    ui.separator();
    if maker.name.0 != brush.id {
        maker.name = (brush.id, brush.name.clone());
        maker.sure = None;
    }
    let name = egui::TextEdit::singleline(&mut maker.name.1).hint_text("Name").char_limit(60);
    if ui.add(name.desired_width(WIDE - 8.0)).changed() {
        actions.push(Action::NameBrush(brush.id, maker.name.1.clone()));
    }
    ui.horizontal(|ui| {
        if ui.button("Make a copy").clicked() {
            actions.push(Action::CopyBrush);
        }
        let sure = maker.sure == Some(brush.id);
        let delete = ui.button(if sure { "Really delete it" } else { "Delete" });
        // The second click of a double click was not meant for the question.
        if delete.clicked() && !(sure && (delete.double_clicked() || delete.triple_clicked())) {
            maker.sure = (!sure).then_some(brush.id);
            if sure {
                actions.push(Action::DeleteBrush(brush.id));
            }
        }
        if sure && ui.button("Keep it").clicked() {
            maker.sure = None;
        }
    });
    folder(ui, maker, actions, shelf, brush);
    preview(ui, maker, settings.brush);
    egui::ScrollArea::vertical().id_salt("recipe").show(ui, |ui| {
        ui.set_width(WIDE);
        recipe(ui, &mut settings.brush.recipe, &mut maker.pad, brush.id);
    });
}

/// Where the brush lies.
fn folder(
    ui: &mut Ui,
    maker: &mut Maker,
    actions: &mut Vec<Action>,
    shelf: &[OwnBrush],
    brush: &OwnBrush,
) {
    ui.horizontal(|ui| {
        let none = "No folder";
        let now = if brush.folder.is_empty() { none } else { &brush.folder };
        let mut goes = None;
        egui::ComboBox::from_id_salt("folder").width(100.0).truncate().selected_text(now).show_ui(
            ui,
            |ui| {
                for name in std::iter::once(String::new()).chain(shelf::folders(shelf)) {
                    let text = if name.is_empty() { none } else { &name };
                    if ui.selectable_label(name == brush.folder, text).clicked() {
                        goes = Some(name);
                    }
                }
                ui.separator();
                if ui.button("New folder").clicked() {
                    let name = shelf::free_folder(shelf);
                    maker.renaming = Some(Renaming::new(brush.id, name.clone()));
                    goes = Some(name);
                }
            },
        );
        if let Some(name) = goes.filter(|name| *name != brush.folder) {
            maker.opens = Some(name.clone());
            actions.push(Action::PutBrush(brush.id, name));
        }
        if !brush.folder.is_empty() {
            if ui.button("Rename").on_hover_text("Another name for the folder").clicked() {
                maker.renaming = Some(Renaming::new(brush.id, brush.folder.clone()));
            }
            let help = "The folder goes, its brushes stay";
            if ui.button("Take apart").on_hover_text(help).clicked() {
                maker.renaming = None;
                actions.push(Action::RenameFolder(brush.folder.clone(), String::new()));
            }
        }
    });
    let Some(renaming) = &mut maker.renaming else { return };
    let field = egui::TextEdit::singleline(&mut renaming.new).hint_text("Name of the folder");
    let mut field = field.char_limit(60).desired_width(WIDE - 8.0).show(ui);
    if std::mem::take(&mut renaming.begins) {
        // The first letter replaces the old name.
        field.response.request_focus();
        let all = egui::text::CCursorRange::select_all_str(&renaming.new);
        field.state.cursor.set_char_range(Some(all));
        field.state.store(ui.ctx(), field.response.id);
    } else if field.response.lost_focus() {
        if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            maker.renaming = None;
        } else {
            maker.end_renaming(actions);
        }
    }
}

fn recipe(ui: &mut Ui, recipe: &mut Recipe, pad: &mut Option<Pad>, id: u64) {
    ui.horizontal(|ui| {
        ui.label("Tip");
        let drawn = matches!(recipe.shape, Shape::Drawn(_));
        for (name, shape) in [("Round", Shape::Round), ("Square", Shape::Square)] {
            if ui.selectable_label(recipe.shape == shape, name).clicked() {
                recipe.shape = shape;
            }
        }
        if ui.selectable_label(drawn, "Drawn by me").clicked() && !drawn {
            let before = pad.as_ref().filter(|pad| pad.id == id).map(|pad| pad.pixels.clone());
            recipe.shape =
                Tip::new(&before.unwrap_or_else(first_tip)).map_or(recipe.shape, Shape::Drawn);
        }
    });
    if let Shape::Drawn(tip) = recipe.shape {
        draw_tip(ui, recipe, tip, pad, id);
    } else {
        percent(ui, &mut recipe.hardness, 0.0..=1.0, "Hard edge", "Less: the edge fades.");
    }
    percent(ui, &mut recipe.height, 0.05..=1.0, "Height", "Less: a flat tip, as for lettering.");
    ui.add(
        Slider::new(&mut recipe.angle, -180.0..=180.0)
            .suffix("\u{b0}")
            .max_decimals(0)
            .text("Angle"),
    );
    percent(ui, &mut recipe.turning, 0.0..=1.0, "Random turn", "Each mark in another direction.");
    percent(
        ui,
        &mut recipe.spacing,
        0.02..=3.0,
        "Spacing",
        "From one mark to the next. Big brushes with less than 5% are slow.",
    );
    percent(ui, &mut recipe.scatter, 0.0..=3.0, "Scatter", "Marks jump away from the line.");
    ui.separator();
    percent(ui, &mut recipe.depth, 0.0..=1.0, "Paper grain", "How much the paper shows through.");
    ui.horizontal(|ui| {
        ui.label("Paper");
        ui.selectable_value(&mut recipe.grain, Grain::Fine, "Fine");
        ui.selectable_value(&mut recipe.grain, Grain::Rough, "Rough");
    });
    percent(
        ui,
        &mut recipe.flow,
        0.02..=1.0,
        "Paint in a mark",
        "Less: marks have to add up, as with an airbrush.",
    );
    ui.separator();
    ui.label("A light touch makes the line");
    percent(ui, &mut recipe.thinner, 0.0..=1.0, "thinner", "0%: always as wide.");
    percent(ui, &mut recipe.fainter, 0.0..=1.0, "fainter", "0%: always as strong.");
}

fn percent(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    name: &str,
    help: &str,
) {
    let mut percent = *value * 100.0;
    let slider = Slider::new(&mut percent, range.start() * 100.0..=range.end() * 100.0);
    if ui.add(slider.suffix("%").max_decimals(0).text(name)).on_hover_text(help).changed() {
        *value = (percent / 100.0).clamp(*range.start(), *range.end());
    }
}

// The line that shows how the brush is

fn preview(ui: &mut Ui, maker: &mut Maker, brush: Brush) {
    let scale = ui.pixels_per_point();
    let size = PREVIEW.map(|side| (side * scale).round() as u32);
    let same = |(recipe, there, _): &&(Recipe, [u32; 2], TextureHandle)| {
        *recipe == brush.recipe && *there == size
    };
    if maker.preview.as_ref().filter(same).is_none() {
        let image = draw_line(Kind::Own, brush.recipe, 0.36, size);
        let picture = ui.load_texture("brush preview", image, TextureOptions::LINEAR);
        maker.preview = Some((brush.recipe, size, picture));
    }
    if let Some((_, _, picture)) = &maker.preview {
        ui.image((picture.id(), PREVIEW.into())).on_hover_text("From a light touch to a firm one");
    }
}

/// A bent line that gets stronger, white on nothing.
/// `share` is how much of the height the line fills.
pub fn draw_line(kind: Kind, recipe: Recipe, share: f32, [width, height]: [u32; 2]) -> ColorImage {
    static ALONE: OnceLock<rayon::ThreadPool> = OnceLock::new();
    // Drawing must not have to share its threads with this.
    let alone = ALONE.get_or_init(|| {
        rayon::ThreadPoolBuilder::new().num_threads(1).build().expect("a thread can be started")
    });
    let mut document = Document::new(width, height).expect("a possible size");
    let (wide, high) = (width as f32, height as f32);
    let brush = Brush { kind, recipe, ..Brush::ink(high * share, [235; 3]) };
    let point = |i: u32| {
        let t = i as f32 / 60.0;
        let y = high * (0.5 + 5.0 * t * (t - 0.5) * (t - 1.0));
        StrokePoint { pressure: t, ..StrokePoint::mouse(wide * (0.1 + 0.8 * t), y, 0.0) }
    };
    let around = Around::new(&document);
    alone.install(|| {
        let mut stroke = Stroke::new(&document, brush, point(0));
        (1..=60).for_each(|i| stroke.add(point(i)));
        stroke.finish();
        stroke.draw(&mut document, &around);
    });
    let tiles = &document.layers[0].tiles;
    let pixels = (0..height as usize).flat_map(|y| {
        (0..width as usize).map(move |x| {
            let [r, g, b, a] = pixel_parts(tiles.pixel(x, y));
            Color32::from_rgba_unmultiplied(r, g, b, a)
        })
    });
    ColorImage::new([width as usize, height as usize], pixels.collect())
}

// The tip that the user draws

/// Something to begin with, so that the brush leaves marks at once.
fn first_tip() -> Vec<u8> {
    let mut pixels = vec![0; Tip::SIDE * Tip::SIDE];
    dab(&mut pixels, [128.0, 128.0], 60.0, false);
    pixels
}

fn dab(pixels: &mut [u8], [x, y]: [f32; 2], radius: f32, erases: bool) {
    let side = Tip::SIDE;
    let part = |place: f32| {
        let end = side as f32;
        let from = (place - radius - 1.0).clamp(0.0, end) as usize;
        from..(place + radius + 2.0).clamp(0.0, end) as usize
    };
    for row in part(y) {
        for column in part(x) {
            let (dx, dy) = (column as f32 + 0.5 - x, row as f32 + 0.5 - y);
            let cover = (radius + 0.5 - (dx * dx + dy * dy).sqrt()).clamp(0.0, 1.0) * 255.0;
            let pixel = &mut pixels[row * side + column];
            *pixel =
                if erases { (*pixel).min(255 - cover as u8) } else { (*pixel).max(cover as u8) };
        }
    }
}

fn pad_picture(pixels: &[u8]) -> ColorImage {
    // As ink on paper.
    let gray = pixels.iter().map(|&pixel| Color32::from_gray(255 - pixel)).collect();
    ColorImage::new([Tip::SIDE; 2], gray)
}

fn draw_tip(ui: &mut Ui, recipe: &mut Recipe, tip: Tip, pad: &mut Option<Pad>, id: u64) {
    let drawing = pad.as_ref().is_some_and(|pad| pad.last.is_some());
    // Another brush, or its tip was changed somewhere else.
    if pad.as_ref().is_none_or(|pad| pad.id != id || (!drawing && pad.pixels != tip.pixels())) {
        let (pen, erases) = pad.as_ref().map_or((24.0, false), |pad| (pad.pen, pad.erases));
        let pixels = tip.pixels().to_vec();
        let picture = ui.load_texture("tip", pad_picture(&pixels), TextureOptions::LINEAR);
        *pad = Some(Pad { id, pixels, last: None, picture, pen, erases });
    }
    let Some(pad) = pad else { return };
    let (place, response) = ui.allocate_exact_size(vec2(WIDE, WIDE), Sense::click_and_drag());
    let whole = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    ui.painter().image(pad.picture.id(), place, whole, Color32::WHITE);
    // A quick tap on a trackpad can be down and up again in one frame. It makes a dot too.
    if let Some(hand) = response.interact_pointer_pos() {
        let scale = Tip::SIDE as f32 / WIDE;
        let last = pad.last.replace(hand).unwrap_or(hand);
        let radius = pad.pen / 2.0;
        let steps = (last.distance(hand) * scale / (radius * 0.25).max(0.5)).ceil().max(1.0);
        for i in 0..=steps as u32 {
            let at = (last + (hand - last) * (i as f32 / steps) - place.min) * scale;
            dab(&mut pad.pixels, [at.x, at.y], radius, pad.erases);
        }
        pad.picture.set(pad_picture(&pad.pixels), TextureOptions::LINEAR);
    }
    if !response.is_pointer_button_down_on()
        && pad.last.take().is_some()
        && let Some(tip) = Tip::new(&pad.pixels)
    {
        // The hand is up: now the brush gets it.
        pad.pixels = tip.pixels().to_vec();
        recipe.shape = Shape::Drawn(tip);
    }
    ui.horizontal(|ui| {
        ui.selectable_value(&mut pad.erases, false, "Draw");
        ui.selectable_value(&mut pad.erases, true, "Erase");
        if ui.button("Clear").clicked()
            && let Some(tip) = Tip::new(&[0; Tip::SIDE * Tip::SIDE])
        {
            recipe.shape = Shape::Drawn(tip);
        }
    });
    ui.add(Slider::new(&mut pad.pen, 2.0..=120.0).max_decimals(0).text("Pen for the tip"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_shows_the_line() {
        let image = draw_line(Kind::Own, Recipe::NEW, 0.36, [256, 84]);
        assert_eq!(image.resolution(), [256, 84]);
        let there = |x: usize| (0..84).filter(|y| image.pixels()[y * 256 + x].a() > 127).count();
        // From thin to thick.
        assert!(there(60) > 2 && there(60) < there(130) && there(130) < there(200));
    }

    #[test]
    fn dabs_draw_and_erase() {
        let mut pixels = first_tip();
        assert_eq!((pixels[128 * 256 + 128], pixels[0]), (255, 0));
        dab(&mut pixels, [128.0, 128.0], 300.0, true);
        assert!(pixels.iter().all(|&pixel| pixel == 0));
        // Beside the pad.
        dab(&mut pixels, [-500.0, 900.0], 20.0, false);
        assert!(pixels.iter().all(|&pixel| pixel == 0));
    }
}
