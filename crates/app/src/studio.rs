//! What happens when the hand moves, a key is pressed or a thread has news. Needs no window, so
//! tests can use Drawer as a user would.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::Instant;

use brush::{Brush, Kind, Recipe};
use canvas::{Document, MAX_SIDE, View};
use input::{Pen, SpeedPressure, StrokePoint, feel};
use project::Desk;

use crate::files::{self, FileJob};
use crate::options::Options;
use crate::painter::{self, Job};
use crate::remember;
use crate::shared::{BIGGEST_BRUSH, Question, Rung, SMALLEST_BRUSH, Shared, lock};
use crate::shelf::{self, OwnBrush};

/// One step of the wheel.
const ZOOM_STEP: f64 = 1.2;
const TURN_STEP: f64 = std::f64::consts::PI / 12.0;

/// Sends news to the window thread.
pub type Tell = Arc<dyn Fn(Message) + Send + Sync>;

pub enum Message {
    /// The drawing changed, or what can be undone.
    Changed,
    Panels {
        output: Box<egui::PlatformOutput>,
        actions: Vec<Action>,
    },
    Saved {
        path: PathBuf,
        state: u64,
        result: Result<(), String>,
    },
    CopySaved {
        path: PathBuf,
        result: Result<(), String>,
    },
    Opened {
        path: PathBuf,
        result: Result<(Box<Document>, Desk), String>,
    },
    /// Chosen in the window of the system. `None`: the user did not want to.
    SaveTo(Option<PathBuf>),
    OpenFrom(Option<PathBuf>),
    FirstPicture,
    /// Time for an autosave.
    Tick,
    /// How an autosave went.
    Recovered(Result<(), String>),
    /// A brush of the user could not be written or deleted.
    BrushesNotKept(String),
    /// A crash left a drawing behind.
    Found {
        name: String,
        minutes: u64,
    },
    Restored {
        original: Option<PathBuf>,
        result: Result<(Box<Document>, Desk), String>,
    },
    /// A test moves the hand.
    Hand(Hand, Instant),
    /// Drawer can't go on, or a test is over.
    Stop(Result<(), String>),
}

/// Places are in pixels of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hand {
    Move([f64; 2]),
    Down,
    Up,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    New,
    Open,
    Save,
    SaveAs,
    SaveNumbered,
    Undo,
    Redo,
    Fit,
    FullSize,
    ZoomIn,
    ZoomOut,
    Smaller,
    Bigger,
    Choose(Kind),
    /// Brushes that the user made, by their number.
    ChooseOwn(u64),
    NewBrush,
    CopyBrush,
    NameBrush(u64, String),
    DeleteBrush(u64),
    /// Erases, or draws again.
    Eraser,
    Brush,
    /// The next click takes a color, or not any more.
    Pick,
    Answer(Answer),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    Save,
    DontSave,
    Cancel,
    Restore,
    Delete,
    Create([u32; 2]),
}

/// What only the window can do.
#[derive(Clone, Debug, PartialEq)]
pub enum Wish {
    AskWhereToSave { name: String },
    AskWhatToOpen,
    Close,
}

/// What comes after the drawing is safe.
#[derive(Clone, Debug, PartialEq)]
enum Then {
    Close,
    New,
    Open,
    OpenThis(PathBuf),
}

