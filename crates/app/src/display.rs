//! Puts the newest of everything on the screen, as often as wanted, and rests otherwise.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use render::{Effort, FrameMeter, FrameRate, Look, News, Pace, Ring, Screen};

use crate::shared::{Rung, Shared, lock};
use crate::speed_test::SpeedTest;
use crate::studio::{Alarm, Message, Tell};

/// After the last movement it goes on for a moment. That keeps the frames even while drawing,
/// also with a mouse that says less often where it is than the screen shows pictures.
const AFTERGLOW: Duration = Duration::from_millis(250);
/// How soon to look again whether a hidden window can be seen.
const LOOK_AGAIN: Duration = Duration::from_millis(100);
/// Tiles that are handed over in one frame. The rest comes with the next ones.
const MOST_PATCHES: usize = 80;
/// Without a screen, one is made up.
const NO_SCREEN: FrameRate = FrameRate::Fixed(180);

pub fn start(
    screen: Screen,
    shared: Arc<Shared>,
    tell: Tell,
    speed_test: Option<SpeedTest>,
    has_window: bool,
) -> JoinHandle<Screen> {
    let thread = std::thread::Builder::new().name("display".to_owned());
    let run = move || {
        let _alarm = Alarm::new(&tell, "display");
        lock(&shared.status).graphics = screen.describe();
        let (meter, pace) = Default::default();
        Display { screen, shared, tell, meter, pace, speed_test, has_window }.work()
    };
    thread.spawn(run).expect("threads can be started")
}

struct Display {
    screen: Screen,
    shared: Arc<Shared>,
    tell: Tell,
    meter: FrameMeter,
    pace: Pace,
    speed_test: Option<SpeedTest>,
    has_window: bool,
}

impl Display {
    fn work(mut self) -> Screen {
        let mut first = true;
        let mut more_until = Instant::now();
        // Something is left over from the last time.
        let mut owed = false;
        loop {
            let rung = self.shared.bell.take();
            let now = Instant::now();
            if rung == Rung::Quit {
                if !self.has_window {
                    self.last_picture();
                }
                return self.screen;
            }
            if rung == Rung::More {
                more_until = now + AFTERGLOW;
            }
            let (window, screen_hz, moving) = {
                let show = lock(&self.shared.show);
                (show.window, show.screen_hz, show.motion.is_moving())
            };
            let settings = *lock(&self.shared.settings);
            let steady =
                now < more_until || moving || settings.keep_drawing || self.speed_test.is_some();
            if window.contains(&0) || !(steady || owed || rung != Rung::No) {
                self.rest();
                self.shared.bell.wait();
                continue;
            }

            let rate = match settings.frame_rate {
                FrameRate::MatchScreen if !self.has_window => NO_SCREEN,
                rate => rate,
            };
            let begin = self.pace.next(now, rate, screen_hz);
            self.shared.bell.sleep(begin.saturating_duration_since(now));
            self.screen.resize(window);
            self.screen.set_frame_rate(rate, screen_hz);
            let Some(frame) = self.screen.begin() else {
                self.meter.pause();
                self.shared.bell.sleep(LOOK_AGAIN);
                owed = true;
                continue;
            };

            // From here on it is work. Before, it was waiting for the screen. Only now look what
            // is there, so that it is as new as can be.
            let begun = Instant::now();
            let look = self.look(begun);
            let (news, hand, brush, left) = self.news();
            owed = left;
            let picture = Arc::clone(&lock(&self.shared.panels).picture);
            self.screen.finish(frame, news, &look, &picture);
            let now = Instant::now();
            let lag = hand.map(|at| now.saturating_duration_since(at));
            let effort = Effort { work: now - begun, brush, lag };

            if first && picture.pixels_per_point > 0.0 {
                first = false;
                (self.tell)(Message::FirstPicture);
            }
            let gap = if steady {
                self.meter.frame(now, effort)
            } else {
                self.meter.pause();
                None
            };
            if let Some(test) = &mut self.speed_test {
                let done = (!self.has_window).then(|| {
                    self.screen.wait();
                    begun.elapsed()
                });
                if test.frame(now, gap, effort, done)
                    && let Some(test) = self.speed_test.take()
                {
                    let result = test.write(&self.about()).map_err(|problem| problem.to_string());
                    (self.tell)(Message::Stop(result));
                }
            }
            self.publish();
        }
    }

    /// So that a picture without a window shows everything.
    fn last_picture(&mut self) {
        let mut left = true;
        while left {
            let Some(frame) = self.screen.begin() else { return };
            let look = self.look(Instant::now());
            let (news, _, _, more) = self.news();
            left = more;
            let picture = Arc::clone(&lock(&self.shared.panels).picture);
            self.screen.finish(frame, news, &look, &picture);
        }
        self.screen.wait();
    }

    /// Nothing is drawn for a while.
    fn rest(&mut self) {
        self.meter.pause();
        self.publish();
    }

    fn publish(&self) {
        let stats = self.meter.stats();
        let mut status = lock(&self.shared.status);
        if status.stats != stats {
            status.stats = stats;
            drop(status);
            self.shared.refresh_panels();
        }
    }

    fn look(&self, now: Instant) -> Look {
        let settings = *lock(&self.shared.settings);
        let mut show = lock(&self.shared.show);
        let window = show.window();
        let moved = show.motion.is_moving();
        show.motion.advance(now, window);
        let view = show.motion.view();
        let radius = f64::from(settings.brush.size) / 2.0 * view.zoom;
        let line = show.scale.max(1.0);
        let ring = show
            .pointer
            .filter(|&place| show.over_canvas(place) && radius > 2.0 * line)
            .filter(|_| !(show.moving || show.picking || settings.picking))
            .map(|place| Ring {
                middle: place.map(|v| v as f32),
                radius: radius as f32,
                line: line as f32,
            });
        let look = Look { view, paper: show.paper, ring };
        drop(show);
        if moved {
            // The panels say how big it is now.
            self.shared.refresh_panels();
        }
        look
    }

    /// New pixels, when the hand made them, how long the brush needed, and whether there are
    /// more.
    fn news(&self) -> (News, Option<Instant>, Duration, bool) {
        let textures = std::mem::take(&mut lock(&self.shared.panels).textures);
        let mut fresh = lock(&self.shared.fresh);
        let mut patches = Vec::with_capacity(fresh.patches.len().min(MOST_PATCHES));
        while patches.len() < MOST_PATCHES
            && let Some(([row, column], patch)) = fresh.patches.pop_first()
        {
            patches.push(([column, row], patch));
        }
        let left = !fresh.patches.is_empty();
        let hand = if left { None } else { fresh.hand.take() };
        let painted = std::mem::take(&mut fresh.painted);
        (News { started: fresh.started.take(), patches, textures }, hand, painted, left)
    }

    fn about(&self) -> String {
        let show = lock(&self.shared.show);
        let settings = lock(&self.shared.settings);
        let [width, height] = self.screen.size();
        let hz = show.screen_hz.map_or("none".to_owned(), |hz| format!("{hz:.1} Hz"));
        format!(
            "graphics: {}\nwindow: {width}x{height}\nscreen: {hz}\ndrawing: {}x{}\nzoom: {:.2}\n\
             brush: {} px",
            self.screen.describe(),
            show.size[0],
            show.size[1],
            show.motion.view().zoom,
            settings.brush.size,
        )
    }
}
