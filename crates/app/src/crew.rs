//! All threads together, with or without a window.

use std::sync::Arc;
use std::thread::JoinHandle;

use render::Screen;

use crate::options::Options;
use crate::panel_thread::{self, PanelEvent};
use crate::shared::{Rung, Shared, lock};
use crate::speed_test::SpeedTest;
use crate::studio::{Studio, Tell};
use crate::{display, robot};

pub struct Crew {
    pub studio: Studio,
    display: JoinHandle<Screen>,
    panels: JoinHandle<()>,
    robot: Option<robot::Robot>,
}

impl Crew {
    /// `first` is the first input of the panels. It says how big everything is.
    pub fn start(
        screen: Screen,
        options: &Options,
        tell: &Tell,
        context: egui::Context,
        first: egui::RawInput,
        has_window: bool,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        lock(&shared.show).window = screen.size();
        {
            let mut settings = lock(&shared.settings);
            settings.frame_rate = options.frame_rate;
            settings.brush.size = options.brush.unwrap_or(settings.brush.size);
        }
        let mut studio = Studio::new(Arc::clone(&shared), tell, screen.max_side(), options);
        if let Some(path) = &options.open {
            studio.open_this(path.clone());
        }
        let test = options.speed_test.clone().map(|(file, length)| SpeedTest::new(file, length));
        let robot = test.is_some().then(|| robot::Robot::start(&shared, tell));
        let panels = panel_thread::start(Arc::clone(&shared), Arc::clone(tell), context, first);
        let display = display::start(screen, shared, Arc::clone(tell), test, has_window);
        Self { studio, display, panels, robot }
    }

    pub fn shared(&self) -> &Arc<Shared> {
        &self.studio.shared
    }

    /// Ends every thread, but not before a save is finished.
    pub fn stop(self) -> Option<Screen> {
        let shared = Arc::clone(self.shared());
        drop(self.robot);
        self.studio.finish();
        shared.to_panels(PanelEvent::Close);
        let _ = self.panels.join();
        shared.bell.ring(Rung::Quit);
        self.display.join().ok()
    }
}