enum Hold {
    Nothing,
    /// With pressure made up from the speed, or without.
    Drawing(Option<SpeedPressure>),
    /// Takes colors from the drawing.
    Picking,
    Moving,
    Turning,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Button {
    Left,
    Middle,
}

/// Keys that change what the mouse does while they are down.
#[derive(Clone, Copy, Default)]
pub struct Held {
    pub space: bool,
    pub turn: bool,
    pub shift: bool,
    /// Takes a color.
    pub alt: bool,
}

pub struct Studio {
    pub shared: Arc<Shared>,
    painter: Sender<Job>,
    files: Sender<FileJob>,
    threads: Vec<JoinHandle<()>>,
    begun: Instant,
    /// The longest side that the graphics chip can show.
    max_side: u32,
    pub held: Held,
    hold: Hold,
    /// The pen, if it is one that points now.
    pen: Option<Pen>,
    pen_touches: bool,
    /// The settings as they are in their file.
    remembered: String,
    /// The brushes of the user as they are in their files.
    kept: Vec<OwnBrush>,
    /// The button that holds it.
    button: Button,
    path: Option<PathBuf>,
    /// How many jobs that can change the drawing the painter got.
    changes: u64,
    /// Whether anything was done with this drawing since it was opened or made.
    touched: bool,
    /// The state of the drawing that is in the file.
    saved_state: u64,
    saving: bool,
    /// The state of the drawing that is in the recovery file.
    autosaved: Option<u64>,
    then: Option<Then>,
    wishes: VecDeque<Wish>,
}

impl Studio {
    pub fn new(shared: Arc<Shared>, tell: &Tell, max_side: u32, options: &Options) -> Self {
        let (painter, first) =
            painter::start(Arc::clone(&shared), Arc::clone(tell), options.threads);
        let (files, second) = files::start(Arc::clone(tell), options.recovery.clone());
        let mut studio = Self {
            shared,
            painter,
            files,
            threads: vec![first, second],
            begun: Instant::now(),
            max_side: max_side.min(MAX_SIDE),
            held: Held::default(),
            hold: Hold::Nothing,
            pen: None,
            pen_touches: false,
            remembered: String::new(),
            kept: Vec::new(),
            button: Button::Left,
            path: None,
            changes: 0,
            touched: false,
            saved_state: 0,
            saving: false,
            autosaved: None,
            then: None,
            wishes: VecDeque::new(),
        };
        studio.remembered = remember::write(&lock(&studio.shared.settings));
        studio.kept.clone_from(&lock(&studio.shared.shelf));
        let [width, height] = options.canvas.map(|side| side.clamp(1, studio.max_side));
        let document = Document::new(width, height).expect("a possible size");
        studio.start(Box::new(document), None);
        studio
    }

    pub fn wish(&mut self) -> Option<Wish> {
        self.wishes.pop_front()
    }

    pub fn title(&self) -> String {
        let name = self.path.as_ref().and_then(|path| path.file_stem());
        let name = name.map_or("New drawing".into(), |name| name.to_string_lossy());
        let mark = if self.is_unsaved() { "\u{2022} " } else { "" };
        format!("{mark}{name} - Drawer")
    }

    /// The hand is doing something with the drawing.
    pub fn is_busy(&self) -> bool {
        !matches!(self.hold, Hold::Nothing)
    }

    pub fn is_unsaved(&self) -> bool {
        if matches!(self.hold, Hold::Drawing(_)) {
            return true;
        }
        let status = lock(&self.shared.status);
        // Whatever is not painted yet counts too.
        let painted = status.finished == self.changes;
        self.touched && !(painted && status.state == self.saved_state)
    }

    /// Lets everything finish that was begun, such as a save.
    pub fn finish(mut self) {
        self.remember();
        drop((self.painter, self.files));
        for thread in self.threads {
            let _ = thread.join();
        }
    }

    /// Keeps the settings and the brushes for the next start, if they changed.
    fn remember(&mut self) {
        self.put_back();
        let shelf = lock(&self.shared.shelf).clone();
        for brush in shelf.iter().filter(|brush| !self.kept.contains(brush)) {
            let _ = self.files.send(FileJob::KeepBrush(brush.clone()));
        }
        self.kept = shelf;
        let text = remember::write(&lock(&self.shared.settings));
        if text != self.remembered {
            let _ = self.files.send(FileJob::Remember(text.clone()));
            self.remembered = text;
        }
    }

    // The hand

    /// A pen is over or on this place of the window. Returns whether it began to touch it or
    /// stopped doing so.
    pub fn pen(&mut self, place: [f64; 2], pen: Pen, touches: bool, at: Instant) -> Option<bool> {
        self.pen = Some(pen);
        self.pointer(Some(place), at);
        if touches == self.pen_touches {
            return None;
        }
        self.pen_touches = touches;
        if touches {
            self.button_down(Button::Left, at);
        } else {
            self.button_up(Button::Left, at);
        }
        Some(touches)
    }

