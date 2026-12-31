//! Puts the newest of everything on the screen, as often as wanted, and rests otherwise.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use canvas::Recolor;
use render::{
    Effort, FrameMeter, FrameRate, Lifted, Lines, Look, MarkShape, News, Pace, PanelPicture,
    PointerMark, Ring, Screen, Thumbnail,
};

use crate::shared::{Middle, Rung, Settings, Shared, Show, Tool, lock};
use crate::speed_test::SpeedTest;
use crate::studio::{Alarm, Message, Tell};
use crate::{cropping, placing, platform};

/// After the last movement it goes on for a moment. That keeps the frames even while drawing,
/// also with a mouse that says less often where it is than the screen shows pictures.
pub const AFTERGLOW: Duration = Duration::from_millis(250);
/// How soon to look again whether a hidden window can be seen.
const LOOK_AGAIN: Duration = Duration::from_millis(100);
/// The same on a Mac while it opens, because it gives the first picture only when the window is
/// there, and the user waits for that.
const LOOK_SOON: Duration = Duration::from_millis(5);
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
        platform::hurry();
        lock(&shared.status).graphics = screen.describe();
        let (meter, pace) = Default::default();
        let (lifted, recolor, floats) = (None, None, false);
        Display {
            screen,
            shared,
            tell,
            meter,
            pace,
            speed_test,
            has_window,
            lifted,
            recolor,
            floats,
        }
        .work()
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
    /// What the hand moves. It stays here until the drawing is ready without it.
    lifted: Option<Lifted>,
    /// The colors that it gets, if it is not moved but changed.
    recolor: Option<Recolor>,
    /// The graphics chip has it as a picture of its own now.
    floats: bool,
}

/// The ring as big as the brush, and what is in its middle, if Drawer has to draw that.
fn crosshair(show: &Show, settings: &Settings, radius: f64) -> (Option<Ring>, Option<PointerMark>) {
    let line = show.scale.max(1.0);
    let place = show
        .pointer
        .filter(|&place| {
            show.over_canvas(place) && matches!(settings.tool, Tool::Draw | Tool::Paint)
        })
        .filter(|_| !(show.moving || show.picking || settings.picking));
    let Some(place) = place else { return (None, None) };
    let mut chosen = settings.crosshair;
    if settings.tool == Tool::Paint {
        // How far it selects has to be seen always.
        (chosen.ring, chosen.middle) = (true, Middle::Cross);
    }
    let ring = (chosen.ring && radius > 2.0 * line).then(|| Ring {
        middle: place.map(|v| v as f32),
        radius: radius as f32,
        line: line as f32,
    });
    // A ring that is bigger than the window can't say where the hand is.
    let [wide, high] = show.window();
    let lost = ring.is_none() || radius > wide.min(high) / 2.0;
    let size = f64::from(chosen.size) * show.scale;
    let dot = (MarkShape::Dot, (size / 3.0).max(2.0 * line));
    let (shape, size) = match chosen.middle {
        Middle::Cross => return (ring, None),
        Middle::Nothing if !lost => return (ring, None),
        Middle::Dot | Middle::Nothing => dot,
        Middle::OpenCross => (MarkShape::OpenCross, size),
        Middle::DottedCross => (MarkShape::DottedCross, size),
        Middle::ThinCross => (MarkShape::ThinCross, size),
        Middle::Slanted => (MarkShape::Slanted, size),
        Middle::Circle => (MarkShape::Circle, size),
        Middle::Square => (MarkShape::Square, size),
        Middle::Arrow => (MarkShape::Arrow, size),
    };
    // Its lines fill whole pixels, or they would be gray and twice as wide.
    let thick = line.round();
    let half = if thick % 2.0 == 1.0 { 0.5 } else { 0.0 };
    let middle = place.map(|v| ((v - half).round() + half) as f32);
    let mark = PointerMark { shape, middle, size: size as f32, line: thick as f32 };
    (ring, Some(mark))
}

