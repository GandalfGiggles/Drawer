//! What happens when the hand moves, a key is pressed or a thread has news. Needs no window, so
//! tests can use Drawer as a user would.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::Instant;

use brush::{Brush, Kind, Recipe};
use canvas::{Adjust, Document, Join, MAX_SIDE, Placement, Tile, View};
use input::{Pen, SpeedPressure, StrokePoint, feel};
use project::{Desk, EXTENSION};
use render::Lifted;

use crate::cropping::{self, Frame};
use crate::edit::Edit;
use crate::files::{self, FileJob};
use crate::options::Options;
use crate::painter::{self, Job};
use crate::placing::{self, Grip};
use crate::remember;
use crate::shared::{BIGGEST_BRUSH, Question, Rung, SMALLEST_BRUSH, Shared, Tool, lock};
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
    Exported {
        path: PathBuf,
        result: Result<(), String>,
    },
    /// Chosen in the window of the system. `None`: the user did not want to.
    SaveTo(Option<PathBuf>),
    ExportTo(Option<PathBuf>),
    OpenFrom(Option<PathBuf>),
    PlaceFrom(Option<PathBuf>),
    /// A picture of another program, as a drawing of its own or for this one.
    Picture {
        path: PathBuf,
        result: Result<Box<Document>, String>,
        place: bool,
    },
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
    Use(Tool),
    Edit(Edit),
    /// Draws on this layer.
    Activate(u32),
    FillSelection,
    /// What is moved stays where it is now, or goes back.
    PutDown,
    PutBack,
    /// Flips what is moved, from left to right or upside down.
    Flip([bool; 2]),
    /// Asks how and where, or does it again in the same way.
    Export,
    ExportAgain,
    /// Adds a picture as a layer.
    Place,
    /// Asks how big the drawing should become.
    Resize,
    About,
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
    Resize([u32; 2]),
    /// With the paper, or see-through where nothing is drawn.
    Export {
        paper: bool,
    },
}

