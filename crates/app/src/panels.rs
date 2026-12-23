//! The panels around the canvas.

use brush::Kind;
use egui::containers::menu::{MenuButton, MenuConfig};
use egui::{Button, ComboBox, DragValue, Key, Modal, PopupCloseBehavior, Slider, Ui};
use render::{FrameRate, FrameStats};

use crate::keys::COMMAND;
use crate::maker::{self, Maker};
use crate::shared::{BIGGEST_BRUSH, Question, SMALLEST_BRUSH, Settings, Show, Status};
use crate::shelf::OwnBrush;
use crate::studio::{Action, Answer};

const FIXED_RATES: [u32; 6] = [60, 120, 144, 160, 180, 240];

pub struct Facts {
    pub status: Status,
    /// Refreshes of the screen that the window is on.
    pub screen_hz: Option<f64>,
    pub zoom: f64,
    pub angle: f64,
    pub size: [u32; 2],
    /// The pointer is over the canvas.
    pub over_canvas: bool,
    /// `Alt` is down, so a click takes a color.
    pub picking: bool,
    /// The hand moves the drawing.
    pub moving: bool,
    /// The brushes that the user made.
    pub shelf: Vec<OwnBrush>,
}

impl Facts {
    pub fn new(status: Status, show: &Show, shelf: Vec<OwnBrush>, over_canvas: bool) -> Self {
        let view = show.motion.view();
        Self {
            status,
            screen_hz: show.screen_hz,
            zoom: view.zoom,
            angle: view.angle,
            size: show.size,
            over_canvas,
            picking: show.picking,
            moving: show.moving,
            shelf,
        }
    }
}

pub fn show(
    ui: &mut Ui,
    settings: &mut Settings,
    maker: &mut Maker,
    actions: &mut Vec<Action>,
    facts: &Facts,
) {
    egui::Panel::top("tools").show(ui, |ui| {
        ui.horizontal_wrapped(|ui| tools(ui, settings, actions, facts));
    });
    egui::Panel::bottom("status").show(ui, |ui| {
        ui.horizontal(|ui| status(ui, settings, facts));
    });
    if settings.maker {
        egui::Panel::right("maker").resizable(false).show(ui, |ui| {
            maker::show(ui, settings, maker, actions, &facts.shelf);
        });
    }
    if let Some(question) = &facts.status.question {
        ask(ui, question, actions);
    } else if facts.moving {
        ui.set_cursor_icon(egui::CursorIcon::Grabbing);
    } else if facts.over_canvas && !egui::Popup::is_any_open(ui) {
        ui.set_cursor_icon(egui::CursorIcon::Crosshair);
    }
}

fn tools(ui: &mut Ui, settings: &mut Settings, actions: &mut Vec<Action>, facts: &Facts) {
    let mut button = |ui: &mut Ui, on: bool, text: &str, keys: &str, action: Action| {
        let help = format!("{COMMAND}+{keys}");
        if ui.add_enabled(on, Button::new(text)).on_hover_text(help).clicked() {
            actions.push(action);
        }
    };
    button(ui, true, "New", "N", Action::New);
    button(ui, true, "Open", "O", Action::Open);
    button(ui, true, "Save", "S", Action::Save);
    ui.separator();
    button(ui, facts.status.can_undo, "Undo", "Z", Action::Undo);
    button(ui, facts.status.can_redo, "Redo", "Shift+Z", Action::Redo);
    ui.separator();
    let brush = settings.brush;
    let mut picked = None;
    for (number, kind) in Kind::ALL.into_iter().enumerate() {
        let name = match kind {
            Kind::Ink => "Ink",
            Kind::Soft => "Soft",
            Kind::Textured => "Textured",
            Kind::Pencil => "Pencil",
            Kind::Own => "My brush",
        };
        let on = brush.kind == kind && !brush.erases;
        if ui.selectable_label(on, name).on_hover_text((number + 1).to_string()).clicked() {
            picked = Some(Action::Choose(kind));
        }
    }
    let own = brush.kind == Kind::Own && !brush.erases;
    if ui
        .selectable_label(own || settings.maker, "My brushes")
        .on_hover_text("Make brushes and choose one. 5 takes the one you had last.")
        .clicked()
    {
        settings.maker ^= true;
    }
    if ui
        .selectable_label(brush.erases, "Eraser")
        .on_hover_text("E, and once more to draw again. It erases with the brush you had.")
        .clicked()
    {
        picked = Some(Action::Eraser);
    }
    ui.color_edit_button_srgb(&mut settings.brush.color).on_hover_text("Color");
    if ui
        .selectable_label(settings.picking || facts.picking, "Pick")
        .on_hover_text("Take a color from the drawing: I and click, or hold Alt and click.")
        .clicked()
    {
        picked = Some(Action::Pick);
    }
    let size = Slider::new(&mut settings.brush.size, SMALLEST_BRUSH..=BIGGEST_BRUSH);
    ui.add(size.logarithmic(true).suffix(" px").max_decimals(0)).on_hover_text("Size: [ and ]");
    let mut percent_opacity = settings.brush.opacity * 100.0;
    let opacity = DragValue::new(&mut percent_opacity).range(1.0..=100.0).suffix("%");
    if ui.add(opacity.max_decimals(0)).on_hover_text("Opacity: drag, or click to type").changed() {
        settings.brush.opacity = percent_opacity / 100.0;
    }
    let stays = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    MenuButton::new("Pressure").config(stays).ui(ui, |ui| pressure(ui, settings));
    ui.separator();
    button(ui, true, "Fit", "0", Action::Fit);
    button(ui, true, "100%", "1", Action::FullSize);
    let degrees = facts.angle.to_degrees().rem_euclid(360.0).round() % 360.0;
    ui.label(format!("{}   {degrees:.0}\u{b0}", percent(facts.zoom)))
        .on_hover_text("Zoom: wheel\nTurn: Shift+wheel, or R and drag\nMove: Space and drag");
    actions.extend(picked);
}

