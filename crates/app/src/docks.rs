//! Where the panels are: at one of the sides of the window, or free over the drawing. Everybody can
//! put them where they want, make them bigger, close them and bring them back.
//!
//! All of it is in the settings, and egui remembers none of it. So it can be saved, and put back.

use egui::{
    Align2, Area, CursorIcon, FontId, Frame, Id, Order, Pos2, Rect, ScrollArea, Sense, Ui, Vec2,
    pos2, vec2,
};

use crate::colors::{self, Colors};
use crate::icons::{self, Icon};
use crate::layers;
use crate::maker::{self, Maker};
use crate::panels::Facts;
use crate::shared::{Picker, Settings, Sliders};
use crate::studio::Action;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Color,
    Layers,
    Brushes,
}

impl Panel {
    pub const ALL: [Self; 3] = [Self::Color, Self::Layers, Self::Brushes];

    pub fn name(self) -> &'static str {
        match self {
            Self::Color => "Color",
            Self::Layers => "Layers",
            Self::Brushes => "My brushes",
        }
    }

    pub fn is_open(self, settings: &Settings) -> bool {
        match self {
            Self::Color => settings.colors,
            Self::Layers => settings.layers,
            Self::Brushes => settings.maker,
        }
    }

    pub fn open(self, settings: &mut Settings, open: bool) {
        *match self {
            Self::Color => &mut settings.colors,
            Self::Layers => &mut settings.layers,
            Self::Brushes => &mut settings.maker,
        } = open;
    }

    /// How big it is when it is free for the first time.
    fn usual_size(self) -> Vec2 {
        match self {
            Self::Color => vec2(NARROW, 356.0),
            Self::Layers => vec2(NARROW, 340.0),
            Self::Brushes => vec2(BRUSHES, 520.0),
        }
    }

    fn smallest(self) -> Vec2 {
        vec2(self.usual_size().x, 130.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dock {
    Left,
    Right,
    Free,
}

impl Dock {
    pub const ALL: [Self; 3] = [Self::Left, Self::Right, Self::Free];

    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Free => "free",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub dock: Dock,
    /// Where it is when it is free: left, top, width and height in points.
    pub place: Option<[f32; 4]>,
}

/// One for each panel.
pub const USUAL_SPOTS: [Spot; 3] = [Spot { dock: Dock::Right, place: None }; 3];

/// How wide the panels at the sides are: color and layers on the left, on the right, and the
/// brushes.
pub const USUAL_WIDTHS: [f32; 3] = [NARROW, NARROW, BRUSHES];
/// The least and the most that they can be.
pub const WIDTHS: [std::ops::RangeInclusive<f32>; 3] =
    [NARROW..=WIDEST, NARROW..=WIDEST, BRUSHES..=WIDEST];

const NARROW: f32 = 212.0;
const BRUSHES: f32 = 272.0;
const WIDEST: f32 = 440.0;
/// Around what is in a free panel.
const MARGIN: f32 = 8.0;
/// Whoever lets go of a panel so close to a side means that side.
const CLOSE: f32 = 28.0;

/// A panel in the hand, and where in it the hand is.
type Carried = (Panel, Vec2);

fn carried() -> Id {
    Id::unique("panel in the hand")
}

fn free_part() -> Id {
    Id::unique("part of the window that is free")
}

/// What the panels need. They only borrow it.
pub struct Inside<'a> {
    pub maker: &'a mut Maker,
    pub colors: &'a mut Colors,
    pub actions: &'a mut Vec<Action>,
    pub facts: &'a Facts,
}

/// Shows all that are open. Returns where some lie over the drawing.
pub fn show(ui: &mut Ui, settings: &mut Settings, inside: &mut Inside) -> Vec<Rect> {
    let sign = carry(ui, settings);
    for (i, side) in [Dock::Left, Dock::Right].into_iter().enumerate() {
        let is_here = |panel: &Panel, settings: &Settings| {
            panel.is_open(settings) && settings.spots[*panel as usize].dock == side
        };
        let stack: Vec<_> = [Panel::Color, Panel::Layers]
            .into_iter()
            .filter(|panel| is_here(panel, settings))
            .collect();
        if !stack.is_empty() {
            column(ui, settings, side, i, |ui, settings| {
                // Both don't fit into a low window. Then they scroll together.
                if stack.contains(&Panel::Color) && ui.available_height() < needed(settings, &stack)
                {
                    ScrollArea::vertical().id_salt("low").show(ui, |ui| {
                        all_of(ui, &stack, settings, inside);
                    });
                } else {
                    all_of(ui, &stack, settings, inside);
                }
            });
        }
        if is_here(&Panel::Brushes, settings) {
            column(ui, settings, side, 2, |ui, settings| {
                all_of(ui, &[Panel::Brushes], settings, inside);
            });
        }
    }
    if !settings.maker {
        inside.maker.close(inside.actions);
    }
    let free = ui.available_rect_before_wrap();
    ui.data_mut(|data| data.insert_temp(free_part(), free));
    let over = Panel::ALL
        .into_iter()
        .filter(|panel| {
            panel.is_open(settings) && settings.spots[*panel as usize].dock == Dock::Free
        })
        .collect::<Vec<_>>();
    let over = over.into_iter().map(|panel| floating(ui, panel, free, settings, inside)).collect();
    if let Some(sign) = sign {
        // Where it would go.
        let color = ui.visuals().selection.bg_fill;
        let layer = egui::LayerId::new(Order::Foreground, Id::unique("side for a panel"));
        ui.layer_painter(layer).rect_filled(sign, 0.0, color);
    }
    over
}

/// How high the color is, with some space for the layers if they are below.
fn needed(settings: &Settings, stack: &[Panel]) -> f32 {
    let wheel = if settings.picker == Picker::Box { 0.0 } else { 60.0 + settings_wheel(settings) };
    let sliders = if settings.color_sliders == Sliders::None { 0.0 } else { 84.0 };
    let mixes = if settings.color_mixes { 24.0 } else { 0.0 };
    let layers = if stack.contains(&Panel::Layers) { 260.0 } else { 0.0 };
    265.0 + wheel + sliders + mixes + layers
}

/// How much bigger a wheel gets in a wide column.
fn settings_wheel(settings: &Settings) -> f32 {
    let side = usize::from(settings.spots[Panel::Color as usize].dock == Dock::Right);
    settings.widths[side] - NARROW
}

/// Follows the hand with the panel that is in it. Returns a sign at the side where it would stay.
fn carry(ui: &Ui, settings: &mut Settings) -> Option<Rect> {
    let (panel, hold) = ui.data(|data| data.get_temp::<Carried>(carried()))?;
    let whole = ui.max_rect();
    let free = ui.data(|data| data.get_temp::<Rect>(free_part())).unwrap_or(whole);
    let (hand, down) = ui.input(|input| (input.pointer.latest_pos(), input.pointer.any_down()));
    let spot = &mut settings.spots[panel as usize];
    let side = hand.and_then(|hand| {
        if hand.x > free.right() - CLOSE {
            Some(Dock::Right)
        } else if hand.x < free.left() + CLOSE {
            Some(Dock::Left)
        } else {
            None
        }
    });
    if let Some(hand) = hand {
        let size = spot.place.map_or(panel.usual_size(), |[_, _, wide, high]| vec2(wide, high));
        let corner = hand - hold;
        spot.place = Some([corner.x, corner.y, size.x, size.y]);
        spot.dock = Dock::Free;
    }
    if down {
        ui.set_cursor_icon(CursorIcon::Grabbing);
        let sign =
            |left: f32| Rect::from_min_size(pos2(left, free.top()), vec2(5.0, free.height()));
        return side.map(|side| match side {
            Dock::Left => sign(free.left()),
            _ => sign(free.right() - 5.0),
        });
    }
    spot.dock = side.unwrap_or(spot.dock);
    ui.data_mut(|data| data.remove::<Carried>(carried()));
    None
}

/// Panels at a side. Its inner edge can be pulled.
fn column(
    ui: &mut Ui,
    settings: &mut Settings,
    side: Dock,
    width: usize,
    add: impl FnOnce(&mut Ui, &mut Settings),
) {
    let id = ("column", side.name(), width);
    let panel = if side == Dock::Left { egui::Panel::left(id) } else { egui::Panel::right(id) };
    let panel = panel.resizable(false).exact_size(settings.widths[width]);
    let place = panel.show(ui, |ui| add(ui, settings)).response.rect;
    let edge = match side {
        Dock::Left => Rect::from_min_max(pos2(place.right() - 5.0, place.top()), place.max),
        _ => Rect::from_min_max(place.min, pos2(place.left() + 5.0, place.bottom())),
    };
    let edge = ui.interact(edge, Id::unique(("edge", id)), Sense::drag());
    if let Some(hand) = edge.interact_pointer_pos().filter(|_| edge.dragged()) {
        let wide = if side == Dock::Left { hand.x - place.left() } else { place.right() - hand.x };
        settings.widths[width] = wide.round().clamp(*WIDTHS[width].start(), *WIDTHS[width].end());
    }
    edge.on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal);
}