/// What only the window can do.
#[derive(Clone, Debug, PartialEq)]
pub enum Wish {
    AskWhereToSave { name: String },
    AskWhereToExport { name: String },
    AskWhatToOpen,
    AskWhatToPlace,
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
    /// Goes around what will be selected. Only the first and the last place count for a box.
    Selecting(Join),
    /// Moves what is lifted: how it was, where it is held, and where the hand began.
    Placing(Lifted, Grip, [f64; 2]),
    /// The same for the box to crop.
    Cropping(Frame, Grip, [f64; 2]),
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
    /// Where the settings and the brushes are, for the user to read.
    folder: String,
    /// The name of the picture that this drawing began with.
    called: Option<String>,
    /// The last export: where to, and with paper.
    exported: Option<(PathBuf, bool)>,
    /// What was chosen for the export that is asked about now.
    paper: bool,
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
            folder: options
                .recovery
                .as_ref()
                .and_then(|folder| folder.parent())
                .map(|folder| folder.display().to_string())
                .unwrap_or_default(),
            called: None,
            exported: None,
            paper: true,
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
        let mut document = Document::new(width, height).expect("a possible size");
        fill_layers(&mut document, options.layers);
        studio.start(Box::new(document), None);
        studio
    }

    pub fn wish(&mut self) -> Option<Wish> {
        self.wishes.pop_front()
    }

    pub fn title(&self) -> String {
        let name = self.known_name().unwrap_or("New drawing".to_owned());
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
        if pen.pressure > 0.0 && touches {
            lock(&self.shared.show).pen = Some(pen.pressure);
        }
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
            Hold::Selecting(_) => {
                let place = show.motion.view().to_canvas(place, window);
                if lock(&self.shared.settings).tool == Tool::Box {
                    let [x, y] = show.outline.first().copied().unwrap_or(place);
                    show.outline = vec![[x, y], [place[0], y], place, [x, place[1]]];
                } else if show.outline.last() != Some(&place) {
                    show.outline.push(place);
                }
            }
            Hold::Placing(lifted, grip, from) => {
                let to = show.motion.view().to_canvas(place, window);
                let placement = placing::moved(lifted, *grip, *from, to, !self.held.shift);
                if let Some(lifted) = &mut show.lifted {
                    lifted.placement = placement;
                }
            }
            Hold::Cropping(old, grip, from) => {
                let to = show.motion.view().to_canvas(place, window);
                show.crop = Some(cropping::moved(*old, *grip, *from, to, show.size));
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
        } else if self.wants_color() {
            let place = show.motion.view().to_canvas(place, show.window());
            let _ = self.painter.send(Job::Pick(place));
            self.hold = Hold::Picking;
            return true;
        } else if lock(&self.shared.settings).tool != Tool::Draw {
            let place = [place, show.motion.view().to_canvas(place, show.window())];
            drop(show);
            self.use_tool(place);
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

    /// `Alt` and a click take a color, unless `Alt` takes something out of the selection.
    fn wants_color(&self) -> bool {
        let settings = lock(&self.shared.settings);
        settings.picking || (self.held.alt && matches!(settings.tool, Tool::Draw | Tool::Fill))
    }

    /// Everything but drawing. The place is in the window, then in the drawing.
    fn use_tool(&mut self, [on_screen, place]: [[f64; 2]; 2]) {
        let settings = *lock(&self.shared.settings);
        let join = match self.held {
            Held { shift: true, .. } => Join::Add,
            Held { alt: true, .. } => Join::Remove,
            _ => Join::Replace,
        };
        let alike = settings.alike;
        match settings.tool {
            Tool::Draw | Tool::Adjust => {}
            Tool::Crop => {
                let show = lock(&self.shared.show);
                if let Some(frame) = show.crop {
                    let (view, window) = (show.motion.view(), show.window());
                    let grip =
                        cropping::grip(frame, show.size, &view, window, on_screen, show.scale);
                    self.hold = Hold::Cropping(frame, grip, place);
                }
            }
            Tool::Fill => {
                let brush = settings.brush;
                let (color, opacity) = (brush.color, brush.opacity);
                self.change(Job::Edit(Edit::Fill { place, alike, color, opacity }));
            }
            Tool::Wand => self.change(Job::Edit(Edit::SelectAlike { place, alike, join })),
            Tool::Box | Tool::Lasso => {
                lock(&self.shared.show).outline = vec![place];
                self.hold = Hold::Selecting(join);
            }
            Tool::Move => {
                let show = lock(&self.shared.show);
                if let Some(lifted) = show.lifted {
                    let view = show.motion.view();
                    let grip = placing::grip(&lifted, &view, show.window(), on_screen, show.scale);
                    self.hold = Hold::Placing(lifted, grip, place);
                }
            }
        }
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
        if let Hold::Selecting(join) = self.hold {
            self.hold = Hold::Nothing;
            let corners = std::mem::take(&mut lock(&self.shared.show).outline);
            self.change(Job::Edit(Edit::Select { corners, join }));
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
        let needs_hand = matches!(
            action,
            Action::Use(_)
                | Action::Activate(_)
                | Action::PutDown
                | Action::PutBack
                | Action::Flip(_)
        );
        if needs_hand && self.is_busy() {
            // It is still on the drawing.
            return;
        }
        if !self.leaves_lifted(&action) {
            self.end_tool();
        }
        match action {
            Action::New => self.leave(Then::New),
            Action::Open => self.leave(Then::Open),
            Action::Save => self.save(),
            Action::SaveAs => self.ask_where_to_save(),
            Action::SaveNumbered => self.save_numbered(),
            // While something is moved, only that is taken back.
            Action::Undo if self.tool().has_end() => self.put_down(false),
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
            Action::Use(tool) => self.use_this(tool),
            Action::Edit(edit) => self.change(Job::Edit(edit)),
            Action::Activate(id) => drop(self.painter.send(Job::Activate(id))),
            Action::FillSelection => {
                let Brush { color, opacity, .. } = lock(&self.shared.settings).brush;
                self.change(Job::Edit(Edit::FillSelection { color, opacity }));
            }
            Action::PutDown => self.put_down(true),
            Action::PutBack => self.put_down(false),
            Action::Flip(sides) => {
                let moves = self.tool() == Tool::Move;
                if let Some(lifted) = lock(&self.shared.show).lifted.as_mut().filter(|_| moves) {
                    // As it is seen, however it is turned: a flipped piece turns the other way.
                    let Placement { scale, angle, .. } = &mut lifted.placement;
                    for (scale, flip) in scale.iter_mut().zip(sides) {
                        *scale = if flip { -*scale } else { *scale };
                    }
                    *angle = -*angle;
                }
                self.shared.bell.ring(Rung::Once);
            }
            Action::Export => self.ask(Some(Question::Export)),
            Action::ExportAgain => match self.exported.clone() {
                Some((path, paper)) => self.export(path, paper),
                None => self.ask(Some(Question::Export)),
            },
            Action::Place => self.wishes.push_back(Wish::AskWhatToPlace),
            Action::Resize => {
                // The size as it is after everything that was done until now.
                let shared = Arc::clone(&self.shared);
                self.copy(move |document, _| {
                    let size = [document.width(), document.height()];
                    lock(&shared.status).question.get_or_insert(Question::Resize(size));
                    shared.refresh_panels();
                });
            }
            Action::About => {
                let folder = self.folder.clone();
                self.ask(Some(Question::About { folder }));
            }
            Action::Answer(answer) => self.answer(answer),
        }
    }

    // Tools

    fn tool(&self) -> Tool {
        lock(&self.shared.settings).tool
    }

    /// Whether something that is moved, or a tool like that, can stay while this happens.
    fn leaves_lifted(&self, action: &Action) -> bool {
        use Action::{Answer, Fit, Flip, FullSize, PutBack, PutDown, Undo, Use, ZoomIn, ZoomOut};
        let same = matches!(
            action,
            Fit | FullSize | ZoomIn | ZoomOut | Undo | PutDown | PutBack | Flip(_) | Answer(_)
        );
        same || *action == Use(self.tool())
    }

    fn use_this(&mut self, tool: Tool) {
        let mut settings = lock(&self.shared.settings);
        let before = std::mem::replace(&mut settings.tool, tool);
        settings.picking = false;
        let new = before != tool;
        if new && tool == Tool::Adjust {
            settings.adjust = Adjust::default();
        }
        drop(settings);
        let job = match tool {
            Tool::Move => Some(Job::Lift),
            Tool::Adjust => Some(Job::LiftColors),
            Tool::Crop => Some(Job::Crop),
            _ => None,
        };
        if let Some(job) = job.filter(|_| new) {
            let _ = self.painter.send(job);
        }
        self.shared.bell.ring(Rung::Once);
        self.shared.refresh_panels();
    }

    /// Something else begins. Whoever moved something or changed colors sees it already, so it
    /// stays. But nothing gets cropped without saying so.
    fn end_tool(&mut self) {
        self.put_down(self.tool() != Tool::Crop);
    }

    /// Ends moving, changing colors or cropping. `stays`: with what was done.
    fn put_down(&mut self, stays: bool) {
        let settings = *lock(&self.shared.settings);
        if !settings.tool.has_end() {
            return;
        }
        // In this order the display never sees what is lifted without its colors.
        let mut show = lock(&self.shared.show);
        let (lifted, crop, size) = (show.lifted.take(), show.crop.take(), show.size);
        drop(show);
        lock(&self.shared.settings).tool = Tool::Draw;
        self.hold = Hold::Nothing;
        match settings.tool {
            Tool::Adjust => self.change(Job::Adjust(stays.then_some(settings.adjust))),
            Tool::Crop => {
                let frame = crop.filter(|&frame| stays && frame != cropping::everything(size));
                if let Some(frame) = frame {
                    self.change(Job::Edit(Edit::Crop(frame)));
                }
                self.shared.bell.ring(Rung::Once);
            }
            _ => {
                let placement = lifted.filter(|_| stays).map(|lifted| lifted.placement);
                self.change(Job::Land(placement));
            }
        }
        self.shared.refresh_panels();
    }

    fn export(&mut self, path: PathBuf, paper: bool) {
        self.exported = Some((path.clone(), paper));
        let files = self.files.clone();
        self.copy(move |document, _| {
            let _ = files.send(FileJob::Export { document, path, paper });
        });
    }

    /// The user wants to close the window, or opened a file from outside.
    pub fn close(&mut self) {
        self.end_tool();
        // Closing a second time must not lose the drawing either: the question stays.
        self.ask(None);
        self.leave(Then::Close);
    }

    pub fn open_this(&mut self, path: PathBuf) {
        self.end_tool();
        self.leave(Then::OpenThis(path));
    }

    /// A file was dropped into the window. A picture becomes a layer, unless nothing is there yet.
    pub fn dropped(&mut self, path: PathBuf) {
        if lock(&self.shared.status).question.is_some() {
            return;
        }
        let drawing = path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION));
        let nothing_yet = !self.touched && self.known_name().is_none();
        if drawing || nothing_yet {
            self.open_this(path);
        } else {
            let _ = self.files.send(FileJob::Place(path));
        }
    }

    fn place(&mut self, picture: Box<Document>, name: String) {
        if self.is_busy() {
            self.let_go(Instant::now());
        }
        self.end_tool();
        self.change(Job::Place(picture, name));
        // It is in the middle. Most of the time it belongs somewhere else.
        self.use_this(Tool::Move);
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
            Answer::Export { paper } => {
                self.paper = paper;
                let mut name = self.name();
                if self.path.is_none() && self.called.is_some() {
                    // Not over the photo.
                    name += " edited";
                }
                self.wishes.push_back(Wish::AskWhereToExport { name });
            }
            Answer::Resize(size) => {
                let most = self.max_side;
                if size.iter().any(|side| !(1..=most).contains(side)) {
                    self.ask(Some(Question::Problem(format!(
                        "A drawing can be 1 to {most} pixels wide and high."
                    ))));
                } else {
                    self.change(Job::Edit(Edit::Resize(size)));
                }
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

    /// Without folder and ending.
    fn name(&self) -> String {
        self.known_name().unwrap_or("Drawing".to_owned())
    }

    fn known_name(&self) -> Option<String> {
        self.path.as_deref().map(stem).or(self.called.clone())
    }

    fn ask_where_to_save(&mut self) {
        let name = self.name();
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
        let mut settings = lock(&self.shared.settings);
        if settings.tool.has_end() {
            settings.tool = Tool::Draw;
        }
        drop(settings);
        self.hold = Hold::Nothing;
        let mut show = lock(&self.shared.show);
        (show.lifted, show.crop) = (None, None);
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
        (self.path, self.called, self.exported) = (None, None, None);
        self.saved_state = 0;
        self.then = None;
        let _ = self.painter.send(Job::Start(document));
        self.changes += 1;
        self.touched = false;
    }

    fn cant_open(&mut self, path: &Path, problem: &str) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        self.ask(Some(Question::Problem(format!("Can't open {name}: {problem}."))));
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
            Message::Exported { path, result } => match result {
                Ok(()) => {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    self.shared.note(format!("Exported {name}"));
                }
                Err(problem) => {
                    self.exported = None;
                    self.ask(Some(Question::Problem(format!(
                        "The picture could not be exported: {problem}."
                    ))));
                }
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
                Err(problem) => self.cant_open(&path, &problem),
            },
            Message::SaveTo(Some(path)) => self.save_to(files::with_ending(path, EXTENSION)),
            // Then whatever comes next must not happen either.
            Message::SaveTo(None) => self.then = None,
            Message::ExportTo(Some(path)) => {
                self.export(files::with_ending(path, "png"), self.paper);
            }
            Message::ExportTo(None) => {}
            Message::OpenFrom(Some(path)) => self.go_on(Then::OpenThis(path)),
            Message::PlaceFrom(Some(path)) => drop(self.files.send(FileJob::Place(path))),
            Message::OpenFrom(None) | Message::PlaceFrom(None) => {}
            Message::Picture { path, result, place } => match result {
                Ok(picture) if place => self.place(picture, stem(&path)),
                Ok(picture) if picture.width().max(picture.height()) > self.max_side => {
                    self.ask(Some(Question::Problem(
                        "The picture is too big for the graphics of this computer.".to_owned(),
                    )));
                }
                Ok(picture) => {
                    self.start(picture, None);
                    self.called = Some(stem(&path));
                    self.shared.refresh_panels();
                }
                Err(problem) => self.cant_open(&path, &problem),
            },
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

/// For speed tests: this many layers, all of them full of see-through paint. The one in the middle
/// is drawn on.
fn fill_layers(document: &mut Document, count: u32) {
    if count < 2 {
        return;
    }
    for i in 0..count as usize {
        if i > 0 {
            document.new_layer();
        }
        for index in 0..document.layers[i].tiles.len() {
            let mut tile = Tile::empty();
            for (at, pixel) in Tile::change(&mut tile).iter_mut().enumerate() {
                *pixel = 0x5f00_0000 | (at * 977 + i * 5_000_011 + index * 31) as u32 & 0x00ff_ffff;
            }
            document.layers[i].tiles.set(index, Some(tile));
        }
    }
    document.active = count as usize / 2;
}

/// The name of a file without its ending.
fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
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