/// The line around what a round brush touches on its way.
fn swept(places: &[[f64; 2]], radius: f64) -> Vec<[f64; 2]> {
    let mut path: Vec<[f64; 2]> = Vec::with_capacity(places.len());
    for &place in places {
        let away = |last: &[f64; 2]| (place[0] - last[0]).hypot(place[1] - last[1]);
        if path.last().is_none_or(|last| away(last) > radius / 6.0) {
            path.push(place);
        }
    }
    let to = |from: [f64; 2], to: [f64; 2]| (to[1] - from[1]).atan2(to[0] - from[0]);
    let at = |[x, y]: [f64; 2], angle: f64| {
        let (sin, cos) = angle.sin_cos();
        [x + radius * cos, y + radius * sin]
    };
    // There on one side, around the end, and back on the other side.
    let mut around = Vec::new();
    for back in [false, true] {
        for two in path.windows(2) {
            let angle = to(two[0], two[1]) + std::f64::consts::FRAC_PI_2;
            around.extend([at(two[0], angle), at(two[1], angle)]);
        }
        let angle = match path[..] {
            [.., before, last] => to(before, last),
            _ if back => std::f64::consts::PI,
            _ => 0.0,
        };
        let steps = (0..=16).map(|i| std::f64::consts::PI * (0.5 - f64::from(i) / 16.0));
        around.extend(steps.map(|turn| at(path[path.len() - 1], angle + turn)));
        path.reverse();
    }
    around
}