fn all_of(ui: &mut Ui, panels: &[Panel], settings: &mut Settings, inside: &mut Inside) {
    for (i, &panel) in panels.iter().enumerate() {
        if i > 0 {
            ui.separator();
        }
        let corner = ui.cursor().min - Vec2::splat(MARGIN);
        header(ui, panel, corner, settings);
        content(ui, panel, settings, inside);
    }
}

fn content(ui: &mut Ui, panel: Panel, settings: &mut Settings, inside: &mut Inside) {
    let Inside { maker, colors, actions, facts } = inside;
    ui.scope(|ui| match panel {
        Panel::Color => colors::show(ui, settings, colors),
        Panel::Layers => layers::show(ui, &facts.status, actions),
        Panel::Brushes => maker::show(ui, settings, maker, actions, &facts.shelf),
    });
}

/// The name. There one can take the panel, and close it. `corner` is where the panel begins.
fn header(ui: &mut Ui, panel: Panel, corner: Pos2, settings: &mut Settings) {
    let size = vec2(ui.available_width(), 22.0);
    let (place, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let color = ui.visuals().strong_text_color();
    let pale = ui.visuals().weak_text_color();
    for i in 0..6 {
        let [x, y] = [i % 2, i / 2].map(|step| step as f32 * 4.0);
        let dot = place.left_center() + vec2(2.0 + x, y - 4.0);
        ui.painter().circle_filled(dot, 1.0, pale);
    }
    let font = FontId::proportional(13.0);
    let at = place.left_center() + vec2(14.0, 0.0);
    ui.painter().text(at, Align2::LEFT_CENTER, panel.name(), font, color);

    let right = Rect::from_min_max(pos2(place.right() - 26.0, place.top()), place.max);
    let name = format!("Close {}", panel.name());
    let help = "The menu Panels brings it back";
    let mut end = ui.new_child(egui::UiBuilder::new().max_rect(right));
    if icons::button(&mut end, icons::PLAIN, Icon::Close, &name, help).clicked() {
        panel.open(settings, false);
        return;
    }
    let free = settings.spots[panel as usize].dock == Dock::Free;
    if response.drag_started() {
        let hand = ui.input(|input| input.pointer.press_origin());
        let hold = hand.map_or(Vec2::splat(MARGIN * 2.0), |hand| hand - corner);
        // The panel can be less wide when it is free.
        let hold = vec2(hold.x.min(panel.usual_size().x - 30.0), hold.y);
        ui.data_mut(|data| data.insert_temp::<Carried>(carried(), (panel, hold)));
        ui.request_repaint();
    } else if response.double_clicked() {
        settings.spots[panel as usize].dock = if free { Dock::Right } else { Dock::Free };
    }
    let help = if free {
        "Drag it anywhere, or to the left or right side to keep it there"
    } else {
        "Drag it out, or to the other side"
    };
    response.on_hover_cursor(CursorIcon::Grab).on_hover_text(help);
}

/// A panel over the drawing. Returns where it is, with an edge around it.
fn floating(
    ui: &mut Ui,
    panel: Panel,
    free: Rect,
    settings: &mut Settings,
    inside: &mut Inside,
) -> Rect {
    let spot = panel as usize;
    let usual = panel.usual_size();
    let step = spot as f32 * 28.0;
    let [left, top, wide, high] = settings.spots[spot].place.unwrap_or([
        free.right() - usual.x - 24.0 - step,
        free.top() + 24.0 + step,
        usual.x,
        usual.y,
    ]);
    // Always in the window, however small that is now.
    let least = panel.smallest();
    let size = vec2(
        wide.clamp(least.x, free.width().max(least.x)),
        high.clamp(least.y, free.height().max(least.y)),
    );
    let corner = pos2(
        left.min(free.right() - size.x).max(free.left()),
        top.min(free.bottom() - size.y).max(free.top()),
    );
    let place = Rect::from_min_size(corner, size);
    let id = Id::unique(("free panel", panel.name()));
    let area = Area::new(id).order(Order::Middle).constrain(false).movable(false);
    area.fixed_pos(corner).fade_in(false).show(ui, |ui| {
        ui.set_clip_rect(place.expand(1.0));
        let visuals = ui.visuals();
        let (fill, line) = (visuals.panel_fill, visuals.window_stroke);
        // What is beside the buttons does not go through to the drawing either.
        ui.allocate_rect(place, Sense::click());
        ui.painter().rect(place, 4.0, fill, line, egui::StrokeKind::Inside);
        let within = egui::UiBuilder::new().max_rect(place.shrink(MARGIN));
        ui.scope_builder(within, |ui| {
            Frame::NONE.show(ui, |ui| {
                header(ui, panel, corner, settings);
                ScrollArea::vertical().id_salt(panel.name()).auto_shrink(false).show(ui, |ui| {
                    content(ui, panel, settings, inside);
                });
            });
        });
        let [right, bottom] = [place.right(), place.bottom()];
        let edges = [
            (pos2(right - 5.0, place.top()), vec2(1.0, 0.0), CursorIcon::ResizeHorizontal),
            (pos2(place.left(), bottom - 5.0), vec2(0.0, 1.0), CursorIcon::ResizeVertical),
            (pos2(right - 12.0, bottom - 12.0), vec2(1.0, 1.0), CursorIcon::ResizeNwSe),
        ];
        for (i, (from, ways, cursor)) in edges.into_iter().enumerate() {
            let edge = Rect::from_min_max(from, place.max);
            let edge = ui.interact(edge, id.with(("edge", i)), Sense::drag());
            // From how big it was when the hand took it, so that nothing jumps.
            let begun = edge.id.with("begun");
            if edge.is_pointer_button_down_on() && !edge.dragged() || edge.drag_started() {
                ui.data_mut(|data| data.insert_temp(begun, size));
            }
            let origin = ui.input(|input| input.pointer.press_origin());
            let hand = edge.interact_pointer_pos().filter(|_| edge.dragged());
            if let Some((hand, origin)) = hand.zip(origin) {
                let before = ui.data(|data| data.get_temp::<Vec2>(begun)).unwrap_or(size);
                let most = free.max - corner;
                let new = (before + (hand - origin) * ways).max(least).min(most.max(least));
                settings.spots[spot].place = Some([corner.x, corner.y, new.x, new.y]);
            }
            edge.on_hover_and_drag_cursor(cursor);
        }
        for i in 1..=2 {
            let step = i as f32 * 4.0;
            let ends =
                [pos2(right - 2.0 - step, bottom - 3.0), pos2(right - 3.0, bottom - 2.0 - step)];
            ui.painter().line_segment(ends, ui.visuals().widgets.noninteractive.fg_stroke);
        }
    });
    place.expand(2.0)
}
