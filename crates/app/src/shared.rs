//! What the threads know together. Each part is locked only for a moment.
//!
//! - The **window** thread takes what the hand does and passes it on. It never waits.
//! - The **painter** has the drawing and puts strokes on it.
//! - The **panels** thread makes the buttons and texts.
//! - The **display** puts the newest of everything on the screen.
//! - The **files** thread saves and opens.

use std::collections::BTreeMap;
use std::sync::mpsc::Sender;
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use brush::{Brush, Kind};
use canvas::{Adjust, Alike, Folder, LayerInfo, Patch};
use render::{FrameRate, FrameStats, Lifted, PanelPicture, Part, SelectionPicture};

use crate::cropping::Frame;
use crate::docks;
use crate::menus;
use crate::motion::Motion;
use crate::panel_thread::PanelEvent;
use crate::shelf::OwnBrush;
use crate::shortcuts::Shortcuts;

#[derive(Default)]
pub struct Shared {
    pub bell: Bell,
    pub show: Mutex<Show>,
    pub fresh: Mutex<Fresh>,
    pub panels: Mutex<PanelNews>,
    pub settings: Mutex<Settings>,
    /// The brushes that the user made.
    pub shelf: Mutex<Vec<OwnBrush>>,
    /// Which key does what.
    pub keys: Mutex<Shortcuts>,
    pub status: Mutex<Status>,
    /// The way to the panels thread, once it runs.
    pub to_panels: OnceLock<Sender<PanelEvent>>,
}

impl Shared {
    /// Something changed that the panels show.
    pub fn refresh_panels(&self) {
        self.to_panels(PanelEvent::Refresh);
    }

    pub fn to_panels(&self, event: PanelEvent) {
        if let Some(panels) = self.to_panels.get() {
            // If they are gone, Drawer is closing.
            let _ = panels.send(event);
        }
    }

    /// A short message for the user.
    pub fn note(&self, text: impl Into<String>) {
        lock(&self.status).note = Some(Note::new(text));
        self.refresh_panels();
    }
}

/// A thread that stopped with an error leaves its lock behind. What is in it still counts.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Where the small window with the whole drawing is: left, top, right and bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thumbnail {
    pub whole: [f64; 4],
    /// Only the part that shows the drawing.
    pub hole: [f64; 4],
}

/// How the drawing is shown.
pub struct Show {
    pub motion: Motion,
    /// In pixels of the screen, as all places here.
    pub window: [u32; 2],
    /// Pixels of the screen for one point. 2 means that everything is shown twice as big.
    pub scale: f64,
    pub screen_hz: Option<f64>,
    /// The space between the panels: left, top, right, bottom.
    pub region: [f64; 4],
    /// Where the thumbnail lies over it, with its edge.
    pub thumbnail: Option<Thumbnail>,
    /// Where panels lie over it.
    pub over: Vec<[f64; 4]>,
    /// Something lies over the drawing, such as a question.
    pub covered: bool,
    /// Somebody writes into a field.
    pub typing: bool,
    pub pointer: Option<[f64; 2]>,
    /// While `Alt` is down, a click takes a color from the drawing.
    pub picking: bool,
    /// The hand moves the drawing, and doesn't draw.
    pub moving: bool,
    /// Whether the drawing should go on filling the window.
    pub fitted: bool,
    pub size: [u32; 2],
    pub paper: [u8; 3],
    /// What the hand moves, scales or turns.
    pub lifted: Option<Lifted>,
    /// What stays when the drawing is cropped.
    pub crop: Option<Frame>,
    /// The line around a selection while the hand makes it, in pixels of the drawing.
    pub outline: Vec<[f64; 2]>,
    /// Somebody wants to have the next picture.
    #[cfg(test)]
    pub copy: Option<std::sync::mpsc::Sender<Vec<u8>>>,
    /// How hard the pen pressed the last time, before the hand is counted in. `None`: no pen that
    /// knows pressure was ever here.
    pub pen: Option<f32>,
}