    /// The pen is too far away now. Returns whether it touched until now.
    pub fn pen_gone(&mut self, at: Instant) -> bool {
        let touched = std::mem::take(&mut self.pen_touches);
        if touched {
            self.button_up(Button::Left, at);
        }
        self.pen = None;
        self.pointer(None, at);
        touched
    }

    /// The mouse moved, or left. While a pen is there, only the pen counts.
    pub fn mouse(&mut self, place: Option<[f64; 2]>, at: Instant) {
        if self.pen_touches || (self.pen.is_some() && place.is_none()) {
            return;
        }
        self.pen = None;
        self.pointer(place, at);
    }

    /// The pointer is at this place of the window, or left it.
    fn pointer(&mut self, place: Option<[f64; 2]>, at: Instant) {
        let firmness = lock(&self.shared.settings).firmness;
        let mut show = lock(&self.shared.show);
        let before = std::mem::replace(&mut show.pointer, place);
        let (Some(place), window) = (place, show.window()) else {
            drop(show);
            self.shared.bell.ring(Rung::Once);
            return;
        };
        match &mut self.hold {
            Hold::Nothing => {}
            Hold::Drawing(speed) => {
                let pressure = speed.as_mut().map(|speed| {
                    let [x, y] = place.map(|v| v / show.scale);
                    speed.next(x, y, seconds(self.begun, at))
                });
                let point =
                    stroke_point(&show.motion.view(), place, window, at, self.begun, pressure);
                let point = with_pen(point, self.pen, firmness);
                let _ = self.painter.send(Job::Move { point, at });
            }
            Hold::Picking => {
                let _ = self.painter.send(Job::Pick(show.motion.view().to_canvas(place, window)));
            }
            Hold::Moving => {
                if let Some(before) = before {
                    show.motion.drag([place[0] - before[0], place[1] - before[1]], window);
                }
            }
            Hold::Turning => {
                if let Some(before) = before {
                    let around = middle(show.region);
                    let angle =
                        |place: [f64; 2]| (place[1] - around[1]).atan2(place[0] - around[0]);
                    show.motion.twist(angle(place) - angle(before), around, window);
                }
            }
        }
        drop(show);
        // The painter rings by itself when the line is ready.
        if !matches!(self.hold, Hold::Drawing(_)) {
            self.shared.bell.ring(Rung::More);
        }
    }

    /// Returns whether the click was for the drawing. Otherwise it was for the panels.
    pub fn button_down(&mut self, button: Button, at: Instant) -> bool {
        let mut show = lock(&self.shared.show);
        let Some(place) = show.pointer.filter(|&place| show.over_canvas(place)) else {
            return false;
        };
        if !matches!(self.hold, Hold::Nothing) {
            return true;
        }
        self.button = button;
        show.motion.stop();
        let turn = self.held.turn
            || (self.held.shift && button == Button::Middle)
            || (self.held.shift && self.held.space);
        if turn {
            self.hold = Hold::Turning;
        } else if self.held.space || button == Button::Middle {
            self.hold = Hold::Moving;
        } else if self.held.alt || lock(&self.shared.settings).picking {
            let place = show.motion.view().to_canvas(place, show.window());
            let _ = self.painter.send(Job::Pick(place));
            self.hold = Hold::Picking;
            return true;
        } else {
            let mut settings = *lock(&self.shared.settings);
            if self.pen.is_some_and(|pen| pen.eraser) {
                // Only for this stroke.
                settings.choose(settings.brush.kind, true);
            }
            let [x, y] = place.map(|v| v / show.scale);
            let speed = (settings.speed_pressure && self.pen.is_none())
                .then(|| SpeedPressure::new(x, y, seconds(self.begun, at)));
            let pressure = speed.as_ref().map(SpeedPressure::pressure);
            let view = show.motion.view();
            let point = stroke_point(&view, place, show.window(), at, self.begun, pressure);
            let point = with_pen(point, self.pen, settings.firmness);
            let brush = settings.brush;
            let _ = self.painter.send(Job::Down { brush, point, at });
            self.hold = Hold::Drawing(speed);
            return true;
        }
        show.moving = true;
        show.fitted = false;
        true
    }

