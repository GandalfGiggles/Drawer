//! The panels around the canvas.

use render::{FrameRate, FrameStats};

pub struct Choices {
    pub frame_rate: FrameRate,
    /// Draws all the time, to measure. Otherwise Drawer rests when nothing changes.
    pub keep_drawing: bool,
}

pub struct Facts {
    pub stats: Option<FrameStats>,
    /// Refreshes of the screen that the window is on.
    pub screen_hz: Option<f64>,
    /// What draws.
    pub graphics: String,
}

pub fn show(ui: &mut egui::Ui, choices: &mut Choices, facts: &Facts) {
    egui::Panel::bottom("status").show(ui, |ui| {
        ui.horizontal(|ui| {
            // Always as wide, so nothing beside it jumps.
            ui.monospace(meter_text(facts.stats)).on_hover_text(&facts.graphics);
            ui.separator();
            ui.label("Frame rate");
            let screen = match facts.screen_hz {
                Some(hz) => format!("Match screen ({hz:.0} Hz)"),
                None => "Match screen".to_owned(),
            };
            ui.selectable_value(&mut choices.frame_rate, FrameRate::MatchScreen, screen);
            ui.selectable_value(&mut choices.frame_rate, FrameRate::Unlimited, "Unlimited");
            ui.separator();
            ui.checkbox(&mut choices.keep_drawing, "Keep drawing to measure")
                .on_hover_text("Off: Drawer rests when nothing changes, and the PC stays cool.");
        });
    });
}

fn meter_text(stats: Option<FrameStats>) -> String {
    match stats {
        Some(s) => format!(
            "{:>5.0} fps   slowest {:>5.1} ms   work {:>4.1} ms",
            s.fps, s.slowest_ms, s.work_ms
        ),
        None => format!("{:<43}", "resting"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_meter_is_always_as_wide() {
        let stats = |fps, slowest_ms, work_ms| Some(FrameStats { fps, slowest_ms, work_ms });
        let widths = [stats(160.0, 6.3, 0.4), stats(2400.0, 123.4, 12.3), None]
            .map(|s| meter_text(s).chars().count());
        assert_eq!(widths, [widths[0]; 3]);
    }

    /// A bar with a mouse, but without a window.
    struct Bar {
        context: egui::Context,
        choices: Choices,
        time: f64,
    }

    impl Bar {
        fn new() -> Self {
            let choices = Choices { frame_rate: FrameRate::MatchScreen, keep_drawing: true };
            Self { context: egui::Context::default(), choices, time: 0.0 }
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.006;
            let size = egui::vec2(1280.0, 800.0);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let stats = Some(FrameStats { fps: 160.0, slowest_ms: 6.8, work_ms: 0.9 });
            let facts = Facts { stats, screen_hz: Some(160.0), graphics: String::new() };
            let _ = self.context.run_ui(input, |ui| show(ui, &mut self.choices, &facts));
        }

        fn click(&mut self, x: f32) {
            let pos = egui::pos2(x, 788.0);
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(Vec::new());
            for event in [egui::Event::PointerMoved(pos), button(true), button(false)] {
                self.frame(vec![event]);
                for _ in 0..10 {
                    self.frame(Vec::new());
                }
            }
        }
    }

    #[test]
    fn every_choice_can_be_clicked() {
        let mut unlimited = 0;
        let mut resting = 0;
        for x in (0..1280).step_by(10) {
            let mut bar = Bar::new();
            bar.click(x as f32);
            unlimited += u32::from(bar.choices.frame_rate == FrameRate::Unlimited);
            resting += u32::from(!bar.choices.keep_drawing);
        }
        println!("places that chose unlimited: {unlimited}, resting: {resting}");
        assert!(unlimited >= 3, "Unlimited can't be clicked");
        assert!(resting >= 3, "Keep drawing can't be clicked");
    }

    #[test]
    fn a_choice_can_be_taken_back() {
        let mut bar = Bar::new();
        bar.choices.frame_rate = FrameRate::Unlimited;
        for x in (0..1280).step_by(10) {
            bar.click(x as f32);
            if bar.choices.frame_rate == FrameRate::MatchScreen {
                return;
            }
        }
        panic!("Match screen can't be clicked");
    }
}
