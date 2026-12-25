//! The panel with the color: a square for how strong and how bright it is, a bar for the hue, its
//! number, and the last colors that were used.

use egui::ecolor::{hsv_from_rgb, rgb_from_hsv};
use egui::text::CCursorRange;
use egui::{
    Color32, CursorIcon, Id, Mesh, Rect, Response, Sense, Shape, Stroke, StrokeKind, TextEdit, Ui,
    vec2,
};

use crate::layers::WIDE;
use crate::shared::{RECENT, Settings};

const HIGH: f32 = 120.0;
/// How high the bar with the hues is, and the boxes with colors.
const BAR: f32 = 16.0;
const BOX: f32 = 18.0;
/// The square is painted out of so many parts to a side. Between them the graphics chip mixes.
const PARTS: u32 = 16;

/// What the panel has to know from one picture to the next.
#[derive(Default)]
pub struct Colors {
    /// Everything from 0 to 1. Gray has no hue and black does not even have a strength, so these
    /// stay as they were.
    hue: f32,
    strength: f32,
    light: f32,
    /// The color that they make.
    of: [u8; 3],
    /// The number, while somebody writes it.
    written: Option<String>,
}

impl Colors {
    fn color(&self) -> [u8; 3] {
        rgb([self.hue, self.strength, self.light])
    }

    /// It could have been changed somewhere else.
    fn follow(&mut self, color: [u8; 3]) {
        if color == self.of {
            return;
        }
        let (hue, strength, light) = hsv_from_rgb(color.map(|part| f32::from(part) / 255.0));
        if light > 0.0 {
            if strength > 0.0 {
                self.hue = hue;
            }
            self.strength = strength;
        }
        self.light = light;
        self.of = color;
    }
}

fn rgb([hue, strength, light]: [f32; 3]) -> [u8; 3] {
    rgb_from_hsv((hue, strength, light)).map(|part| (part * 255.0).round() as u8)
}