    pub fn button_up(&mut self, button: Button, at: Instant) {
        // Another button, pressed in the middle of a stroke, means nothing.
        if self.is_busy() && button == self.button {
            self.let_go(at);
        }
    }

    /// Ends what the hand is doing.
    pub fn let_go(&mut self, at: Instant) {
        if matches!(self.hold, Hold::Picking) {
            let mut settings = lock(&self.shared.settings);
            settings.picking = false;
            // Whoever takes a color wants to draw with it.
            let kind = settings.brush.kind;
            settings.choose(kind, false);
            drop(settings);
            self.shared.refresh_panels();
        }
        let firmness = lock(&self.shared.settings).firmness;
        let mut show = lock(&self.shared.show);
        show.moving = false;
        if let Hold::Drawing(speed) = &mut self.hold {
            let last = show.pointer.map(|place| {
                let pressure = speed.as_mut().map(|speed| {
                    let [x, y] = place.map(|v| v / show.scale);
                    speed.next(x, y, seconds(self.begun, at))
                });
                let view = show.motion.view();
                let point = stroke_point(&view, place, show.window(), at, self.begun, pressure);
                with_pen(point, self.pen, firmness)
            });
            let _ = self.painter.send(Job::Up { last, at });
            self.changes += 1;
            self.touched = true;
        }
        self.hold = Hold::Nothing;
        drop(show);
        self.shared.bell.ring(Rung::Once);
    }

    /// Away from the user is positive, as on every mouse.
    pub fn wheel(&mut self, steps: f64, at: Instant) {
        let mut show = lock(&self.shared.show);
        let Some(place) = show.pointer.filter(|&place| show.over_canvas(place)) else { return };
        if !matches!(self.hold, Hold::Nothing) || steps == 0.0 {
            return;
        }
        let window = show.window();
        show.fitted = false;
        if self.held.shift {
            show.motion.turn_by(-steps * TURN_STEP, place, window, at);
        } else {
            show.motion.zoom_by(ZOOM_STEP.powf(steps), place, window, at);
        }
        drop(show);
        self.shared.bell.ring(Rung::More);
        self.shared.refresh_panels();
    }

    // Actions

    pub fn act(&mut self, action: Action) {
        let asked = lock(&self.shared.status).question.is_some();
        if asked && !matches!(action, Action::Answer(_)) {
            return;
        }
        match action {
            Action::New => self.leave(Then::New),
            Action::Open => self.leave(Then::Open),
            Action::Save => self.save(),
            Action::SaveAs => self.ask_where_to_save(),
            Action::SaveNumbered => self.save_numbered(),
            Action::Undo => self.change(Job::Undo),
            Action::Redo => self.change(Job::Redo),
            Action::Fit | Action::FullSize | Action::ZoomIn | Action::ZoomOut => {
                self.change_view(&action);
            }
            Action::Smaller => self.resize_brush(1.0 / 1.15),
            Action::Bigger => self.resize_brush(1.15),
            Action::Choose(Kind::Own) => {
                let last = lock(&self.shared.settings).own;
                let shelf = lock(&self.shared.shelf);
                let brush = shelf.iter().find(|brush| brush.id == last).or(shelf.first());
                let id = brush.map(|brush| brush.id);
                drop(shelf);
                match id {
                    Some(id) => self.choose_own(id),
                    None => {
                        lock(&self.shared.settings).maker = true;
                        self.shared.note("You have no brushes of your own yet");
                    }
                }
            }
            Action::Choose(kind) => {
                self.put_back();
                self.choose(|_| (kind, false));
            }
            Action::ChooseOwn(id) => self.choose_own(id),
            Action::NewBrush => self.add_brush(None),
            Action::CopyBrush => {
                self.put_back();
                let own = lock(&self.shared.settings).own;
                let brush = lock(&self.shared.shelf).iter().find(|brush| brush.id == own).cloned();
                if brush.is_some() {
                    self.add_brush(brush);
                }
            }
            Action::NameBrush(id, name) => {
                let mut shelf = lock(&self.shared.shelf);
                if let Some(brush) = shelf.iter_mut().find(|brush| brush.id == id) {
                    brush.name = name;
                }
                drop(shelf);
                self.shared.refresh_panels();
            }
            Action::DeleteBrush(id) => {
                lock(&self.shared.shelf).retain(|brush| brush.id != id);
                self.kept.retain(|brush| brush.id != id);
                let _ = self.files.send(FileJob::DeleteBrush(id));
                let mut settings = lock(&self.shared.settings);
                if settings.own == id {
                    settings.own = 0;
                    if settings.brush.kind == Kind::Own {
                        let erases = settings.brush.erases;
                        settings.choose(Kind::Ink, erases);
                    }
                }
                drop(settings);
                self.shared.bell.ring(Rung::Once);
                self.shared.refresh_panels();
            }
            Action::Eraser => self.choose(|now| (now.kind, !now.erases)),
            Action::Brush => self.choose(|now| (now.kind, false)),
            Action::Pick => {
                lock(&self.shared.settings).picking ^= true;
                self.shared.bell.ring(Rung::Once);
                self.shared.refresh_panels();
            }
            Action::Answer(answer) => self.answer(answer),
        }
    }