impl Default for Show {
    fn default() -> Self {
        Self {
            motion: Motion::new(),
            window: [1, 1],
            scale: 1.0,
            screen_hz: None,
            region: [0.0, 0.0, 1.0, 1.0],
            thumbnail: None,
            over: Vec::new(),
            covered: false,
            typing: false,
            pointer: None,
            picking: false,
            moving: false,
            fitted: true,
            size: [1, 1],
            paper: [255; 3],
            lifted: None,
            crop: None,
            outline: Vec::new(),
            #[cfg(test)]
            copy: None,
            pen: None,
        }
    }
}

impl Show {
    pub fn window(&self) -> [f64; 2] {
        self.window.map(f64::from)
    }

    pub fn over_canvas(&self, [x, y]: [f64; 2]) -> bool {
        let inside = |[left, top, right, bottom]: [f64; 4]| {
            (left..right).contains(&x) && (top..bottom).contains(&y)
        };
        let beside = self.thumbnail.is_none_or(|thumbnail| !inside(thumbnail.whole));
        let beside = beside && !self.over.iter().any(|&place| inside(place));
        !self.covered && inside(self.region) && beside
    }

    /// Whether the hand only clicked, and shook a little on the way between these places of the
    /// drawing.
    pub fn is_click(&self, from: [f64; 2], to: [f64; 2]) -> bool {
        let view = self.motion.view();
        let [from, to] = [from, to].map(|place| view.to_window(place, self.window()));
        (to[0] - from[0]).hypot(to[1] - from[1]) < SHAKE * self.scale
    }

    /// After the window or the panels changed.
    pub fn refit(&mut self) {
        if self.fitted {
            let (window, mirrored) = (self.window(), self.motion.view().mirrored);
            let view = crate::motion::fit(self.size, self.region, window, mirrored);
            self.motion.jump(view, window);
        }
    }
}

/// New pixels, from the painter to the display.
#[derive(Default)]
pub struct Fresh {
    pub started: Option<[u32; 2]>,
    /// See `News::lift` and `News::selection`.
    pub lift: Option<Option<([u32; 2], [bool; 2])>>,
    pub selection: Option<Option<SelectionPicture>>,
    /// By picture, row and column. If a tile changes twice before it is shown, only the last one
    /// counts.
    pub patches: BTreeMap<(Part, [u32; 2]), Patch>,
    /// From now on something floats over the drawing, or not any more. That changes many tiles
    /// at once. Nothing new is shown until all of them are there, or it would flicker.
    pub floats: Option<bool>,
    /// When the hand made the newest part of the stroke in here.
    pub hand: Option<Instant>,
    /// More tiles will come without anybody doing something.
    pub more: bool,
    /// How long the painter was busy.
    pub painted: Duration,
}

impl Fresh {
    /// Everything was taken, and nothing more will come by itself.
    pub fn is_over(&self) -> bool {
        self.patches.is_empty()
            && !self.more
            && self.floats.is_none()
            && self.lift.is_none()
            && self.selection.is_none()
    }
}

#[derive(Default)]
pub struct PanelNews {
    pub picture: std::sync::Arc<PanelPicture>,
    /// The hole in it for the thumbnail, in pixels of the screen.
    pub thumbnail: Option<[f64; 4]>,
    pub textures: Vec<egui::TexturesDelta>,
}

/// What the hand does with the drawing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Draw,
    Fill,
    /// These make selections.
    Box,
    Ellipse,
    Lasso,
    /// Corner after corner, with straight lines between them.
    Polygon,
    /// As if with a brush.
    Paint,
    Wand,
    /// Moves, scales and turns.
    Move,
    /// Brightness and colors.
    Adjust,
    Crop,
}

impl Tool {
    /// Has to be ended, with or without what it did.
    pub fn has_end(self) -> bool {
        matches!(self, Self::Move | Self::Adjust | Self::Crop)
    }
}

/// What is seen at the pointer while a brush is in the hand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crosshair {
    /// A circle as big as the brush.
    pub ring: bool,
    pub middle: Middle,
    /// How big the open cross is, in points. A dot is a third of it.
    pub size: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Middle {
    /// The cross of the system, which is as quick as the pointer itself.
    Cross,
    /// These are drawn by Drawer.
    OpenCross,
    DottedCross,
    ThinCross,
    Slanted,
    Circle,
    Square,
    Arrow,
    Dot,
    Nothing,
}

