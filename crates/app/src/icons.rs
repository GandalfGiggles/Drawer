//! The pictures on the buttons. All are drawn here with a few lines, so they are sharp on every
//! screen and belong to nobody else.

use std::sync::{Arc, Mutex};

use brush::{Brush, Kind, Recipe};
use egui::{
    Color32, Id, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Ui, Vec2, WidgetInfo, pos2, vec2,
};

use crate::maker::draw_line;
use crate::shared::lock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Brushes,
    Eraser,
    Smudge,
    Pick,
    Fill,
    Box,
    Ellipse,
    ColorBox,
    ColorWheel,
    ColorTriangle,
    Sliders,
    Mix,
    Close,
    Lasso,
    Polygon,
    Paint,
    Wand,
    Move,
    Layers,
    Fit,
    Mirror,
    Thumbnail,
    Gray,
    Warp,
    FlipSideways,
    FlipOver,
    Pressure,
    Crosshair,
    New,
    Copy,
    Bin,
    Up,
    Down,
    MergeDown,
    Lock,
    Clip,
    Eye,
}

/// Places on a square of 24 by 24.
type At = (f32, f32);

enum Part {
    Line(&'static [At]),
    Closed(&'static [At]),
    /// Has to be convex.
    Full(&'static [At]),
    Dashes(&'static [At]),
    /// The middle and how far it reaches to the sides and up.
    Round(At, At),
    RoundDashes(At, At),
    Dot(At, f32),
}

use Part::{Closed, Dashes, Dot, Full, Line, Round, RoundDashes};

impl Icon {
    fn parts(self) -> &'static [Part] {
        match self {
            Self::Brushes => &[
                Closed(&[(19.0, 3.0), (21.0, 5.0), (13.0, 14.5), (9.5, 11.0)]),
                Full(&[(8.5, 12.0), (12.0, 15.5), (10.0, 19.0), (3.5, 20.5), (5.5, 14.5)]),
            ],
            Self::Eraser => &[
                Closed(&[(14.0, 3.5), (20.5, 10.0), (11.5, 19.0), (8.0, 19.0), (3.5, 14.5)]),
                Line(&[(8.5, 9.0), (15.0, 15.5)]),
                Line(&[(8.0, 19.5), (21.0, 19.5)]),
            ],
            Self::Smudge => &[
                Line(&[
                    (9.0, 2.5),
                    (9.0, 11.0),
                    (10.0, 13.5),
                    (12.0, 14.5),
                    (14.0, 13.5),
                    (15.0, 11.0),
                    (15.0, 2.5),
                ]),
                Line(&[(10.8, 11.5), (12.0, 12.0), (13.2, 11.5)]),
                Line(&[
                    (2.5, 17.5),
                    (6.0, 15.5),
                    (9.0, 17.5),
                    (12.0, 18.5),
                    (15.0, 17.5),
                    (18.0, 15.5),
                    (21.5, 17.5),
                ]),
                Line(&[(6.0, 20.0), (9.0, 21.0), (12.0, 21.5), (15.0, 21.0), (18.0, 20.0)]),
            ],
            Self::Pick => &[
                Closed(&[
                    (12.0, 8.5),
                    (15.5, 12.0),
                    (8.0, 19.5),
                    (5.0, 20.0),
                    (4.0, 19.0),
                    (4.5, 16.0),
                ]),
                Line(&[(10.5, 7.0), (17.0, 13.5)]),
                Full(&[
                    (13.5, 7.5),
                    (18.0, 3.0),
                    (20.0, 3.0),
                    (21.0, 4.0),
                    (21.0, 6.0),
                    (16.5, 10.5),
                ]),
            ],
            Self::Fill => &[
                Closed(&[(10.5, 4.0), (18.5, 12.0), (10.5, 20.0), (2.5, 12.0)]),
                Full(&[(3.0, 12.0), (18.0, 12.0), (10.5, 19.5)]),
                Line(&[(10.5, 11.0), (10.5, 2.0)]),
                Full(&[(20.5, 14.5), (22.3, 18.5), (20.5, 20.3), (18.7, 18.5)]),
            ],
            Self::Box => {
                &[Dashes(&[(4.0, 5.0), (20.0, 5.0), (20.0, 19.0), (4.0, 19.0), (4.0, 5.0)])]
            }
            Self::Ellipse => &[RoundDashes((12.0, 12.0), (9.0, 7.5))],
            Self::Polygon => &[
                Dashes(&[
                    (4.0, 18.0),
                    (7.0, 5.0),
                    (15.0, 9.0),
                    (20.5, 4.5),
                    (18.0, 19.5),
                    (4.0, 18.0),
                ]),
                Dot((4.0, 18.0), 2.0),
                Dot((7.0, 5.0), 2.0),
                Dot((20.5, 4.5), 2.0),
                Dot((18.0, 19.5), 2.0),
            ],
            Self::Paint => &[
                Closed(&[(19.0, 2.5), (21.5, 5.0), (15.0, 11.5), (12.5, 9.0)]),
                Full(&[(11.5, 10.0), (14.0, 12.5), (12.5, 15.0), (8.5, 15.5), (9.0, 11.5)]),
                Dashes(&[
                    (8.0, 6.0),
                    (3.5, 9.0),
                    (3.0, 16.0),
                    (8.0, 21.0),
                    (16.0, 20.5),
                    (20.5, 14.0),
                ]),
            ],
            Self::Lasso => &[
                RoundDashes((13.0, 9.0), (8.0, 5.5)),
                Round((7.0, 14.5), (1.8, 1.8)),
                Line(&[(7.5, 16.0), (7.5, 18.5), (5.0, 21.0)]),
            ],
            Self::Wand => &[
                Line(&[(3.5, 20.5), (13.5, 10.5)]),
                Line(&[(4.5, 21.5), (14.5, 11.5), (13.5, 10.5)]),
                Line(&[(17.0, 2.5), (17.0, 6.0)]),
                Line(&[(17.0, 9.0), (17.0, 12.5)]),
                Line(&[(12.0, 7.5), (15.5, 7.5)]),
                Line(&[(18.5, 7.5), (22.0, 7.5)]),
            ],
            Self::Move => &[
                Line(&[(12.0, 3.0), (12.0, 21.0)]),
                Line(&[(3.0, 12.0), (21.0, 12.0)]),
                Line(&[(9.0, 5.8), (12.0, 2.8), (15.0, 5.8)]),
                Line(&[(9.0, 18.2), (12.0, 21.2), (15.0, 18.2)]),
                Line(&[(5.8, 9.0), (2.8, 12.0), (5.8, 15.0)]),
                Line(&[(18.2, 9.0), (21.2, 12.0), (18.2, 15.0)]),
            ],
            Self::Layers => &[
                Closed(&[(12.0, 3.0), (21.0, 8.0), (12.0, 13.0), (3.0, 8.0)]),
                Line(&[(3.0, 12.2), (12.0, 17.2), (21.0, 12.2)]),
                Line(&[(3.0, 16.4), (12.0, 21.4), (21.0, 16.4)]),
            ],
            Self::Fit => &[
                Line(&[(3.0, 8.0), (3.0, 4.0), (7.0, 4.0)]),
                Line(&[(17.0, 4.0), (21.0, 4.0), (21.0, 8.0)]),
                Line(&[(21.0, 16.0), (21.0, 20.0), (17.0, 20.0)]),
                Line(&[(7.0, 20.0), (3.0, 20.0), (3.0, 16.0)]),
                Closed(&[(7.5, 8.5), (16.5, 8.5), (16.5, 15.5), (7.5, 15.5)]),
            ],
            Self::Mirror => &[
                Dashes(&[(12.0, 2.5), (12.0, 21.5)]),
                Full(&[(9.0, 5.0), (9.0, 19.0), (2.5, 19.0)]),
                Closed(&[(15.0, 5.0), (15.0, 19.0), (21.5, 19.0)]),
            ],
            Self::FlipSideways => &[
                Line(&[(3.0, 8.0), (21.0, 8.0)]),
                Line(&[(17.5, 4.5), (21.0, 8.0), (17.5, 11.5)]),
                Line(&[(21.0, 16.0), (3.0, 16.0)]),
                Line(&[(6.5, 12.5), (3.0, 16.0), (6.5, 19.5)]),
            ],
            Self::FlipOver => &[
                Line(&[(8.0, 21.0), (8.0, 3.0)]),
                Line(&[(4.5, 6.5), (8.0, 3.0), (11.5, 6.5)]),
                Line(&[(16.0, 3.0), (16.0, 21.0)]),
                Line(&[(12.5, 17.5), (16.0, 21.0), (19.5, 17.5)]),
            ],
            Self::Thumbnail => &[
                Closed(&[(3.0, 5.0), (21.0, 5.0), (21.0, 19.0), (3.0, 19.0)]),
                Full(&[(5.0, 12.0), (12.0, 12.0), (12.0, 17.0), (5.0, 17.0)]),
            ],
            Self::Gray => &[
                Round((12.0, 12.0), (8.5, 8.5)),
                Full(&[
                    (12.0, 3.5),
                    (15.3, 4.2),
                    (18.0, 6.0),
                    (19.8, 8.7),
                    (20.5, 12.0),
                    (19.8, 15.3),
                    (18.0, 18.0),
                    (15.3, 19.8),
                    (12.0, 20.5),
                ]),
            ],
            Self::Warp => &[
                Closed(&[
                    (4.0, 5.0),
                    (8.0, 7.0),
                    (12.0, 7.0),
                    (16.0, 5.0),
                    (20.0, 4.0),
                    (18.5, 8.0),
                    (18.5, 12.0),
                    (20.0, 19.0),
                    (16.0, 20.0),
                    (12.0, 18.0),
                    (8.0, 18.0),
                    (4.0, 20.0),
                    (5.5, 15.0),
                    (5.5, 10.0),
                ]),
                Line(&[(12.0, 7.0), (11.0, 12.0), (12.0, 18.0)]),
                Line(&[(5.5, 12.5), (11.0, 12.0), (18.5, 12.0)]),
            ],
            Self::Pressure => &[
                Line(&[(3.0, 20.0), (3.0, 4.0)]),
                Line(&[(3.0, 20.0), (21.0, 20.0)]),
                Line(&[
                    (3.0, 20.0),
                    (8.0, 18.5),
                    (12.0, 15.5),
                    (15.0, 11.0),
                    (17.5, 7.0),
                    (21.0, 5.0),
                ]),
            ],
            Self::Crosshair => &[
                Round((12.0, 12.0), (6.5, 6.5)),
                Line(&[(12.0, 2.0), (12.0, 9.0)]),
                Line(&[(12.0, 15.0), (12.0, 22.0)]),
                Line(&[(2.0, 12.0), (9.0, 12.0)]),
                Line(&[(15.0, 12.0), (22.0, 12.0)]),
            ],
            Self::ColorBox => &[
                Closed(&[(3.0, 3.0), (21.0, 3.0), (21.0, 14.5), (3.0, 14.5)]),
                Closed(&[(3.0, 18.0), (21.0, 18.0), (21.0, 21.5), (3.0, 21.5)]),
            ],
            Self::ColorWheel => &[
                Round((12.0, 12.0), (9.5, 9.5)),
                Closed(&[(8.0, 8.0), (16.0, 8.0), (16.0, 16.0), (8.0, 16.0)]),
            ],
            Self::ColorTriangle => {
                &[Round((12.0, 12.0), (9.5, 9.5)), Closed(&[(17.5, 12.0), (9.0, 17.0), (9.0, 7.0)])]
            }
            Self::Sliders => &[
                Line(&[(3.0, 6.0), (21.0, 6.0)]),
                Line(&[(3.0, 12.0), (21.0, 12.0)]),
                Line(&[(3.0, 18.0), (21.0, 18.0)]),
                Dot((8.0, 6.0), 2.6),
                Dot((16.0, 12.0), 2.6),
                Dot((10.5, 18.0), 2.6),
            ],
            Self::Mix => &[Round((8.5, 12.0), (6.0, 6.0)), Round((15.5, 12.0), (6.0, 6.0))],
            Self::Close => &[Line(&[(7.0, 7.0), (17.0, 17.0)]), Line(&[(17.0, 7.0), (7.0, 17.0)])],
            Self::New => &[
                Closed(&[(4.0, 4.0), (20.0, 4.0), (20.0, 20.0), (4.0, 20.0)]),
                Line(&[(12.0, 8.0), (12.0, 16.0)]),
                Line(&[(8.0, 12.0), (16.0, 12.0)]),
            ],
            Self::Copy => &[
                Closed(&[(8.5, 8.5), (20.5, 8.5), (20.5, 20.5), (8.5, 20.5)]),
                Line(&[(5.5, 15.5), (3.5, 15.5), (3.5, 3.5), (15.5, 3.5), (15.5, 5.5)]),
            ],
            Self::Bin => &[
                Line(&[(4.0, 6.5), (20.0, 6.5)]),
                Line(&[(9.0, 6.5), (9.0, 3.5), (15.0, 3.5), (15.0, 6.5)]),
                Line(&[(6.0, 6.5), (7.0, 20.5), (17.0, 20.5), (18.0, 6.5)]),
                Line(&[(10.0, 10.0), (10.0, 17.0)]),
                Line(&[(14.0, 10.0), (14.0, 17.0)]),
            ],
            Self::Up => &[
                Line(&[(12.0, 20.0), (12.0, 4.0)]),
                Line(&[(6.0, 10.0), (12.0, 4.0), (18.0, 10.0)]),
            ],
            Self::Down => &[
                Line(&[(12.0, 4.0), (12.0, 20.0)]),
                Line(&[(6.0, 14.0), (12.0, 20.0), (18.0, 14.0)]),
            ],
            Self::MergeDown => &[
                Line(&[(12.0, 3.0), (12.0, 14.0)]),
                Line(&[(7.0, 9.5), (12.0, 14.5), (17.0, 9.5)]),
                Closed(&[(3.5, 17.5), (20.5, 17.5), (20.5, 21.0), (3.5, 21.0)]),
            ],
            Self::Lock => &[
                Closed(&[(5.0, 11.0), (19.0, 11.0), (19.0, 21.0), (5.0, 21.0)]),
                Line(&[
                    (8.0, 11.0),
                    (8.0, 7.0),
                    (9.2, 4.3),
                    (12.0, 3.0),
                    (14.8, 4.3),
                    (16.0, 7.0),
                    (16.0, 11.0),
                ]),
                Dot((12.0, 16.0), 1.7),
            ],
            Self::Clip => &[
                Line(&[(19.0, 5.0), (7.0, 5.0), (7.0, 14.0)]),
                Line(&[(3.0, 10.5), (7.0, 14.5), (11.0, 10.5)]),
                Closed(&[(3.5, 17.5), (20.5, 17.5), (20.5, 21.0), (3.5, 21.0)]),
            ],
            Self::Eye => &[
                Closed(&[
                    (2.0, 12.0),
                    (5.0, 8.5),
                    (8.5, 6.5),
                    (12.0, 6.0),
                    (15.5, 6.5),
                    (19.0, 8.5),
                    (22.0, 12.0),
                    (19.0, 15.5),
                    (15.5, 17.5),
                    (12.0, 18.0),
                    (8.5, 17.5),
                    (5.0, 15.5),
                ]),
                Dot((12.0, 12.0), 3.0),
            ],
        }
    }

    pub fn paint(self, painter: &Painter, place: Rect, color: Color32) {
        let scale = place.width() / 24.0;
        let at = |(x, y): At| place.min + vec2(x, y) * scale;
        let all = |points: &[At]| points.iter().map(|&point| at(point)).collect::<Vec<_>>();
        let line = Stroke::new((1.7 * scale).max(1.0), color);
        let dashes = |points: Vec<Pos2>| {
            painter.extend(Shape::dashed_line(&points, line, 3.2 * scale, 2.4 * scale));
        };
        for part in self.parts() {
            match part {
                Line(points) => drop(painter.add(Shape::line(all(points), line))),
                Closed(points) => drop(painter.add(Shape::closed_line(all(points), line))),
                Full(points) => {
                    painter.add(Shape::convex_polygon(all(points), color, Stroke::NONE));
                }
                Dashes(points) => dashes(all(points)),
                Round(middle, reach) => {
                    painter.add(Shape::closed_line(round(*middle, *reach).map(at).collect(), line));
                }
                RoundDashes(middle, reach) => {
                    let mut points: Vec<_> = round(*middle, *reach).map(at).collect();
                    points.push(points[0]);
                    dashes(points);
                }
                Dot(middle, radius) => {
                    painter.circle_filled(at(*middle), radius * scale, color);
                }
            }
        }
    }
}

fn round((x, y): At, (wide, high): At) -> impl Iterator<Item = At> {
    (0..32).map(move |i| {
        let (sin, cos) = (i as f32 / 32.0 * std::f32::consts::TAU).sin_cos();
        (x + wide * cos, y + high * sin)
    })
}

/// What a button looks like that has a picture instead of a word.
#[derive(Clone, Copy)]
pub struct Look {
    pub on: bool,
    pub chosen: bool,
}

pub const PLAIN: Look = Look { on: true, chosen: false };

pub fn chosen(chosen: bool) -> Look {
    Look { on: true, chosen }
}

pub fn when(on: bool) -> Look {
    Look { on, chosen: false }
}

const SIDE: f32 = 17.0;

/// A button with a picture. Its name and the help are shown when the pointer rests on it.
pub fn button(ui: &mut Ui, look: Look, icon: Icon, name: &str, help: &str) -> Response {
    let (response, color) = empty(ui, look, vec2(26.0, 22.0), name, help);
    let place = Rect::from_center_size(response.rect.center(), Vec2::splat(SIDE));
    icon.paint(ui.painter(), place, color);
    response
}

/// Whether something is seen: the eye is pale if not.
pub fn eye(ui: &mut Ui, shown: bool, help: &str) -> Response {
    let (response, color) = empty(ui, PLAIN, vec2(22.0, 20.0), "Visible", help);
    let place = Rect::from_center_size(response.rect.center(), Vec2::splat(SIDE));
    if shown {
        Icon::Eye.paint(ui.painter(), place, color);
    } else {
        ui.painter().circle_filled(place.center(), 1.5, color.gamma_multiply(0.5));
    }
    response
}

/// A button with a line that the brush has painted.
pub fn brush_button(ui: &mut Ui, look: Look, brush: Brush, name: &str, help: &str) -> Response {
    let (response, color) = empty(ui, look, vec2(38.0, 22.0), name, help);
    paint_brush(ui, response.rect.shrink2(vec2(2.0, 1.0)), brush, color);
    response
}

/// How wide a brush is in a list of them.
pub const CELL: f32 = 72.0;

/// The line of a brush with its name under it.
pub fn brush_cell(ui: &mut Ui, look: Look, brush: Brush, name: &str) -> Response {
    let (response, color) = empty(ui, look, vec2(CELL, 46.0), name, "");
    let (above, under) = response.rect.shrink(3.0).split_top_bottom_at_fraction(0.6);
    paint_brush(ui, above, brush, color);
    let mut text = egui::text::LayoutJob::simple_singleline(
        name.to_owned(),
        egui::TextStyle::Small.resolve(ui.style()),
        color,
    );
    text.wrap = egui::text::TextWrapping::truncate_at_width(under.width());
    let text = ui.painter().layout_job(text);
    let at = under.center() - text.size() / 2.0;
    ui.painter().galley(at, text, color);
    response
}

/// The button without what is on it, and the color for that.
fn empty(ui: &mut Ui, look: Look, size: Vec2, name: &str, help: &str) -> (Response, Color32) {
    let sense = if look.on { Sense::click() } else { Sense::hover() };
    let (place, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| {
        WidgetInfo::selected(egui::Role::Button, look.on, look.chosen, name.to_owned())
    });
    #[cfg(test)]
    note_name(ui, name, place);
    let visuals = ui.style().interact_selectable(&response, look.chosen);
    if look.on && (look.chosen || response.hovered() || response.has_focus()) {
        let round = visuals.corner_radius;
        ui.painter().rect(
            place,
            round,
            visuals.weak_bg_fill,
            visuals.bg_stroke,
            StrokeKind::Inside,
        );
    }
    let color = if look.on { visuals.text_color() } else { ui.visuals().weak_text_color() };
    let color = if look.on { color } else { color.gamma_multiply(0.5) };
    let help = help.to_owned();
    let name = name.to_owned();
    let response = response.on_hover_ui(move |ui| {
        ui.strong(name);
        if !help.is_empty() {
            ui.label(help);
        }
    });
    (response, color)
}

/// The tests find a button by its name.
#[cfg(test)]
pub fn note_name(ui: &Ui, name: &str, place: Rect) {
    ui.data_mut(|data| {
        let names: &mut Vec<(String, Rect)> = data.get_temp_mut_or_default(Id::NULL);
        names.push((name.to_owned(), place));
    });
}

/// Lines that brushes have painted, so none is painted twice.
#[derive(Default)]
struct Painted(Vec<(Kind, Recipe, [u32; 2], TextureHandle)>);

/// More than anybody has brushes. If there are more, they begin again.
const MOST: usize = 400;

pub fn paint_brush(ui: &Ui, place: Rect, brush: Brush, color: Color32) {
    let scale = ui.pixels_per_point();
    let size = [place.width(), place.height()].map(|side| (side * scale).round().max(1.0) as u32);
    // The recipe only counts for brushes of the user.
    let recipe = if brush.kind == Kind::Own { brush.recipe } else { Recipe::NEW };
    let painted = ui.data_mut(|data| {
        data.get_temp_mut_or_default::<Arc<Mutex<Painted>>>(Id::unique("painted brushes")).clone()
    });
    let mut painted = lock(&painted);
    let there = painted
        .0
        .iter()
        .find(|(kind, known, wide, _)| *kind == brush.kind && *known == recipe && *wide == size);
    let picture = there.map(|(.., picture)| picture.id()).unwrap_or_else(|| {
        let image = draw_line(brush.kind, recipe, 0.62, size);
        let picture = ui.load_texture("a brush", image, TextureOptions::LINEAR);
        let id = picture.id();
        if painted.0.len() >= MOST {
            painted.0.clear();
        }
        painted.0.push((brush.kind, recipe, size, picture));
        id
    });
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter().image(picture, place, whole, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_soft_brush_looks_softer_than_ink() {
        let strong = |kind| {
            let image = draw_line(kind, Recipe::NEW, 0.62, [76, 44]);
            let all = image.pixels().iter().map(|pixel| pixel.a());
            let (some, full) =
                (all.clone().filter(|&a| a > 20).count(), all.filter(|&a| a > 240).count());
            assert!(some > 300, "{kind:?} can be seen: {some}");
            full as f32 / some as f32
        };
        assert!(strong(Kind::Ink) > 0.7);
        assert!(strong(Kind::Soft) < strong(Kind::Ink) * 0.7);
    }
}