    /// The user wants to close the window, or opened a file from outside.
    pub fn close(&mut self) {
        // Closing a second time must not lose the drawing either: the question stays.
        self.ask(None);
        self.leave(Then::Close);
    }

    pub fn open_this(&mut self, path: PathBuf) {
        self.leave(Then::OpenThis(path));
    }

    fn change(&mut self, job: Job) {
        // Not in the middle of a stroke: the hand is still on it.
        if matches!(self.hold, Hold::Nothing) {
            let _ = self.painter.send(job);
            self.changes += 1;
            self.touched = true;
        }
    }

    fn change_view(&mut self, action: &Action) {
        let mut show = lock(&self.shared.show);
        if !matches!(self.hold, Hold::Nothing) {
            return;
        }
        let (now, window, around) = (Instant::now(), show.window(), middle(show.region));
        match action {
            Action::Fit => {
                let view = crate::motion::fit(show.size, show.region, window);
                show.motion.glide(view, now);
            }
            Action::FullSize => {
                let place = show.motion.view().to_canvas(around, window);
                let view = View { zoom: 1.0, angle: 0.0, middle: place };
                show.motion.glide(view.holding(place, around, window), now);
            }
            Action::ZoomIn => show.motion.zoom_by(ZOOM_STEP * ZOOM_STEP, around, window, now),
            _ => show.motion.zoom_by(1.0 / (ZOOM_STEP * ZOOM_STEP), around, window, now),
        }
        show.fitted = *action == Action::Fit;
        drop(show);
        self.shared.bell.ring(Rung::More);
        self.shared.refresh_panels();
    }

    fn resize_brush(&mut self, times: f32) {
        let mut settings = lock(&self.shared.settings);
        let old = settings.brush.size;
        // Small brushes change by one pixel, big ones by a part of their size.
        let step =
            if times > 1.0 { (old * times).max(old + 1.0) } else { (old * times).min(old - 1.0) };
        settings.brush.size = step.round().clamp(SMALLEST_BRUSH, BIGGEST_BRUSH);
        drop(settings);
        self.shared.bell.ring(Rung::Once);
        self.shared.refresh_panels();
    }

    /// Calls back with a copy of the drawing as it is after everything that was done until now.
    pub fn copy(&self, with_copy: impl FnOnce(Document, u64) + Send + 'static) {
        let _ = self.painter.send(Job::Copy(Box::new(with_copy)));
    }

    fn choose(&mut self, what: impl Fn(Brush) -> (Kind, bool)) {
        let mut settings = lock(&self.shared.settings);
        let (kind, erases) = what(settings.brush);
        settings.choose(kind, erases);
        drop(settings);
        self.shared.bell.ring(Rung::Once);
        self.shared.refresh_panels();
    }

