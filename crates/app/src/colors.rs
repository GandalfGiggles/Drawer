//! The panel with the color: a box or a wheel for how strong and how bright it is and for the hue,
//! sliders, mixes of two colors, its number, and the last colors that were used.

use std::f32::consts::{SQRT_2, TAU};

use egui::ecolor::{hsv_from_rgb, rgb_from_hsv};
use egui::text::CCursorRange;
use egui::{
    Color32, CursorIcon, Id, Mesh, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind,
    TextEdit, Ui, Vec2, pos2, vec2,
};

use crate::icons::{self, Icon};
use crate::layers::WIDE;
use crate::shared::{Picker, RECENT, Settings, Sliders};

const HIGH: f32 = 120.0;
/// How high the bar with the hues is, and the boxes with colors.
const BAR: f32 = 16.0;
const BOX: f32 = 18.0;
/// The square is painted out of so many parts to a side. Between them the graphics chip mixes.
const PARTS: u32 = 16;
/// How wide the ring with the hues is.
const RING: f32 = 17.0;
/// In a wide panel the wheel does not take all of the height.
const BIGGEST: f32 = 320.0;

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
    /// Whether the hand has taken the ring of the wheel, or what is inside. It keeps that until it
    /// lets go.
    on_ring: Option<bool>,
    /// What is mixed.
    ends: Option<[[u8; 3]; 2]>,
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
    ui.horizontal(|ui| ways(ui, settings));
    match settings.picker {
        Picker::Box => {
            if let Some([x, y]) = square(ui, vec2(wide, HIGH), colors) {
                (colors.strength, colors.light) = (x, 1.0 - y);
            }
            if let Some(x) = bar(ui, wide, colors.hue) {
                colors.hue = x;
            }
        }
        Picker::Wheel | Picker::Triangle => {
            wheel(ui, wide, colors, settings.picker == Picker::Triangle);
        }
    }
    colors.of = colors.color();
    sliders(ui, wide, colors, &mut settings.color_sliders);
    if settings.color_mixes {
        mixes(ui, wide, colors);
    }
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
fn square(ui: &mut Ui, size: egui::Vec2, colors: &Colors) -> Option<[f32; 2]> {
    let (place, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    paint_square(ui, place, colors);
    let hand = hand(place, &response);
    let [x, y] = hand.unwrap_or([colors.strength, 1.0 - colors.light]);
    mark(ui, place.lerp_inside(vec2(x, y)), rgb([colors.hue, x, 1.0 - y]));
    response.on_hover_cursor(CursorIcon::Crosshair);
    hand
}

fn paint_square(ui: &Ui, place: Rect, colors: &Colors) {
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
}

/// Where the color is. It is seen on every color, and never cut off at the edge.
fn mark(ui: &Ui, at: Pos2, color: [u8; 3]) {
    let painter = ui.painter();
    painter.circle(at, 5.0, color32(color), Stroke::new(3.0, Color32::from_black_alpha(160)));
    painter.circle_stroke(at, 5.0, Stroke::new(1.5, Color32::WHITE));
}

/// How a color is chosen here.
fn ways(ui: &mut Ui, settings: &mut Settings) {
    ui.spacing_mut().item_spacing.x = 2.0;
    for (picker, icon, name, help) in [
        (Picker::Box, Icon::ColorBox, "Color box", "A box and a bar"),
        (Picker::Wheel, Icon::ColorWheel, "Color wheel", "A wheel with a square"),
        (Picker::Triangle, Icon::ColorTriangle, "Color triangle", "A wheel with a triangle"),
    ] {
        let look = icons::chosen(settings.picker == picker);
        if icons::button(ui, look, icon, name, help).clicked() {
            settings.picker = picker;
        }
    }
    let on = settings.color_sliders != Sliders::None;
    let help = "Sliders with numbers";
    if icons::button(ui, icons::chosen(on), Icon::Sliders, "Color sliders", help).clicked() {
        settings.color_sliders = if on { Sliders::None } else { Sliders::Hues };
    }
    let on = settings.color_mixes;
    let help = "Everything between two colors";
    if icons::button(ui, icons::chosen(on), Icon::Mix, "Mix colors", help).clicked() {
        settings.color_mixes = !on;
    }
}

/// The hues in a ring, red to the right. In it a square or a triangle for the rest.
fn wheel(ui: &mut Ui, wide: f32, colors: &mut Colors, triangle: bool) {
    let side = wide.min(BIGGEST);
    let (place, response) = ui.allocate_exact_size(vec2(side, side), Sense::click_and_drag());
    let middle = place.center();
    let outer = side / 2.0 - 1.0;
    let inner = outer - RING;
    let hand = response.interact_pointer_pos();
    if let Some(hand) = hand {
        let begun = ui.input(|input| input.pointer.press_origin()).unwrap_or(hand);
        let on_ring = *colors.on_ring.get_or_insert(begun.distance(middle) > inner - 1.0);
        let away = hand - middle;
        if on_ring && away.length() > 0.0 {
            colors.hue = (away.angle() / TAU).rem_euclid(1.0);
        } else if on_ring {
        } else if triangle {
            colors.take_from_triangle(corners(middle, inner), hand);
        } else {
            let at = (hand - inside(middle, inner).min) / inside(middle, inner).size();
            colors.strength = at.x.clamp(0.0, 1.0);
            colors.light = 1.0 - at.y.clamp(0.0, 1.0);
        }
    } else {
        colors.on_ring = None;
    }

    let mut ring = Mesh::default();
    const STEPS: u32 = 96;
    for i in 0..=STEPS {
        let hue = i as f32 / STEPS as f32;
        let color = color32(rgb([hue, 1.0, 1.0]));
        let way = Vec2::angled(hue * TAU);
        ring.colored_vertex(middle + way * inner, color);
        ring.colored_vertex(middle + way * outer, color);
        if i < STEPS {
            let corner = i * 2;
            ring.add_triangle(corner, corner + 1, corner + 2);
            ring.add_triangle(corner + 1, corner + 2, corner + 3);
        }
    }
    let painter = ui.painter();
    painter.add(Shape::mesh(ring));
    // Meshes have hard edges. A soft line over them hides that.
    let soft = Stroke::new(1.5, ui.visuals().panel_fill);
    painter.circle_stroke(middle, inner, soft);
    painter.circle_stroke(middle, outer, soft);
    let at = middle + Vec2::angled(colors.hue * TAU) * (inner + RING / 2.0);
    mark(ui, at, rgb([colors.hue, 1.0, 1.0]));
    let at = if triangle {
        let corners = corners(middle, inner);
        let mut mesh = Mesh::default();
        for (corner, color) in
            corners.into_iter().zip([rgb([colors.hue, 1.0, 1.0]), [255; 3], [0; 3]])
        {
            mesh.colored_vertex(corner, color32(color));
        }
        mesh.add_triangle(0, 1, 2);
        painter.add(Shape::mesh(mesh));
        painter.add(Shape::closed_line(corners.to_vec(), soft));
        let shares = colors.shares();
        let sum = |i: usize| (0..3).map(|at| corners[at][i] * shares[at]).sum::<f32>();
        pos2(sum(0), sum(1))
    } else {
        let place = inside(middle, inner);
        paint_square(ui, place, colors);
        place.lerp_inside(vec2(colors.strength, 1.0 - colors.light))
    };
    mark(ui, at, colors.color());
    response.on_hover_cursor(CursorIcon::Crosshair);
}

/// The square in the ring.
fn inside(middle: Pos2, inner: f32) -> Rect {
    Rect::from_center_size(middle, Vec2::splat((inner - 4.0) * SQRT_2))
}

/// The triangle in the ring: the pure color, white and black.
fn corners(middle: Pos2, inner: f32) -> [Pos2; 3] {
    [0.0, 2.0, 1.0].map(|third| middle + Vec2::angled(third / 3.0 * TAU) * (inner - 4.0))
}

impl Colors {
    /// How much of the pure color, of white and of black is in it.
    fn shares(&self) -> [f32; 3] {
        let pure = self.strength * self.light;
        [pure, self.light - pure, 1.0 - self.light]
    }

    fn take_from_triangle(&mut self, corners: [Pos2; 3], hand: Pos2) {
        // Outside of it the closest place counts.
        let within = |[a, b, c]: [Pos2; 3]| {
            let (b, c, hand) = (b - a, c - a, hand - a);
            let whole = b.x * c.y - b.y * c.x;
            let shares = [hand.x * c.y - hand.y * c.x, b.x * hand.y - b.y * hand.x];
            shares.map(|share| share / whole)
        };
        let [white, black] = within(corners);
        let mut shares = [1.0 - white - black, white, black];
        if shares.iter().any(|&share| share < 0.0) {
            let sides = [(0, 1), (1, 2), (2, 0)].map(|(from, to)| {
                let way = corners[to] - corners[from];
                let part = ((hand - corners[from]).dot(way) / way.length_sq()).clamp(0.0, 1.0);
                (hand.distance(corners[from] + way * part), from, to, part)
            });
            let near = sides.into_iter().min_by(|a, b| a.0.total_cmp(&b.0));
            let (_, from, to, part) = near.expect("three sides");
            shares = [0.0; 3];
            (shares[from], shares[to]) = (1.0 - part, part);
        }
        self.light = (shares[0] + shares[1]).clamp(0.0, 1.0);
        // Black has every strength, so that one stays.
        if self.light > 1e-3 {
            self.strength = (shares[0] / self.light).clamp(0.0, 1.0);
        }
    }
}

/// Three sliders. Each shows what the color would become.
fn sliders(ui: &mut Ui, wide: f32, colors: &mut Colors, kind: &mut Sliders) {
    if *kind == Sliders::None {
        return;
    }
    ui.horizontal(|ui| {
        for (other, text, help) in [
            (Sliders::Hues, "HSV", "Hue, strength and light"),
            (Sliders::Rgb, "RGB", "Red, green and blue"),
        ] {
            if ui.selectable_label(*kind == other, text).on_hover_text(help).clicked() {
                *kind = other;
            }
        }
    });
    let hues = *kind == Sliders::Hues;
    let now = if hues {
        [colors.hue, colors.strength, colors.light]
    } else {
        colors.of.map(|part| f32::from(part) / 255.0)
    };
    let color = |parts: [f32; 3]| {
        if hues { rgb(parts) } else { parts.map(|part| (part * 255.0).round() as u8) }
    };
    let (letters, most) =
        if hues { (["H", "S", "V"], [360.0, 100.0, 100.0]) } else { (["R", "G", "B"], [255.0; 3]) };
    let mut new = None;
    for i in 0..3 {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.add_sized(vec2(10.0, BAR), egui::Label::new(letters[i]));
            let with = |at: f32| {
                let mut parts = now;
                parts[i] = at;
                parts
            };
            let size = vec2(wide - 14.0 - 44.0, 12.0);
            if let Some(at) = strip(ui, size, now[i], |at| color(with(at))) {
                new = Some(with(at));
            }
            let before = (now[i] * most[i]).round();
            let mut number = before;
            let field = egui::DragValue::new(&mut number).range(0.0..=most[i]).max_decimals(0);
            ui.add_sized(vec2(40.0, BAR), field);
            if number.round() != before {
                new = Some(with(number.round() / most[i]));
            }
        });
    }
    let Some(new) = new else { return };
    if hues {
        [colors.hue, colors.strength, colors.light] = new;
        colors.of = colors.color();
    } else {
        colors.follow(color(new));
    }
}