/// The whole drawing in this part of the window, with a frame around what the window shows of it.
fn thumbnail(show: &Show, look: &Look, hole: [f64; 4], gray: bool) -> Option<Thumbnail> {
    let window = show.window();
    let side = |i: usize, value: f64| value.clamp(0.0, window[i % 2]).round() as u32;
    let [left, top, right, bottom] = [0, 1, 2, 3].map(|i| side(i, hole[i]));
    if left >= right || top >= bottom {
        return None;
    }
    let view = crate::motion::fit(show.size, hole, window, look.view.mirrored);
    let corners = |[left, top, right, bottom]: [f64; 4]| {
        [[left, top], [right, top], [right, bottom], [left, bottom]]
    };
    let [wide, high] = show.size.map(f64::from);
    let mut lines = Lines { width: show.scale.max(1.0) as f32, ..Default::default() };
    let seen = |place| {
        let [x, y] = look.view.to_window(place, window);
        let [left, top, right, bottom] = show.region;
        (left..=right).contains(&x) && (top..=bottom).contains(&y)
    };
    if !corners([0.0, 0.0, wide, high]).into_iter().all(seen) {
        let place = |place| view.to_window(look.view.to_canvas(place, window), window);
        let frame = corners(show.region).map(|corner| place(corner).map(|v| v as f32));
        lines.loops.push(frame.to_vec());
    }
    let look = Look { view, ring: None, mark: None, gray, ..*look };
    Some(Thumbnail { look, lines, part: [left, top, right - left, bottom - top] })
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
                let soon = first && cfg!(target_os = "macos");
                self.shared.bell.sleep(if soon { LOOK_SOON } else { LOOK_AGAIN });
                owed = true;
                continue;
            };

            // From here on it is work. Before, it was waiting for the screen. Only now look what
            // is there, so that it is as new as can be.
            let begun = Instant::now();
            self.change_over();
            let (look, lines) = self.look(begun);
            let (news, hand, brush, left) = self.news();
            owed = left;
            let (picture, thumbnail) = self.panels(&look);
            self.screen.finish(frame, news, &look, &lines, thumbnail.as_ref(), &picture);
            #[cfg(test)]
            if let Some(sender) = lock(&self.shared.show).copy.take()
                && let Some(colors) = self.screen.look()
            {
                let _ = sender.send(colors);
            }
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
            self.change_over();
            let (look, lines) = self.look(Instant::now());
            let (news, _, _, more) = self.news();
            left = more;
            let (picture, thumbnail) = self.panels(&look);
            self.screen.finish(frame, news, &look, &lines, thumbnail.as_ref(), &picture);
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

    /// Something begins to float, or stops. Until everything for that is there, the last picture
    /// stays on the screen.
    fn change_over(&mut self) {
        while let Some(floats) = {
            let fresh = lock(&self.shared.fresh);
            fresh.floats
        } {
            let (news, _, _, left) = self.drawing_news(true);
            let nothing = news.patches.is_empty();
            self.screen.bring(news);
            let mut fresh = lock(&self.shared.fresh);
            if fresh.floats == Some(floats) && !left && !fresh.more && fresh.patches.is_empty() {
                fresh.floats = None;
                self.floats = floats;
                return;
            }
            drop(fresh);
            if nothing {
                if self.shared.bell.is_over() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn look(&mut self, now: Instant) -> (Look, Lines) {
        let settings = *lock(&self.shared.settings);
        let mut show = lock(&self.shared.show);
        let window = show.window();
        let moved = show.motion.is_moving();
        show.motion.advance(now, window);
        let view = show.motion.view();
        let paints = settings.tool == Tool::Paint;
        let size = if paints { settings.select_size } else { settings.brush.size };
        let radius = f64::from(size) / 2.0 * view.zoom;
        let line = show.scale.max(1.0);
        let (ring, mark) = crosshair(&show, &settings, radius);
        self.lifted = show.lifted.or(self.lifted);
        let lifted = self.lifted.filter(|_| self.floats);
        if show.lifted.is_some() {
            self.recolor = (settings.tool == Tool::Adjust).then(|| settings.adjust.recolor());
        }
        let (recolor, crop) = (self.recolor, show.crop);
        let gray = settings.gray;
        let look = Look { view, paper: show.paper, ring, mark, lifted, recolor, crop, gray };
        let on_screen = |place: [f64; 2]| view.to_window(place, window).map(|v| v as f32);
        let mut lines = Lines { width: line as f32, ..Default::default() };
        if paints && !show.outline.is_empty() {
            let places = swept(&show.outline, f64::from(size) / 2.0);
            lines.loops.push(places.into_iter().map(on_screen).collect());
        } else if show.outline.len() > 1 {
            lines.loops.push(show.outline.iter().copied().map(on_screen).collect());
        }
        if let Some(frame) = crop {
            lines.loops.push(cropping::corners(frame).map(on_screen).to_vec());
            lines.handles = cropping::handles(frame).map(on_screen).to_vec();
        }
        if let Some(lifted) = show.lifted.as_ref().filter(|_| recolor.is_none()) {
            let placement = lifted.placement.settled(lifted.bounds);
            let (edge, between) = placing::outline(&Lifted { placement, ..*lifted });
            let all = |places: Vec<[f64; 2]>| places.into_iter().map(on_screen).collect();
            lines.loops.push(if placement.bend.is_none() {
                placement.corners(lifted.bounds).map(on_screen).to_vec()
            } else {
                all(edge)
            });
            if settings.warp {
                lines.open = between.into_iter().map(all).collect();
                lines.handles = placing::points(lifted).map(on_screen).to_vec();
            } else {
                lines.handles = placing::handles(lifted).map(|(_, p)| on_screen(p)).to_vec();
            }
        }
        drop(show);
        if moved {
            // The panels say how big it is now.
            self.shared.refresh_panels();
        }
        (look, lines)
    }

    /// The panels, and what is seen in the hole that they leave for the thumbnail.
    fn panels(&self, look: &Look) -> (Arc<PanelPicture>, Option<Thumbnail>) {
        let (picture, hole) = {
            let panels = lock(&self.shared.panels);
            (Arc::clone(&panels.picture), panels.thumbnail)
        };
        let gray = lock(&self.shared.settings).thumbnail_gray;
        let show = lock(&self.shared.show);
        let thumbnail = hole.and_then(|hole| thumbnail(&show, look, hole, gray));
        (picture, thumbnail)
    }

    /// New pixels, when the hand made them, how long the brush needed, and whether there are
    /// more.
    fn news(&mut self) -> (News, Option<Instant>, Duration, bool) {
        let (mut news, hand, painted, left) = self.drawing_news(false);
        news.textures = std::mem::take(&mut lock(&self.shared.panels).textures);
        (news, hand, painted, left)
    }

    /// Without the pictures for the panels. `all`: also what is a part of a change over.
    fn drawing_news(&mut self, all: bool) -> (News, Option<Instant>, Duration, bool) {
        let mut fresh = lock(&self.shared.fresh);
        // What came since `change_over` belongs together, and waits for the next picture. Nothing
        // may come between looking and taking, or half of it would be seen for a moment.
        if !all && fresh.floats.is_some() && !self.shared.bell.is_over() {
            return (News::default(), None, Duration::ZERO, true);
        }
        let mut patches = Vec::with_capacity(fresh.patches.len().min(MOST_PATCHES));
        while patches.len() < MOST_PATCHES
            && let Some(((part, [row, column]), patch)) = fresh.patches.pop_first()
        {
            patches.push((part, [column, row], patch));
        }
        let left = !fresh.patches.is_empty();
        let hand = if left { None } else { fresh.hand.take() };
        let painted = std::mem::take(&mut fresh.painted);
        let (started, lift) = (fresh.started.take(), fresh.lift.take());
        let selection = fresh.selection.take();
        drop(fresh);
        if started.is_some() {
            (self.floats, self.lifted) = (false, None);
        }
        let news = News { started, lift, selection, patches, textures: Vec::new() };
        (news, hand, painted, left)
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