    // Brushes of the user

    /// Puts what was changed about the own brush back on the shelf.
    fn put_back(&self) {
        let settings = *lock(&self.shared.settings);
        if settings.brush.kind == Kind::Own {
            let now = settings.drawing_brush();
            let mut shelf = lock(&self.shared.shelf);
            if let Some(brush) = shelf.iter_mut().find(|brush| brush.id == settings.own) {
                (brush.recipe, brush.size, brush.opacity) = (now.recipe, now.size, now.opacity);
            }
        }
    }

    fn choose_own(&mut self, id: u64) {
        self.put_back();
        let brush = lock(&self.shared.shelf).iter().find(|brush| brush.id == id).cloned();
        if let Some(brush) = brush {
            lock(&self.shared.settings).choose_own(&brush);
        }
        self.shared.bell.ring(Rung::Once);
        self.shared.refresh_panels();
    }

    fn add_brush(&mut self, like: Option<OwnBrush>) {
        let mut shelf = lock(&self.shared.shelf);
        let brush = match like {
            Some(OwnBrush { name, recipe, size, opacity, .. }) => {
                OwnBrush::new(&shelf, format!("{name} copy"), recipe, size, opacity)
            }
            None => OwnBrush::new(&shelf, shelf::free_name(&shelf), Recipe::NEW, 30.0, 1.0),
        };
        let id = brush.id;
        shelf.push(brush);
        drop(shelf);
        self.choose_own(id);
    }

    // Files

    /// Puts unsaved work into the recovery file, if it is not there yet.
    pub fn autosave(&mut self) {
        if !self.is_unsaved() {
            return self.clear_recovery();
        }
        let state = lock(&self.shared.status).state;
        if self.autosaved != Some(state) {
            self.autosaved = Some(state);
            let (files, desk, original) = (self.files.clone(), self.desk(), self.path.clone());
            self.copy(move |document, _| {
                let _ = files.send(FileJob::Recover { document, desk, original });
            });
        }
    }

    fn clear_recovery(&mut self) {
        if self.autosaved.take().is_some() {
            let files = self.files.clone();
            // Through the painter, so that it can't overtake an autosave.
            self.copy(move |_, _| drop(files.send(FileJob::ClearRecovery)));
        }
    }

    /// Drawer has to stop although nobody asked for it. The next one offers the drawing again.
    pub fn rescue(&mut self) {
        if self.is_unsaved() {
            self.autosave();
            let _ = self.files.send(FileJob::KeepRecovery);
        }
    }

    fn ask(&mut self, question: Option<Question>) {
        lock(&self.shared.status).question = question;
        self.shared.refresh_panels();
    }

    /// Goes on to something else, but not before the drawing is safe.
    fn leave(&mut self, then: Then) {
        if self.saving {
            // It is just becoming safe.
            self.then = Some(then);
        } else if self.is_unsaved() {
            self.then = Some(then);
            self.ask(Some(Question::Unsaved));
        } else {
            self.go_on(then);
        }
    }

    fn go_on(&mut self, then: Then) {
        match then {
            Then::Close => self.wishes.push_back(Wish::Close),
            Then::New => {
                let size = lock(&self.shared.show).size;
                self.ask(Some(Question::NewSize(size)));
            }
            Then::Open => self.wishes.push_back(Wish::AskWhatToOpen),
            Then::OpenThis(path) => {
                let _ = self.files.send(FileJob::Open { path, desk: self.desk() });
            }
        }
    }

    fn answer(&mut self, answer: Answer) {
        self.ask(None);
        match answer {
            Answer::Save => self.save(),
            Answer::DontSave => {
                if let Some(then) = self.then.take() {
                    self.go_on(then);
                }
            }
            Answer::Cancel => self.then = None,
            Answer::Restore => {
                let _ = self.files.send(FileJob::Restore { desk: self.desk() });
            }
            Answer::Delete => {
                let _ = self.files.send(FileJob::DeleteOrphan);
            }
            Answer::Create([width, height]) => {
                let most = self.max_side;
                match Document::new(width, height) {
                    Ok(document) if width <= most && height <= most => {
                        self.start(Box::new(document), None);
                        let _ = self.files.send(FileJob::Forget);
                    }
                    _ => self.ask(Some(Question::Problem(format!(
                        "A drawing can be 1 to {most} pixels wide and high."
                    )))),
                }
            }
        }
    }