impl Middle {
    pub const ALL: [Self; 10] = [
        Self::Cross,
        Self::OpenCross,
        Self::DottedCross,
        Self::ThinCross,
        Self::Slanted,
        Self::Circle,
        Self::Square,
        Self::Arrow,
        Self::Dot,
        Self::Nothing,
    ];

    /// The name in the file of the settings.
    pub fn name(self) -> &'static str {
        match self {
            Self::Cross => "cross",
            Self::OpenCross => "open cross",
            Self::DottedCross => "cross and dot",
            Self::ThinCross => "thin cross",
            Self::Slanted => "slanted cross",
            Self::Circle => "circle",
            Self::Square => "square",
            Self::Arrow => "arrow",
            Self::Dot => "dot",
            Self::Nothing => "nothing",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|middle| middle.name() == name)
    }
}

pub const CROSSHAIR_SIZES: std::ops::RangeInclusive<f32> = 6.0..=60.0;

/// What the user can choose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub tool: Tool,
    pub brush: Brush,
    /// Size and opacity of every other brush, first to draw, then to erase and to smudge.
    pub kept: [[(f32, f32); 5]; 3],
    /// The brush of the user that is used, or was the last time. 0 is none.
    pub own: u64,
    /// What is moved can be bent.
    pub warp: bool,
    /// The panel to make brushes is open.
    pub maker: bool,
    /// The panel with the layers is open.
    pub layers: bool,
    /// The panel with the color is open.
    pub colors: bool,
    pub picker: Picker,
    /// Below it are sliders, and mixes of two colors.
    pub color_sliders: Sliders,
    pub color_mixes: bool,
    /// All bars and panels are gone, and only the drawing is seen.
    pub alone: bool,
    /// The drawing is seen in black and white here. Only seen: its colors stay, and so do those
    /// that are picked, saved, copied and exported.
    pub gray: bool,
    /// A small window shows the whole drawing.
    pub thumbnail: bool,
    /// That one is black and white. The big one is not asked.
    pub thumbnail_gray: bool,
    /// Where the user has put it: left, top, width and height in points.
    pub thumbnail_place: Option<[f32; 4]>,
    /// Where each of the other panels is, and how wide those at the sides are. See `docks.rs`.
    pub spots: [docks::Spot; 3],
    pub widths: [f32; 3],
    pub crosshair: Crosshair,
    /// The last colors that were used, the newest first.
    pub recent: [Option<[u8; 3]>; RECENT],
    /// The color that was used last, and the one before it.
    pub last_two: [Option<[u8; 3]>; 2],
    /// For filling, and for selecting by color.
    pub alike: Alike,
    /// By how many pixels the edge of a selection changes.
    pub edge: usize,
    /// How wide `Tool::Paint` selects, in pixels of the drawing.
    pub select_size: f32,
    /// What `Tool::Adjust` does.
    pub adjust: Adjust,
    pub frame_rate: FrameRate,
    /// Quick lines get thinner.
    pub speed_pressure: bool,
    /// The pen, from -1 for a light hand to 1 for a firm one.
    pub firmness: f32,
    /// The next click takes a color from the drawing.
    pub picking: bool,
    /// Draws all the time, to measure. Otherwise Drawer rests when nothing changes.
    pub keep_drawing: bool,
}

/// How far the hand can move in a click, in points.
const SHAKE: f64 = 4.0;

/// So many of the last colors are kept, in two rows.
pub const RECENT: usize = 14;

pub const SMALLEST_BRUSH: f32 = 1.0;
pub const BIGGEST_BRUSH: f32 = 2000.0;