fn color32([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// As it is written nearly everywhere.
pub fn number([r, g, b]: [u8; 3]) -> String {
    format!("{r:02x}{g:02x}{b:02x}")
}

/// Six digits, with or without `#`. Three are a short way to write it.
pub fn color_of(text: &str) -> Option<[u8; 3]> {
    let text = text.trim().trim_start_matches('#');
    if !text.bytes().all(|letter| letter.is_ascii_hexdigit()) {
        return None;
    }
    let number = u32::from_str_radix(text, 16).ok()?;
    let part = |shift: u32, most: u32| (number >> shift & most) as u8;
    match text.len() {
        6 => Some([part(16, 255), part(8, 255), part(0, 255)]),
        3 => Some([part(8, 15), part(4, 15), part(0, 15)].map(|part| part * 17)),
        _ => None,
    }
}

pub fn show(ui: &mut Ui, settings: &mut Settings, colors: &mut Colors) {
    // As wide as the layers below, which need a little more than they ask for.
    let wide = ui.available_width().max(WIDE);
    let before = colors.of;
    colors.follow(settings.brush.color);
    ui.strong("Color");
    if let Some([x, y]) = square(ui, wide, colors) {
        (colors.strength, colors.light) = (x, 1.0 - y);
    }
    if let Some(x) = bar(ui, wide, colors.hue) {
        colors.hue = x;
    }
    colors.of = colors.color();
    if colors.of != before {
        // What stands in the field is about another color.
        colors.written = None;
    }
    ui.horizontal(|ui| {
        paint_box(ui, vec2(80.0, BOX), Some(colors.of), Sense::hover());
        if let Some(color) = field(ui, colors) {
            colors.follow(color);
        }
    });
    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
    let half = RECENT / 2;
    let size = vec2((wide - 4.0 * (half as f32 - 1.0)) / half as f32, BOX);
    for row in settings.recent.chunks(half) {
        ui.horizontal(|ui| {
            for &color in row {
                let sense = if color.is_some() { Sense::click() } else { Sense::hover() };
                let place = paint_box(ui, size, color, sense);
                let Some(color) = color else { continue };
                if place.on_hover_text(format!("#{}", number(color))).clicked() {
                    colors.follow(color);
                }
            }
        });
    }
    settings.brush.color = colors.of;
}

/// Where the hand is on something that was just made, both from 0 to 1. Also after a tap on a
/// trackpad that was so quick that the finger is up already.
fn hand(place: Rect, response: &Response) -> Option<[f32; 2]> {
    let hand = response.interact_pointer_pos()?;
    let at = (hand - place.min) / place.size();
    Some([at.x, at.y].map(|at| at.clamp(0.0, 1.0)))
}

/// To the right a color gets stronger, and further up it gets brighter.
fn square(ui: &mut Ui, wide: f32, colors: &Colors) -> Option<[f32; 2]> {
    let (place, response) = ui.allocate_exact_size(vec2(wide, HIGH), Sense::click_and_drag());
    let mut mesh = Mesh::default();
    for y in 0..=PARTS {
        for x in 0..=PARTS {
            let at = [x, y].map(|at| at as f32 / PARTS as f32);
            let color = rgb([colors.hue, at[0], 1.0 - at[1]]);
            mesh.colored_vertex(place.lerp_inside(vec2(at[0], at[1])), color32(color));
            if x < PARTS && y < PARTS {
                let corner = y * (PARTS + 1) + x;
                let below = corner + PARTS + 1;
                mesh.add_triangle(corner, corner + 1, below);
                mesh.add_triangle(corner + 1, below, below + 1);
            }
        }
    }
    ui.painter().add(Shape::mesh(mesh));
    let hand = hand(place, &response);
    let [x, y] = hand.unwrap_or([colors.strength, 1.0 - colors.light]);
    let at = place.lerp_inside(vec2(x, y));
    // It is seen on every color, and never cut off at the edge.
    let painter = ui.painter();
    painter.circle(
        at,
        5.0,
        color32(rgb([colors.hue, x, 1.0 - y])),
        Stroke::new(3.0, Color32::from_black_alpha(160)),
    );
    painter.circle_stroke(at, 5.0, Stroke::new(1.5, Color32::WHITE));
    response.on_hover_cursor(CursorIcon::Crosshair);
    hand
}

fn bar(ui: &mut Ui, wide: f32, hue: f32) -> Option<f32> {
    let (place, response) = ui.allocate_exact_size(vec2(wide, BAR), Sense::click_and_drag());
    let mut mesh = Mesh::default();
    for i in 0..=6 {
        let at = i as f32 / 6.0;
        let color = color32(rgb([at, 1.0, 1.0]));
        for y in [0.0, 1.0] {
            mesh.colored_vertex(place.lerp_inside(vec2(at, y)), color);
        }
        if i < 6 {
            let corner = i * 2;
            mesh.add_triangle(corner, corner + 1, corner + 2);
            mesh.add_triangle(corner + 1, corner + 2, corner + 3);
        }
    }
    ui.painter().add(Shape::mesh(mesh));
    let hand = hand(place, &response).map(|[x, _]| x);
    let x = place.left() + hand.unwrap_or(hue) * place.width();
    let mark = Rect::from_x_y_ranges(x - 2.0..=x + 2.0, place.y_range());
    let color = color32(rgb([hand.unwrap_or(hue), 1.0, 1.0]));
    ui.painter().rect(mark, 1.0, color, Stroke::new(1.5, Color32::WHITE), StrokeKind::Outside);
    response.on_hover_cursor(CursorIcon::Crosshair).on_hover_text("Hue");
    hand
}

/// The number of the color. Returns another one as soon as that is written.
fn field(ui: &mut Ui, colors: &mut Colors) -> Option<[u8; 3]> {
    let mut text = colors.written.clone().unwrap_or_else(|| number(colors.of));
    ui.label("#");
    let id = Id::unique("number of the color");
    let field = TextEdit::singleline(&mut text).id(id);
    // Longer than any number, because what is pasted can have spaces around it.
    let field = ui.add(field.char_limit(16).desired_width(64.0));
    // Whoever clicks into it wants another number. What is pasted or typed takes the place of all
    // of this one, instead of landing in the middle of it.
    if field.gained_focus() {
        let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(Some(CCursorRange::select_all_str(&text)));
        TextEdit::store_state(ui.ctx(), id, state);
    }
    let help = "Six digits, for example c81e28. Click to write or paste another one.";
    let field = field.on_hover_text(help);
    // Three digits count at once too, even if there could be six in the end. Whoever starts to draw
    // then does it in the new color.
    let color = color_of(&text).filter(|_| field.changed());
    colors.written = field.has_focus().then_some(text);
    color
}

/// A box that is filled with a color, or shows that there is none yet.
fn paint_box(ui: &mut Ui, size: egui::Vec2, color: Option<[u8; 3]>, sense: Sense) -> Response {
    let (place, response) = ui.allocate_exact_size(size, sense);
    let visuals = ui.visuals();
    let line = match color {
        Some(_) if response.hovered() => visuals.widgets.hovered.fg_stroke,
        _ => visuals.widgets.noninteractive.bg_stroke,
    };
    let fill = color.map_or(Color32::TRANSPARENT, color32);
    ui.painter().rect(place, 2.0, fill, line, StrokeKind::Inside);
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_color_stays_exactly_as_it_is() {
        for i in (0..1 << 24).step_by(5) {
            let color = [i >> 16, i >> 8, i].map(|part| part as u8);
            let mut colors = Colors::default();
            colors.follow(color);
            assert_eq!(colors.color(), color);
        }
    }

    #[test]
    fn gray_and_black_keep_the_hue() {
        let mut colors = Colors::default();
        colors.follow([20, 60, 210]);
        let hue = colors.hue;
        assert!((hue - 0.632).abs() < 0.001, "{hue}");
        colors.follow([90; 3]);
        assert_eq!((colors.hue, colors.strength), (hue, 0.0));
        colors.follow([210, 60, 60]);
        assert_eq!(colors.hue, 0.0);
        let strength = colors.strength;
        colors.follow([0; 3]);
        assert_eq!((colors.hue, colors.strength, colors.light), (0.0, strength, 0.0));
    }

    #[test]
    fn numbers_are_read_in_every_usual_way() {
        let color = [200, 30, 40];
        assert_eq!(number(color), "c81e28");
        for text in ["c81e28", "#c81e28", " #C81E28 "] {
            assert_eq!(color_of(text), Some(color));
        }
        assert_eq!(color_of("#f80"), Some([255, 136, 0]));
        for text in ["", "#", "c81e2", "c81e288", "+81e28", "-1", "hello!", "\u{e4}\u{e4}\u{e4}"] {
            assert_eq!(color_of(text), None, "{text}");
        }
    }
}