    fn save(&mut self) {
        match self.path.clone() {
            Some(path) => self.save_to(path),
            None => self.ask_where_to_save(),
        }
    }

    fn ask_where_to_save(&mut self) {
        let name = self.path.as_ref().and_then(|path| path.file_stem());
        let name = name.map_or("Drawing".into(), |name| name.to_string_lossy()).into_owned();
        self.wishes.push_back(Wish::AskWhereToSave { name });
    }

    fn save_to(&mut self, path: PathBuf) {
        self.saving = true;
        let (files, desk) = (self.files.clone(), self.desk());
        self.copy(move |document, state| {
            let _ = files.send(FileJob::Save { document, state, desk, path });
        });
    }

    fn save_numbered(&mut self) {
        let Some(beside) = self.path.clone() else { return self.ask_where_to_save() };
        let (files, desk) = (self.files.clone(), self.desk());
        self.copy(move |document, _| {
            let _ = files.send(FileJob::SaveCopy { document, desk, beside });
        });
    }

    fn desk(&self) -> Desk {
        let settings = *lock(&self.shared.settings);
        let brush = settings.drawing_brush();
        let own = if brush.kind == Kind::Own { settings.own } else { 0 };
        let show = lock(&self.shared.show);
        // A drawing that fills the window should fill any other window too.
        let view = (!show.fitted).then(|| show.motion.view());
        Desk { view, brush, own }
    }

    /// Another drawing takes the place of this one.
    fn start(&mut self, document: Box<Document>, desk: Option<Desk>) {
        let mut show = lock(&self.shared.show);
        show.size = [document.width(), document.height()];
        show.paper = document.paper;
        show.fitted = true;
        show.refit();
        if let Some(view) = desk.and_then(|desk| desk.view) {
            let window = show.window();
            show.motion.jump(view, window);
            show.fitted = false;
        }
        drop(show);
        if let Some(desk) = desk {
            self.put_back();
            let own = lock(&self.shared.shelf).iter().find(|own| own.id == desk.own).cloned();
            let mut settings = lock(&self.shared.settings);
            match (desk.brush.kind, own) {
                (Kind::Own, Some(own)) => settings.choose_own(&own),
                // It was made on another computer, or is deleted.
                (Kind::Own, None) => settings.choose(Kind::Ink, false),
                (kind, _) => settings.choose(kind, false),
            }
            let size = desk.brush.size.clamp(SMALLEST_BRUSH, BIGGEST_BRUSH);
            let Brush { opacity, color, .. } = desk.brush;
            settings.brush = Brush { size, opacity, color, ..settings.brush };
        }
        self.clear_recovery();
        self.path = None;
        self.saved_state = 0;
        self.then = None;
        let _ = self.painter.send(Job::Start(document));
        self.changes += 1;
        self.touched = false;
    }