impl Default for Settings {
    fn default() -> Self {
        Self {
            tool: Tool::Draw,
            brush: Brush::ink(12.0, [20, 20, 24]),
            kept: [
                [(12.0, 1.0), (120.0, 1.0), (60.0, 1.0), (10.0, 1.0), (30.0, 1.0)],
                [(40.0, 1.0); 5],
                [(40.0, 0.8); 5],
            ],
            own: 0,
            warp: false,
            maker: false,
            layers: true,
            colors: true,
            picker: Picker::Wheel,
            color_sliders: Sliders::None,
            color_mixes: false,
            alone: false,
            gray: false,
            thumbnail: false,
            thumbnail_gray: false,
            thumbnail_place: None,
            spots: docks::USUAL_SPOTS,
            widths: docks::USUAL_WIDTHS,
            crosshair: Crosshair { ring: true, middle: Middle::Cross, size: 16.0 },
            recent: [None; RECENT],
            last_two: [None; 2],
            alike: Alike { tolerance: 0.15, all_layers: true, gap: 8 },
            edge: 4,
            select_size: 60.0,
            adjust: Adjust::default(),
            frame_rate: FrameRate::MatchScreen,
            speed_pressure: false,
            firmness: 0.0,
            picking: false,
            keep_drawing: false,
        }
    }
}

impl Settings {
    /// Each brush, and each as an eraser or to smudge, has its own size and opacity.
    pub fn choose(&mut self, kind: Kind, erases: bool) {
        self.change_to(kind, erases, false);
    }

    /// Smudges with the brush that is there now, or draws with it again.
    pub fn smudge_or_draw(&mut self) {
        self.change_to(self.brush.kind, false, !self.brush.smudges);
    }

    fn change_to(&mut self, kind: Kind, erases: bool, smudges: bool) {
        let place = |erases, smudges| if smudges { 2 } else { usize::from(erases) };
        let now = self.brush;
        self.kept[place(now.erases, now.smudges)][now.kind as usize] = (now.size, now.opacity);
        let (size, opacity) = self.kept[place(erases, smudges)][kind as usize];
        self.brush = Brush { kind, size, opacity, erases, smudges, ..now };
        self.picking = false;
        self.tool = Tool::Draw;
    }

    /// Takes a brush of the user to draw with.
    pub fn choose_own(&mut self, own: &OwnBrush) {
        self.choose(Kind::Own, false);
        self.own = own.id;
        self.brush =
            Brush { size: own.size, opacity: own.opacity, recipe: own.recipe, ..self.brush };
    }

    /// Something is painted with this color. Returns whether that is news.
    pub fn uses(&mut self, color: [u8; 3]) -> bool {
        if self.last_two[0] != Some(color) {
            self.last_two = [Some(color), self.last_two[0]];
        }
        let place = self.recent.iter().position(|&old| old == Some(color));
        // In the first row it stays where the hand knows it. It moves up before it could be lost.
        if place.is_some_and(|place| place < RECENT / 2) {
            return false;
        }
        self.recent[..=place.unwrap_or(RECENT - 1)].rotate_right(1);
        self.recent[0] = Some(color);
        true
    }

    /// The pointer of the system would be in the way of what Drawer draws there itself.
    pub fn hides_pointer(&self) -> bool {
        self.tool == Tool::Draw && !self.picking && self.crosshair.middle != Middle::Cross
    }

    /// The color that was used before the one of now, so that two can take turns.
    pub fn color_before(&self) -> Option<[u8; 3]> {
        let used = self.last_two.iter().chain(&self.recent).flatten();
        used.copied().find(|&color| color != self.brush.color)
    }

    /// The brush that comes back after erasing or smudging.
    pub fn drawing_brush(mut self) -> Brush {
        self.choose(self.brush.kind, false);
        self.brush
    }
}

/// How a color is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picker {
    /// A box, and a bar with the hues.
    Box,
    /// A ring with the hues and a square in it.
    Wheel,
    /// The same with a triangle.
    Triangle,
}

impl Picker {
    pub const ALL: [Self; 3] = [Self::Box, Self::Wheel, Self::Triangle];

    pub fn name(self) -> &'static str {
        match self {
            Self::Box => "box",
            Self::Wheel => "wheel",
            Self::Triangle => "triangle",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sliders {
    None,
    /// Hue, strength and light.
    Hues,
    /// Red, green and blue.
    Rgb,
}

impl Sliders {
    pub const ALL: [Self; 3] = [Self::None, Self::Hues, Self::Rgb];

    pub fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Hues => "hues",
            Self::Rgb => "rgb",
        }
    }
}

/// Where a line ended, and how big the drawing was then.
pub type LineEnd = ([f64; 2], [u32; 2]);