fn pressure(ui: &mut Ui, settings: &mut Settings) {
    ui.label("Pen").on_hover_text(
        "Left: a light touch is enough. Right: you have to press harder.\n\
         In the middle: exactly what the tablet says.",
    );
    ui.horizontal(|ui| {
        ui.label("Light hand");
        ui.add(Slider::new(&mut settings.firmness, -1.0..=1.0).show_value(false));
        ui.label("Firm hand");
    });
    ui.separator();
    ui.label("Mouse");
    ui.checkbox(&mut settings.speed_pressure, "Thinner when quick")
        .on_hover_text("Makes up pressure from the speed of the mouse, so lines get thin ends.");
}

fn percent(zoom: f64) -> String {
    let percent = zoom * 100.0;
    if percent < 10.0 { format!("{percent:.1}%") } else { format!("{percent:.0}%") }
}

fn status(ui: &mut Ui, settings: &mut Settings, facts: &Facts) {
    // Always as wide, so nothing beside it jumps.
    ui.monospace(meter_text(facts.status.stats)).on_hover_text(format!(
        "work: making the picture. brush: drawing the line, at the same time.\n\
         lag: from the hand to the finished picture. The screen itself comes on top.\n{}",
        facts.status.graphics
    ));
    ui.separator();
    ui.label("Frame rate");
    frame_rate(ui, &mut settings.frame_rate, facts.screen_hz);
    ui.checkbox(&mut settings.keep_drawing, "Keep drawing to measure")
        .on_hover_text("Off: Drawer rests when nothing changes, and the computer stays cool.");
    ui.separator();
    ui.label(format!("{} \u{d7} {}", facts.size[0], facts.size[1]));
    if let Some(note) = &facts.status.note {
        let left = note.until.saturating_duration_since(std::time::Instant::now());
        if !left.is_zero() {
            ui.separator();
            ui.strong(&note.text);
            ui.request_repaint_after(left);
        }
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
    format!("{:<64}", text.unwrap_or_else(|| "resting".to_owned()))
}

/// Lies over everything until it is answered.
fn ask(ui: &mut Ui, question: &Question, actions: &mut Vec<Action>) {
    let (enter, escape) = ui.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    let mut answer = None;
    Modal::new(egui::Id::unique("question")).show(ui, |ui| {
        ui.set_width(330.0);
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
        ui.data_mut(|data| data.remove::<[u32; 2]>(egui::Id::unique("size of a new drawing")));
    }
    actions.extend(answer.map(Action::Answer));
}

#[cfg(test)]
mod tests {
    use brush::Shape;

    use super::*;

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

    /// The panels with a mouse, but without a window.
    struct Bar {
        context: egui::Context,
        settings: Settings,
        maker: Maker,
        shelf: Vec<OwnBrush>,
        actions: Vec<Action>,
        question: Option<Question>,
        time: f64,
    }

    impl Bar {
        fn new() -> Self {
            Self {
                context: egui::Context::default(),
                settings: Settings::default(),
                maker: Maker::default(),
                shelf: Vec::new(),
                actions: Vec::new(),
                question: None,
                time: 0.0,
            }
        }

        /// Returns every text and where it is.
        fn frame(&mut self, events: Vec<egui::Event>) -> Vec<(String, egui::Rect)> {
            self.time += 0.006;
            let size = egui::vec2(1280.0, 800.0);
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
                ..Default::default()
            };
            let shown = Show { screen_hz: Some(160.0), size: [4000, 3000], ..Default::default() };
            let facts = Facts::new(status, &shown, self.shelf.clone(), false);
            let mut actions = Vec::new();
            let output = self.context.run_ui(input, |ui| {
                actions.clear();
                show(ui, &mut self.settings, &mut self.maker, &mut actions, &facts);
            });
            self.actions.extend(actions);
            let mut texts = Vec::new();
            for shape in output.shapes {
                texts_in(&shape.shape, &mut texts);
            }
            texts
        }

        fn rest(&mut self) -> Vec<(String, egui::Rect)> {
            (0..12).map(|_| self.frame(Vec::new())).last().unwrap()
        }

        fn click(&mut self, text: &str) {
            let texts = self.rest();
            let place = texts.iter().find(|(there, _)| there == text);
            let pos = place.unwrap_or_else(|| panic!("no {text} in {texts:?}")).1.center();
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for event in [egui::Event::PointerMoved(pos), button(true), button(false)] {
                self.frame(vec![event]);
                self.rest();
            }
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
        for text in ["New", "Open", "Save", "Undo", "Redo", "Fit", "100%"] {
            bar.click(text);
        }
        // Redo is off, because there is nothing to repeat.
        let wanted =
            [Action::New, Action::Open, Action::Save, Action::Undo, Action::Fit, Action::FullSize];
        assert_eq!(bar.actions, wanted);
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
        bar.click("Clear");
        let Shape::Drawn(third) = bar.settings.brush.recipe.shape else { panic!("not drawn") };
        assert_eq!(paint(third), 0);

        bar.click("Make a copy");
        bar.click("Delete");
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
            (Question::Problem("Oh.".to_owned()), "OK", Answer::Cancel),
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