/// Two colors and everything between them. A click on an end puts the color there that is used
/// now.
fn mixes(ui: &mut Ui, wide: f32, colors: &mut Colors) {
    let mut ends = colors.ends.unwrap_or([colors.of, [255; 3]]);
    let mut taken = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for i in 0..2 {
            if i == 1 {
                let size = vec2(wide - 2.0 * (22.0 + 4.0), BOX);
                let nowhere = -1.0;
                taken = strip(ui, size, nowhere, |at| mixed(ends[0], ends[1], at));
            }
            let end = paint_box(ui, vec2(22.0, BOX), Some(ends[i]), Sense::click());
            let help = "Click: mix with the color that you use now";
            if end.on_hover_text(help).clicked() {
                ends[i] = colors.of;
            }
        }
    });
    colors.ends = Some(ends);
    if let Some(at) = taken {
        colors.follow(mixed(ends[0], ends[1], at));
    }
}

/// A bar with colors. Returns where the hand is on it, from 0 to 1.
fn strip(ui: &mut Ui, size: Vec2, now: f32, color: impl Fn(f32) -> [u8; 3]) -> Option<f32> {
    const STEPS: u32 = 24;
    let (place, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let mut mesh = Mesh::default();
    for i in 0..=STEPS {
        let at = i as f32 / STEPS as f32;
        for y in [0.0, 1.0] {
            mesh.colored_vertex(place.lerp_inside(vec2(at, y)), color32(color(at)));
        }
        if i < STEPS {
            let corner = i * 2;
            mesh.add_triangle(corner, corner + 1, corner + 2);
            mesh.add_triangle(corner + 1, corner + 2, corner + 3);
        }
    }
    ui.painter().add(Shape::mesh(mesh));
    let hand = hand(place, &response).map(|[x, _]| x);
    let at = hand.unwrap_or(now);
    if at >= 0.0 {
        let x = place.left() + at * place.width();
        let mark = Rect::from_x_y_ranges(x - 1.5..=x + 1.5, place.y_range());
        let line = Stroke::new(1.5, Color32::WHITE);
        ui.painter().rect(mark, 1.0, color32(color(at)), line, StrokeKind::Outside);
    }
    response.on_hover_cursor(CursorIcon::Crosshair);
    hand
}

/// Between two colors, in even steps for the eye. In plain numbers the middle would be too dark.
/// This is the way of Oklab, by Björn Ottosson, who gave it to everybody.
fn mixed(from: [u8; 3], to: [u8; 3], part: f32) -> [u8; 3] {
    if part <= 0.0 || from == to {
        return from;
    }
    if part >= 1.0 {
        return to;
    }
    let times = |matrix: [[f32; 3]; 3], v: [f32; 3]| {
        matrix.map(|row| row.iter().zip(v).map(|(a, b)| a * b).sum::<f32>())
    };
    let lab = |color: [u8; 3]| {
        let light = color.map(linear_from_gamma);
        let cones = times(
            [
                [0.412_221_46, 0.536_332_55, 0.051_445_995],
                [0.211_903_5, 0.680_699_5, 0.107_396_96],
                [0.088_302_46, 0.281_718_85, 0.629_978_7],
            ],
            light,
        );
        times(
            [
                [0.210_454_26, 0.793_617_8, -0.004_072_047],
                [1.977_998_5, -2.428_592_2, 0.450_593_7],
                [0.025_904_037, 0.782_771_77, -0.808_675_77],
            ],
            cones.map(f32::cbrt),
        )
    };
    let (from, to) = (lab(from), lab(to));
    let between = std::array::from_fn(|i| from[i] + (to[i] - from[i]) * part);
    let cones = times(
        [
            [1.0, 0.396_337_78, 0.215_803_76],
            [1.0, -0.105_561_346, -0.063_854_17],
            [1.0, -0.089_484_18, -1.291_485_5],
        ],
        between,
    );
    let light = times(
        [
            [4.076_741_7, -3.307_711_6, 0.230_969_94],
            [-1.268_438, 2.609_757_4, -0.341_319_4],
            [-0.004_196_086_3, -0.703_418_6, 1.707_614_7],
        ],
        cones.map(|cone| cone.powi(3)),
    );
    light.map(|part| gamma_from_linear(part.clamp(0.0, 1.0)))
}

/// How much light a number means, and back.
fn linear_from_gamma(part: u8) -> f32 {
    let part = f32::from(part) / 255.0;
    if part <= 0.040_45 { part / 12.92 } else { ((part + 0.055) / 1.055).powf(2.4) }
}

fn gamma_from_linear(light: f32) -> u8 {
    let part =
        if light <= 0.003_130_8 { light * 12.92 } else { 1.055 * light.powf(1.0 / 2.4) - 0.055 };
    (part * 255.0).round() as u8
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
    fn mixes_go_evenly_from_one_color_to_the_other() {
        let (blue, yellow) = ([20, 60, 210], [250, 220, 30]);
        assert_eq!([mixed(blue, yellow, 0.0), mixed(blue, yellow, 1.0)], [blue, yellow]);
        for color in [blue, yellow, [0; 3], [255; 3], [90; 3], [255, 0, 0]] {
            let nearly = mixed(color, yellow, 1e-6);
            assert!((0..3).all(|i| nearly[i].abs_diff(color[i]) <= 1), "{color:?} {nearly:?}");
        }
        // Gray stays gray, and gets brighter step by step.
        let mut before = 0;
        for i in 1..=10 {
            let [r, g, b] = mixed([0; 3], [255; 3], i as f32 / 10.0);
            assert!(r.abs_diff(g) <= 1 && g.abs_diff(b) <= 1 && r > before, "{r} {g} {b}");
            before = r;
        }
    }

    #[test]
    fn the_triangle_gives_back_what_it_shows() {
        let corners = corners(pos2(100.0, 100.0), 80.0);
        for (hue, strength, light) in [(0.3, 0.5, 0.5), (0.9, 1.0, 1.0), (0.1, 0.2, 0.9)] {
            let mut colors = Colors { hue, strength, light, ..Colors::default() };
            let shares = colors.shares();
            let sum = |i: usize| (0..3).map(|at| corners[at][i] * shares[at]).sum::<f32>();
            colors.take_from_triangle(corners, pos2(sum(0), sum(1)));
            assert!((colors.strength - strength).abs() < 1e-3, "{}", colors.strength);
            assert!((colors.light - light).abs() < 1e-3, "{}", colors.light);
        }
        // Far beyond a corner it is that corner.
        let mut colors = Colors { hue: 0.3, ..Colors::default() };
        for (corner, wanted) in corners.into_iter().zip([rgb([0.3, 1.0, 1.0]), [255; 3], [0; 3]]) {
            let away = corner + (corner - pos2(100.0, 100.0)) * 2.0;
            colors.take_from_triangle(corners, away);
            assert_eq!(colors.color(), wanted);
        }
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