/// Facts for the panels.
#[derive(Clone, Default)]
pub struct Status {
    pub stats: Option<FrameStats>,
    /// What draws.
    pub graphics: String,
    pub can_undo: bool,
    pub can_redo: bool,
    /// From the lowest to the highest.
    pub layers: Vec<LayerInfo>,
    pub folders: Vec<Folder>,
    pub active_layer: u32,
    /// All that are meant together, with the active one.
    pub chosen: Vec<u32>,
    pub has_selection: bool,
    /// Where the last line ended that is still there.
    pub last_end: Option<LineEnd>,
    /// The number of the drawing's state, see `History::state`.
    pub state: u64,
    /// How many jobs that can change the drawing the painter has finished.
    pub finished: u64,
    pub note: Option<Note>,
    pub question: Option<Question>,
}

impl Status {
    pub fn for_menus(&self, edge: usize) -> menus::Now {
        menus::Now {
            can_undo: self.can_undo,
            can_redo: self.can_redo,
            has_selection: self.has_selection,
            edge,
            asked: self.question.is_some(),
        }
    }
}

/// A short message that goes away by itself.
#[derive(Clone)]
pub struct Note {
    pub text: String,
    pub until: Instant,
}

impl Note {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), until: Instant::now() + Duration::from_secs(3) }
    }
}

/// Something that the user has to answer first.
#[derive(Clone, Debug, PartialEq)]
pub enum Question {
    /// The drawing is not saved. What would happen to it?
    Unsaved,
    NewSize([u32; 2]),
    /// How big should this drawing become?
    Resize([u32; 2]),
    /// How should the picture look that is made of the drawing?
    Export,
    /// A crash left this drawing behind, so many minutes ago.
    Recover {
        name: String,
        minutes: u64,
    },
    /// Which key should do what?
    Shortcuts,
    /// Which Drawer this is, where it keeps things, and whose work is in it.
    About {
        folder: String,
    },
    /// Somebody else had changed the file, so there are two now. These are their names.
    TwoVersions {
        yours: String,
        other: String,
    },
    /// Something did not work.
    Problem(String),
}

/// Drawer may close this much later.
const SHORT: Duration = Duration::from_millis(60);

/// Wakes the display.
#[derive(Default)]
pub struct Bell {
    state: Mutex<Rung>,
    sound: Condvar,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Rung {
    #[default]
    No,
    /// One new picture is enough.
    Once,
    /// The hand is moving, so more pictures will be needed right away.
    More,
    Quit,
}

impl Bell {
    pub fn ring(&self, how: Rung) {
        let mut state = lock(&self.state);
        *state = (*state).max(how);
        self.sound.notify_all();
    }

    /// What was rung since the last time.
    pub fn take(&self) -> Rung {
        let mut state = lock(&self.state);
        let rung = *state;
        if rung != Rung::Quit {
            *state = Rung::No;
        }
        rung
    }

    /// Drawer closes.
    pub fn is_over(&self) -> bool {
        *lock(&self.state) == Rung::Quit
    }

    /// Sleeps until somebody rings.
    pub fn wait(&self) {
        let state = lock(&self.state);
        drop(self.sound.wait_while(state, |state| *state == Rung::No));
    }

    /// Sleeps for a while, unless Drawer closes.
    pub fn sleep(&self, time: Duration) {
        // Listening to a bell with a time limit is only exact to 16 ms on Windows. That is much
        // too rough between two frames. Sleeping is exact to half a millisecond.
        if time < SHORT {
            std::thread::sleep(time);
            return;
        }
        let state = lock(&self.state);
        drop(self.sound.wait_timeout_while(state, time, |state| *state != Rung::Quit));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_naps_are_exact_and_quitting_ends_long_ones() {
        let bell = Bell::default();
        let begun = Instant::now();
        for _ in 0..50 {
            bell.sleep(Duration::from_millis(3));
        }
        // With the rough kind of waiting it would be 780 ms. A busy PC may be a bit late.
        let time = begun.elapsed();
        assert!((150..450).contains(&time.as_millis()), "{time:?}");
        bell.ring(Rung::Quit);
        let begun = Instant::now();
        bell.sleep(Duration::from_secs(5));
        assert!(begun.elapsed() < Duration::from_secs(1));
    }
}
