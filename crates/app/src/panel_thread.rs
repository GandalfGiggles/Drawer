//! Runs the panels. However slow they are, a line never waits for them.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use render::PanelPicture;

use crate::colors::Colors;
use crate::maker::Maker;
use crate::panels::{self, Facts};
use crate::shared::{Rung, Shared, Tool, lock};
use crate::studio::{Alarm, Message, Tell};

/// Panels don't need to be quicker than any screen.
const LEAST_GAP: Duration = Duration::from_millis(4);

pub enum PanelEvent {
    Input(Box<egui::RawInput>),
    /// Something changed that they show.
    Refresh,
    Close,
}

pub fn context() -> egui::Context {
    let context = egui::Context::default();
    context.set_theme(egui::Theme::Dark);
    // These keys zoom the drawing.
    context.options_mut(|options| options.zoom_with_keyboard = false);
    #[cfg(target_os = "macos")]
    context.add_font_provider(Arc::new(crate::mac_letters::find));
    context
}

/// Starts with the first input, because it says how big everything is.
pub fn start(
    shared: Arc<Shared>,
    tell: Tell,
    context: egui::Context,
    first: egui::RawInput,
) -> JoinHandle<()> {
    let (sender, events): (Sender<PanelEvent>, _) = channel();
    let _ = shared.to_panels.set(sender);
    let thread = std::thread::Builder::new().name("panels".to_owned());
    let run = move || {
        let _alarm = Alarm::new(&tell, "panels");
        work(&shared, &tell, &context, &events, first);
    };
    thread.spawn(run).expect("threads can be started")
}