    /// News from another thread.
    pub fn hear(&mut self, message: Message) {
        match message {
            Message::Saved { path, state, result } => {
                self.saving = false;
                match result {
                    Ok(()) => {
                        self.path = Some(path);
                        self.saved_state = state;
                        self.clear_recovery();
                        self.shared.note("Saved");
                        if let Some(then) = self.then.take() {
                            // Something could have been drawn in the meantime.
                            self.leave(then);
                        }
                    }
                    Err(problem) => {
                        self.then = None;
                        self.ask(Some(Question::Problem(format!(
                            "The drawing could not be saved: {problem}."
                        ))));
                    }
                }
            }
            Message::CopySaved { path, result } => match result {
                Ok(()) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    self.shared.note(format!("Saved a copy: {name}"));
                }
                Err(problem) => self.ask(Some(Question::Problem(format!(
                    "The copy could not be saved: {problem}."
                )))),
            },
            Message::Opened { path, result } => match result {
                Ok((document, _)) if document.width().max(document.height()) > self.max_side => {
                    let _ = self.files.send(FileJob::Forget);
                    self.ask(Some(Question::Problem(
                        "The drawing is too big for the graphics of this computer.".to_owned(),
                    )));
                }
                Ok((document, desk)) => {
                    // Without a view of its own it fills the window.
                    self.start(document, Some(desk));
                    self.path = Some(path);
                    self.shared.refresh_panels();
                }
                Err(problem) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    self.ask(Some(Question::Problem(format!("Can't open {name}: {problem}."))));
                }
            },
            Message::SaveTo(Some(path)) => self.save_to(files::with_ending(path)),
            // Then whatever comes next must not happen either.
            Message::SaveTo(None) => self.then = None,
            Message::OpenFrom(Some(path)) => self.go_on(Then::OpenThis(path)),
            Message::OpenFrom(None) => {}
            Message::Hand(hand, at) => match hand {
                Hand::Move(place) => self.mouse(Some(place), at),
                Hand::Down => {
                    self.button_down(Button::Left, at);
                }
                Hand::Up => self.button_up(Button::Left, at),
            },
            Message::Panels { actions, .. } => {
                for action in actions {
                    self.act(action);
                }
            }
            Message::Tick => {
                self.autosave();
                self.remember();
            }
            Message::Recovered(Ok(())) => {}
            Message::BrushesNotKept(problem) => {
                self.shared.note(format!("Your brushes can't be saved: {problem}"));
            }
            Message::Recovered(Err(problem)) => {
                self.autosaved = None;
                self.shared.note(format!("Autosave does not work: {problem}"));
            }
            // If somebody draws already, it is offered at the next start.
            Message::Found { name, minutes } => {
                if !self.is_unsaved() {
                    self.ask(Some(Question::Recover { name, minutes }));
                }
            }
            Message::Restored { original, result } => match result {
                Ok((document, desk)) => {
                    self.start(document, Some(desk));
                    self.path = original;
                    // It is in no file of the user yet.
                    (self.touched, self.saved_state) = (true, u64::MAX);
                    self.autosave();
                    self.shared.refresh_panels();
                }
                Err(problem) => {
                    self.ask(Some(Question::Problem(format!("It can't be restored: {problem}."))));
                }
            },
            Message::Changed | Message::FirstPicture | Message::Stop(_) => {}
        }
    }
}

fn middle([left, top, right, bottom]: [f64; 4]) -> [f64; 2] {
    [(left + right) / 2.0, (top + bottom) / 2.0]
}

fn seconds(begun: Instant, at: Instant) -> f64 {
    at.saturating_duration_since(begun).as_secs_f64()
}

fn stroke_point(
    view: &View,
    place: [f64; 2],
    window: [f64; 2],
    at: Instant,
    begun: Instant,
    pressure: Option<f32>,
) -> StrokePoint {
    let [x, y] = view.to_canvas(place, window).map(|v| v as f32);
    let point = StrokePoint::mouse(x, y, seconds(begun, at));
    StrokePoint { pressure: pressure.unwrap_or(point.pressure), ..point }
}

fn with_pen(point: StrokePoint, pen: Option<Pen>, firmness: f32) -> StrokePoint {
    pen.map_or(point, |pen| StrokePoint {
        pressure: feel(pen.pressure, firmness),
        tilt: pen.tilt,
        ..point
    })
}

/// Tells the window if a thread breaks. Without it Drawer would only stop answering.
pub struct Alarm {
    tell: Tell,
    thread: &'static str,
}

impl Alarm {
    pub fn new(tell: &Tell, thread: &'static str) -> Self {
        Self { tell: Arc::clone(tell), thread }
    }
}

impl Drop for Alarm {
    fn drop(&mut self) {
        if std::thread::panicking() {
            (self.tell)(Message::Stop(Err(format!("The {} thread broke.", self.thread))));
        }
    }
}
