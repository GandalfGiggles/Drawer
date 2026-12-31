//! All threads together, with or without a window.

use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use render::{FrameRate, Screen};

use crate::options::Options;
use crate::panel_thread::{self, PanelEvent};
use crate::remember::{self, FILE};
use crate::shared::{Rung, Shared, lock};
use crate::shelf;
use crate::shortcuts::Shortcuts;
use crate::speed_test::SpeedTest;
use crate::studio::{Message, Studio, Tell};
use crate::{display, robot};

/// At most so much work is lost in a crash.
const AUTOSAVE: Duration = Duration::from_secs(15);

pub struct Crew {
    pub studio: Studio,
    display: JoinHandle<Screen>,
    panels: JoinHandle<()>,
    robot: Option<robot::Robot>,
    /// Stops when it is dropped.
    _clock: Option<Sender<()>>,
}

/// Says regularly that it is time for an autosave.
fn start_clock(tell: Tell) -> Sender<()> {
    let (sender, stop) = channel::<()>();
    std::thread::spawn(move || {
        while stop.recv_timeout(AUTOSAVE) == Err(RecvTimeoutError::Timeout) {
            tell(Message::Tick);
        }
    });
    sender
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
            let file = options.recovery.as_ref().map(|folder| folder.with_file_name(FILE));
            if let Some(text) = file.and_then(|file| std::fs::read_to_string(file).ok()) {
                remember::read(&text, &mut settings);
                *lock(&shared.keys) = Shortcuts::read(&text);
            }
            if options.frame_rate != FrameRate::MatchScreen {
                settings.frame_rate = options.frame_rate;
            }
            settings.choose(options.kind, false);
            if let Some(own) = options.own.as_deref().and_then(shelf::read_one) {
                settings.choose_own(&own);
            }
            settings.brush.size = options.brush.unwrap_or(settings.brush.size);
        }
        if let Some(folder) = &options.recovery {
            *lock(&shared.shelf) = shelf::read_all(&folder.with_file_name(shelf::FOLDER));
        }
        let mut studio = Studio::new(Arc::clone(&shared), tell, screen.max_side(), options);
        if let Some(path) = &options.open {
            studio.open_this(path.clone());
        }
        let test = options.speed_test.clone().map(|(file, length)| SpeedTest::new(file, length));
        let robot = test.is_some().then(|| robot::Robot::start(&shared, tell, options.tool));
        let panels = panel_thread::start(Arc::clone(&shared), Arc::clone(tell), context, first);
        let display = display::start(screen, shared, Arc::clone(tell), test, has_window);
        let clock = options.recovery.is_some().then(|| start_clock(Arc::clone(tell)));
        Self { studio, display, panels, robot, _clock: clock }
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