fn work(
    shared: &Shared,
    tell: &Tell,
    context: &egui::Context,
    events: &Receiver<PanelEvent>,
    mut input: egui::RawInput,
) {
    let begun = Instant::now();
    let mut memory = (Maker::default(), Colors::default());
    loop {
        let now = Instant::now();
        let repaint = run(shared, tell, context, &mut memory, input.take(), begun);
        input.time = None;
        // Until something happens, or it is time to go on with an animation.
        let event = match now.checked_add(repaint) {
            Some(until) => events.recv_timeout(until.saturating_duration_since(Instant::now())),
            None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let first = match event {
            Ok(event) => Some(event),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        // More can come until the next picture, then all of it counts together. This sleeps
        // because waiting for an event with a time limit is only exact to 16 ms on Windows.
        std::thread::sleep((now + LEAST_GAP).saturating_duration_since(Instant::now()));
        for event in first.into_iter().chain(events.try_iter()) {
            match event {
                PanelEvent::Input(newer) => input.append(*newer),
                PanelEvent::Refresh => {}
                PanelEvent::Close => return,
            }
        }
    }
}

/// Returns when the panels want to be drawn again.
fn run(
    shared: &Shared,
    tell: &Tell,
    context: &egui::Context,
    (maker, colors): &mut (Maker, Colors),
    mut input: egui::RawInput,
    begun: Instant,
) -> Duration {
    input.time = Some(begun.elapsed().as_secs_f64());
    let before = *lock(&shared.settings);
    let (facts, draws) = {
        let status = lock(&shared.status).clone();
        let (shelf, keys) = (lock(&shared.shelf).clone(), lock(&shared.keys).clone());
        let show = lock(&shared.show);
        let over = show.pointer.is_some_and(|place| show.over_canvas(place));
        let draws = input.events.iter().any(|event| match event {
            egui::Event::PointerButton { pos, pressed: true, .. } => {
                show.over_canvas([pos.x, pos.y].map(|v| f64::from(v) * show.scale))
            }
            _ => false,
        });
        (Facts::new(status, &show, shelf, keys, over), draws)
    };
    if draws {
        // Whoever draws doesn't write any more, and the next key is for the drawing. egui sees
        // that itself after a click, but not after a line.
        context.memory_mut(egui::Memory::stop_text_input);
    }
    let mut settings = before;
    let mut actions = Vec::new();
    let mut free = egui::Rect::NOTHING;
    let (mut thumbnail, mut over) = (None, Vec::new());
    let output = context.run_ui(input, |ui| {
        settings = before;
        actions.clear();
        (thumbnail, over) = panels::show(ui, &mut settings, maker, colors, &mut actions, &facts);
        free = ui.available_rect_before_wrap();
    });

    // Only what was changed here. A shortcut could have changed something else in the meantime.
    if settings != before {
        let mut now = lock(&shared.settings);
        if settings.brush.size != before.brush.size {
            now.brush.size = settings.brush.size;
        }
        if settings.brush.opacity != before.brush.opacity {
            now.brush.opacity = settings.brush.opacity;
        }
        if settings.brush.color != before.brush.color {
            now.brush.color = settings.brush.color;
        }
        if settings.brush.recipe != before.brush.recipe && now.own == before.own {
            now.brush.recipe = settings.brush.recipe;
        }
        now.maker ^= settings.maker != before.maker;
        now.layers ^= settings.layers != before.layers;
        now.colors ^= settings.colors != before.colors;
        if settings.alike != before.alike {
            now.alike = settings.alike;
        }
        if settings.edge != before.edge {
            now.edge = settings.edge;
        }
        if settings.picker != before.picker {
            now.picker = settings.picker;
        }
        if settings.color_sliders != before.color_sliders {
            now.color_sliders = settings.color_sliders;
        }
        now.color_mixes ^= settings.color_mixes != before.color_mixes;
        if settings.select_size != before.select_size {
            now.select_size = settings.select_size;
        }
        if settings.adjust != before.adjust && now.tool == Tool::Adjust {
            now.adjust = settings.adjust;
        }
        if settings.crosshair.middle != before.crosshair.middle {
            now.crosshair.middle = settings.crosshair.middle;
        }
        if settings.crosshair.size != before.crosshair.size {
            now.crosshair.size = settings.crosshair.size;
        }
        now.thumbnail ^= settings.thumbnail != before.thumbnail;
        now.thumbnail_gray ^= settings.thumbnail_gray != before.thumbnail_gray;
        if settings.thumbnail_place != before.thumbnail_place {
            now.thumbnail_place = settings.thumbnail_place;
        }
        for i in 0..3 {
            if settings.spots[i] != before.spots[i] {
                now.spots[i] = settings.spots[i];
            }
            if settings.widths[i] != before.widths[i] {
                now.widths[i] = settings.widths[i];
            }
        }
        now.crosshair.ring ^= settings.crosshair.ring != before.crosshair.ring;
        if settings.frame_rate != before.frame_rate {
            now.frame_rate = settings.frame_rate;
        }
        now.speed_pressure ^= settings.speed_pressure != before.speed_pressure;
        if settings.firmness != before.firmness {
            now.firmness = settings.firmness;
        }
        now.keep_drawing ^= settings.keep_drawing != before.keep_drawing;
    }

    let pixels_per_point = output.pixels_per_point;
    {
        let mut show = lock(&shared.show);
        show.covered = egui::Popup::is_any_open(context) || facts.status.question.is_some();
        show.typing = context.text_edit_focused();
        show.scale = f64::from(pixels_per_point);
        show.thumbnail = thumbnail;
        show.over = over.into_iter().map(|at| panels::sides(at, pixels_per_point)).collect();
        let region = panels::sides(free, pixels_per_point);
        if show.region != region && free.is_positive() {
            show.region = region;
            show.refit();
        }
    }
    let shapes = context.tessellate(output.shapes, pixels_per_point);
    {
        let mut news = lock(&shared.panels);
        news.picture = Arc::new(PanelPicture { shapes, pixels_per_point });
        news.thumbnail = thumbnail.map(|thumbnail| thumbnail.hole);
        news.textures.push(output.textures_delta);
    }
    shared.bell.ring(Rung::Once);
    tell(Message::Panels { output: Box::new(output.platform_output), actions });
    let view = output.viewport_output.get(&egui::ViewportId::ROOT);
    view.map_or(Duration::MAX, |view| view.repaint_delay)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinching_and_scrolling_with_cmd_never_zoom_the_panels() {
        let context = context();
        let command = egui::Modifiers::COMMAND;
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: command,
        };
        let scroll = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 300.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Trackpad,
            modifiers: command,
        };
        let events = vec![
            egui::Event::ModifiersChanged(command),
            egui::Event::Zoom(2.0),
            scroll,
            key(egui::Key::Plus),
        ];
        // What a change of the zoom would do shows only in the next pass.
        for events in [events, Vec::new()] {
            let input = egui::RawInput { events, ..Default::default() };
            let _ = context.run_ui(input, |_| {});
        }
        assert_eq!(context.zoom_factor(), 1.0);
    }
}
