//! What happens when the hand moves, a key is pressed or a thread has news. Needs no window, so
//! tests can use Drawer as a user would.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::Instant;

use brush::{Brush, Kind, Recipe, Shape, Tip};
use canvas::{Adjust, Copied, Document, Join, MAX_SIDE, Placement, Tile, View};
use input::{Pen, SpeedPressure, StrokePoint, feel};
use project::{Desk, EXTENSION, ExportAs, Saved};
use render::Lifted;
use winit::event::TouchPhase;
use winit::keyboard::{Key, ModifiersState};

#[cfg(target_os = "macos")]
use crate::clipboard::{Clipboard, Found};
use crate::cropping::{self, Frame};
use crate::docks::{self, Panel};
use crate::edit::Edit;
use crate::files::{self, FileJob};
use crate::motion::Motion;
use crate::options::Options;
use crate::painter::{self, Job};
use crate::placing::{self, Grip};
use crate::remember;
use crate::shared::{
    BIGGEST_BRUSH, LineEnd, Question, Rung, SMALLEST_BRUSH, Shared, Show, Tool, lock,
};
use crate::shelf::{self, OwnBrush};

/// One step of the wheel.
const ZOOM_STEP: f64 = 1.2;
const TURN_STEP: f64 = std::f64::consts::PI / 12.0;
/// Two fingers that zoom or turn do as much as one step of the wheel after so many points.
const POINTS_PER_STEP: f64 = 50.0;

const NOTHING_TO_PASTE: &str = "There is no picture to paste";

/// Sends news to the window thread.
pub type Tell = Arc<dyn Fn(Message) + Send + Sync>;

pub enum Message {
    /// The drawing changed, or what can be undone.
    Changed,
    /// In the menu bar of the system.
    #[cfg(target_os = "macos")]
    Chosen(Action),
    Panels {
        output: Box<egui::PlatformOutput>,
        actions: Vec<Action>,
    },
    Saved {
        /// As in the job.
        drawing: u64,
        /// Where the drawing is now. On a Mac it could have been moved since the last time.
        path: PathBuf,
        state: u64,
        /// Somebody else had changed the file, and this is where their version is now.
        result: Result<Option<PathBuf>, String>,
    },
    CopySaved {
        path: PathBuf,
        result: Result<(), String>,
    },
    Opened {
        path: PathBuf,
        /// The last one is for the next save.
        result: Result<(Box<Document>, Desk, Box<Saved>), String>,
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
    TipFrom(Option<PathBuf>),
    /// What a brush with this picture as its tip paints.
    TipRead {
        path: PathBuf,
        tip: Result<Vec<u8>, String>,
    },
    /// A picture of another program, as a drawing of its own or for this one.
    Picture {
        path: PathBuf,
        result: Result<Box<Document>, String>,
        place: bool,
        /// Where a new layer gets its middle, if not in the middle of the drawing.
        middle: Option<[f64; 2]>,
    },
    /// Something was copied, or not. Other programs get it as a PNG.
    Copied(Result<(), &'static str>),
    /// Comes into the drawing as a new layer, if there is something.
    Pasted(Result<Option<Box<Copied>>, String>),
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
        /// Somebody has saved the original since then.
        outdated: bool,
        /// The original as it was then, for the next save.
        known: Option<Box<Saved>>,
        result: Result<(Box<Document>, Desk), String>,
    },
    /// A test moves the hand.
    Hand(Hand, Instant),
    /// A Mac wants to end the program, and something could be lost.
    #[cfg(target_os = "macos")]
    Quit,
    /// A Mac opens this file, such as after a double click in Finder.
    #[cfg(target_os = "macos")]
    OpenThis(PathBuf),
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
    /// Everything is seen as in a mirror, or not any more.
    Mirror,
    /// The drawing is seen in black and white, or with its colors again.
    Gray,
    /// Shows the whole drawing in a small window, or not any more.
    Thumbnail,
    /// Only that one in black and white, or in color again.
    ThumbnailGray,
    /// Goes to what the thumbnail shows at this place of the window, in pixels of the screen.
    LookAt([f64; 2]),
    /// Only the drawing is seen, or the bars and panels are back.
    Alone,
    Smaller,
    Bigger,
    Choose(Kind),
    /// Brushes that the user made, by their number.
    ChooseOwn(u64),
    NewBrush,
    /// Asks for a picture, and makes a brush that paints with it.
    BrushFromPicture,
    CopyBrush,
    NameBrush(u64, String),
    /// Puts a brush into this folder, or into none if that is empty.
    PutBrush(u64, String),
    /// From this name to that. Without a new name, the brushes stay without a folder.
    RenameFolder(String, String),
    DeleteBrush(u64),
    /// Erases, or draws again.
    Eraser,
    /// Pulls paint along, or draws again.
    Smudge,
    Brush,
    /// The next click takes a color, or not any more.
    Pick,
    /// Back to the color that was used before this one.
    ColorBefore,
    Use(Tool),
    Edit(Edit),
    /// Draws on this layer.
    Activate(u32),
    /// Opens a panel or closes it.
    Panel(Panel),
    /// All of them where they were in the beginning.
    UsualPanels,
    /// These layers together.
    Together(Vec<u32>),
    FillSelection,
    /// What is moved stays where it is now, or goes back.
    /// Bends what is moved, or not any more.
    Warp,
    PutDown,
    PutBack,
    /// Flips what is moved, from left to right or upside down.
    Flip([bool; 2]),
    /// Moves it by so many pixels to the right and down, as it is seen.
    Nudge([i32; 2]),
    /// Asks how and where, or does it again in the same way.
    Export,
    ExportAgain,
    /// Adds a picture as a layer.
    Place,
    /// What is selected on the layer, or all of it.
    Copy,
    /// The same with all layers, as they are seen.
    CopyAsSeen,
    /// Copies it, and takes it away.
    Cut,
    /// As a new layer.
    Paste,
    /// Asks how big the drawing should become.
    Resize,
    About,
    /// Shows which key does what, to change it.
    Shortcuts,
    /// The next key that is pressed is for this one of the list, or for none any more.
    WaitForKey(Option<usize>),
    /// This one gets no key.
    NoKey(usize),
    /// This one gets the key that it had at first, or all of them do.
    UsualKey(Option<usize>),
    /// Paint only goes where some is already on the active layer, or everywhere again.
    LockLayer,
    /// Clips the active layer to the one below, or not any more.
    ClipLayer,
    /// Around the active layer.
    NewFolder,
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
    Export(ExportAs),
}

/// What only the window can do.
#[derive(Clone, Debug, PartialEq)]
pub enum Wish {
    AskWhereToSave { name: String },
    AskWhereToExport { name: String, how: ExportAs },
    AskWhatToOpen,
    AskWhatToPlace,
    AskForTip,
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
    /// `Shift` and a click: a straight line from the end of the last one to where it is let go.
    /// It is as strong as the pen was at most.
    Straight {
        brush: Brush,
        from: [f64; 2],
        pressure: f32,
    },
    /// Takes colors from the drawing.
    Picking,
    /// Goes around what will be selected. Only the first and the last place count for a box.
    Selecting(Join),
    /// Moves what is lifted: how it was, where it is held, and where the hand began.
    Placing(Box<Lifted>, Grip, [f64; 2]),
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

/// The round line that fits into the box between two corners.
fn ellipse(from: [f64; 2], to: [f64; 2]) -> Vec<[f64; 2]> {
    /// More on a big one would not be seen.
    const CORNERS: u32 = 180;
    let middle = [0, 1].map(|i| f64::midpoint(from[i], to[i]));
    let reach = [0, 1].map(|i| (to[i] - from[i]) / 2.0);
    let turn = |i: u32| (f64::from(i) / f64::from(CORNERS) * std::f64::consts::TAU).sin_cos();
    let place = |(sin, cos): (f64, f64)| [middle[0] + reach[0] * cos, middle[1] + reach[1] * sin];
    (0..CORNERS).map(|i| place(turn(i))).collect()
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

/// What two scrolling fingers do with the drawing.
#[derive(Clone, Copy, PartialEq)]
enum Does {
    Move,
    Zoom,
    Turn,
}

/// A gesture of the fingers on a trackpad.
#[derive(Clone, Copy)]
struct Gesture {
    /// It began over the drawing while the hand did nothing else, so it may move the drawing.
    drawing: bool,
    /// It turned the drawing, which then becomes straight if it is nearly so at the end.
    turned: bool,
}

#[derive(Clone, Copy)]
struct Swipe {
    gesture: Gesture,
    does: Does,
    /// The fingers are still on the trackpad.
    down: bool,
}

/// What the fingers on a trackpad of a Mac do right now.
#[derive(Default)]
struct Trackpad {
    /// The latest scroll. The system goes on with it by itself after the fingers are gone.
    swipe: Option<Swipe>,
    pinch: Option<Gesture>,
    turn: Option<Gesture>,
}

impl Trackpad {
    /// Something else begins. Nothing that is going on moves the drawing any more.
    fn stop(&mut self) {
        let swipe = self.swipe.as_mut().map(|swipe| &mut swipe.gesture);
        for gesture in [swipe, self.pinch.as_mut(), self.turn.as_mut()].into_iter().flatten() {
            gesture.drawing = false;
        }
    }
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
    /// Where a box or an ellipse begins.
    first: [f64; 2],
    /// Of the polygon that will be selected, as long as it is not closed.
    corners: Vec<[f64; 2]>,
    polygon_joins: Join,
    hold: Hold,
    /// Where the last line ended. A straight one can go on there.
    last_end: Option<LineEnd>,
    /// After Undo and Redo only the painter knows where that was.
    went_back: bool,
    /// The pen, if it is one that points now.
    pen: Option<Pen>,
    pen_touches: bool,
    trackpad: Trackpad,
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
    /// The last export.
    exported: Option<(PathBuf, ExportAs)>,
    /// What was chosen for the export that is asked about now.
    export_as: ExportAs,
    /// How many jobs that can change the drawing the painter got.
    changes: u64,
    /// Whether anything was done with this drawing since it was opened or made.
    touched: bool,
    /// How many of those jobs there were when another file was asked for.
    asked_at: u64,
    /// The state of the drawing that is in the file.
    saved_state: u64,
    /// Counts the drawings. News about an earlier one says nothing about this one.
    drawing: u64,
    saving: bool,
    /// A save was asked for while one was under way, or a place for it was chosen. It waits: the
    /// drawing can have another name by now, which only the running save finds out.
    again: bool,
    chosen: Option<PathBuf>,
    #[cfg(target_os = "macos")]
    pub clipboard: Clipboard,
    /// The state of the drawing that is in the recovery file.
    autosaved: Option<u64>,
    then: Option<Then>,
    wishes: VecDeque<Wish>,
    /// A window of the system is open, or Drawer closes.
    choosing: bool,
    /// Drawings that came while something was asked about the one that is here.
    arrived: Vec<Message>,
    /// A file that a Mac asked to open, until it can.
    #[cfg(target_os = "macos")]
    waiting: Option<PathBuf>,
    /// The last file that a Mac asked to open.
    #[cfg(target_os = "macos")]
    from_mac: Option<PathBuf>,
    /// The drawing that a crash left behind is on its way.
    #[cfg(target_os = "macos")]
    restoring: bool,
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
            first: [0.0; 2],
            corners: Vec::new(),
            polygon_joins: Join::Replace,
            hold: Hold::Nothing,
            last_end: None,
            went_back: false,
            pen: None,
            pen_touches: false,
            trackpad: Trackpad::default(),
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
            export_as: ExportAs::default(),
            changes: 0,
            touched: false,
            asked_at: 0,
            saved_state: 0,
            drawing: 0,
            saving: false,
            again: false,
            chosen: None,
            #[cfg(target_os = "macos")]
            clipboard: Clipboard::new(),
            autosaved: None,
            then: None,
            wishes: VecDeque::new(),
            choosing: false,
            arrived: Vec::new(),
            #[cfg(target_os = "macos")]
            waiting: None,
            #[cfg(target_os = "macos")]
            from_mac: None,
            #[cfg(target_os = "macos")]
            restoring: false,
        };
        studio.remembered = studio.to_remember();
        studio.kept.clone_from(&lock(&studio.shared.shelf));
        let [width, height] = options.canvas.map(|side| side.clamp(1, studio.max_side));
        let mut document = Document::new(width, height).expect("a possible size");
        fill_layers(&mut document, options.layers);
        studio.start(Box::new(document), None);
        studio
    }

    /// All but the last one open a window of the system, whose answer is heard as a message. There
    /// is only one of them at a time.
    pub fn wish(&mut self) -> Option<Wish> {
        while let Some(wish) = self.wishes.pop_front() {
            if !std::mem::replace(&mut self.choosing, true) || wish == Wish::Close {
                return Some(wish);
            }
        }
        None
    }

    /// Whether a window of the system asks for a file.
    #[cfg(target_os = "macos")]
    pub fn is_choosing(&self) -> bool {
        self.choosing
    }

    /// Something is asked about the drawing that is here. The answer must not go to another one
    /// that took its place meanwhile. And once Drawer closes, nothing may come any more.
    fn is_asking(&self) -> bool {
        use Question::{Export, Resize, Unsaved};
        let question = &lock(&self.shared.status).question;
        self.choosing
            || !self.wishes.is_empty()
            || matches!(question, Some(Unsaved | Resize(_) | Export))
    }

    /// Those that had to wait for an answer.
    fn let_in(&mut self) {
        if !self.arrived.is_empty() && !self.is_asking() {
            for message in std::mem::take(&mut self.arrived) {
                self.hear(message);
            }
        }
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

    /// A file that was asked for has been read. It can't take the place of this drawing while a
    /// save is under way, which would leave it the name of the old one, or if something was done
    /// meanwhile that is in no file. Reading a big file takes a while.
    fn has_to_wait(&self) -> bool {
        let busy = matches!(self.hold, Hold::Drawing(_)) || self.changes != self.asked_at;
        self.saving || self.tool().has_end() || busy && self.is_unsaved()
    }

    /// Lets everything finish that was begun, such as a save.
    pub fn finish(mut self) {
        self.remember();
        drop((self.painter, self.files));
        for thread in self.threads {
            let _ = thread.join();
        }
        // The window is gone too early for a copy that was made a moment ago.
        #[cfg(target_os = "macos")]
        self.clipboard.put();
    }

    /// The settings and the keys, as they are in the file.
    fn to_remember(&self) -> String {
        remember::write(&lock(&self.shared.settings)) + &lock(&self.shared.keys).write()
    }

    /// Keeps the settings and the brushes for the next start, if they changed.
    fn remember(&mut self) {
        self.put_back();
        let shelf = lock(&self.shared.shelf).clone();
        for brush in shelf.iter().filter(|brush| !self.kept.contains(brush)) {
            let _ = self.files.send(FileJob::KeepBrush(brush.clone()));
        }
        self.kept = shelf;
        let text = self.to_remember();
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

    /// The tip came off where the window heard no place of the pen, such as outside of it.
    #[cfg(target_os = "macos")]
    pub fn pen_lifted(&mut self, at: Instant) {
        if std::mem::take(&mut self.pen_touches) {
            self.button_up(Button::Left, at);
        }
    }

    /// The pointer left the window. A drag or a pen that touches goes on, a pen above the tablet
    /// is gone. Returns whether the panels have to know.
    #[cfg(target_os = "macos")]
    pub fn pointer_left(&mut self, at: Instant) -> bool {
        // The panels must not hear of a drag that leaves: egui-winit drops the news that a button
        // came up while it has no place for the pointer, and they would take it as still down.
        if self.is_busy() {
            return false;
        }
        if !self.pen_touches {
            self.pen_gone(at);
        }
        true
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
            Hold::Nothing => {
                if !self.corners.is_empty() {
                    let place = show.motion.view().to_canvas(place, window);
                    show.outline.clone_from(&self.corners);
                    show.outline.push(place);
                }
            }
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
            Hold::Straight { from, pressure, .. } => {
                if let Some(pen) = self.pen {
                    *pressure = pressure.max(feel(pen.pressure, firmness));
                }
                show.outline = vec![*from, show.motion.view().to_canvas(place, window)];
            }
            Hold::Picking => {
                let _ = self.painter.send(Job::Pick(show.motion.view().to_canvas(place, window)));
            }
            Hold::Selecting(_) => {
                let place = show.motion.view().to_canvas(place, window);
                let tool = lock(&self.shared.settings).tool;
                let first = self.first;
                if tool == Tool::Box {
                    show.outline = vec![first, [place[0], first[1]], place, [first[0], place[1]]];
                } else if tool == Tool::Ellipse {
                    show.outline = ellipse(first, place);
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
                // Nobody wants a new box of one pixel.
                let click = *grip == Grip::Outside && show.is_click(*from, to);
                let new = cropping::moved(*old, *grip, *from, to, show.size);
                show.crop = Some(if click { *old } else { new });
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
        // Also a click on the panels ends what the fingers on a trackpad still do.
        self.trackpad.stop();
        let last_end = self.last_end();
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
            let last = last_end.filter(|(_, size)| self.held.shift && *size == show.size);
            if let Some((from, _)) = last {
                let pressure = self.pen.map_or(1.0, |_| point.pressure);
                show.outline = vec![from, view.to_canvas(place, show.window())];
                self.hold = Hold::Straight { brush, from, pressure };
                self.shared.bell.ring(Rung::More);
                return true;
            }
            let _ = self.painter.send(Job::Down { brush, point, at });
            self.hold = Hold::Drawing(speed);
            drop(show);
            if !(brush.erases || brush.smudges) {
                self.paints_with(brush.color);
            }
            return true;
        }
        show.moving = true;
        show.fitted = false;
        true
    }

    /// Where a straight line begins. Only the painter knows for sure, as it can refuse a line.
    /// While it is still painting, the last line counts, unless Undo or Redo came after it.
    fn last_end(&self) -> Option<LineEnd> {
        let status = lock(&self.shared.status);
        if status.finished == self.changes {
            status.last_end
        } else {
            self.last_end.filter(|_| !self.went_back)
        }
    }

    /// Whether something is held that is only shown until it is let go: a straight line, or what
    /// goes around a selection.
    /// Corners of a polygon are there, but it is not closed.
    pub fn has_corners(&self) -> bool {
        !self.corners.is_empty()
    }

    pub fn only_shows(&self) -> bool {
        matches!(self.hold, Hold::Straight { .. } | Hold::Selecting(_))
    }

    /// The color belongs to the last ones from now on.
    fn paints_with(&self, color: [u8; 3]) {
        let news = lock(&self.shared.settings).uses(color);
        if news {
            self.shared.refresh_panels();
        }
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
                self.paints_with(color);
            }
            Tool::Wand => self.change(Job::Edit(Edit::SelectAlike { place, alike, join })),
            Tool::Box | Tool::Ellipse | Tool::Lasso | Tool::Paint => {
                lock(&self.shared.show).outline = vec![place];
                self.first = place;
                // What was painted before stays.
                let adds = settings.tool == Tool::Paint && join == Join::Replace;
                self.hold = Hold::Selecting(if adds { Join::Add } else { join });
                self.shared.bell.ring(Rung::Once);
            }
            Tool::Polygon => {
                let show = lock(&self.shared.show);
                let is_there = |corner: Option<&[f64; 2]>| {
                    corner.is_some_and(|&corner| show.is_click(corner, place))
                };
                let closes = is_there(self.corners.first()) || is_there(self.corners.last());
                drop(show);
                if closes {
                    // A double click on the first corner is only that corner.
                    if self.corners.len() > 2 {
                        self.end_polygon(true);
                    }
                    return;
                }
                if self.corners.is_empty() {
                    self.polygon_joins = join;
                }
                self.corners.push(place);
                self.show_polygon();
            }
            Tool::Move => {
                let warp = lock(&self.shared.settings).warp;
                let show = lock(&self.shared.show);
                if let Some(lifted) = show.lifted {
                    let view = show.motion.view();
                    let grip =
                        placing::grip(&lifted, &view, show.window(), on_screen, show.scale, warp);
                    self.hold = Hold::Placing(Box::new(lifted), grip, place);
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
            let mut show = lock(&self.shared.show);
            let mut corners = std::mem::take(&mut show.outline);
            let settings = *lock(&self.shared.settings);
            if settings.tool == Tool::Paint {
                drop(show);
                let radius = f64::from(settings.select_size) / 2.0;
                self.change(Job::Edit(Edit::SelectSwept { places: corners, radius, join }));
                return;
            }
            // A click selects nothing, not a few pixels. The brush would seem to be broken.
            if corners.iter().all(|&corner| show.is_click(corners[0], corner)) {
                corners.clear();
            }
            drop(show);
            self.change(Job::Edit(Edit::Select { corners, join }));
        }
        if let Hold::Straight { brush, from, pressure } = self.hold {
            self.draw_straight(brush, from, pressure, at);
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
            self.last_end = last.map(|point| ([point.x, point.y].map(f64::from), show.size));
            self.went_back = false;
        }
        self.hold = Hold::Nothing;
        drop(show);
        self.shared.bell.ring(Rung::Once);
    }

    fn draw_straight(&mut self, brush: Brush, from: [f64; 2], pressure: f32, at: Instant) {
        self.hold = Hold::Nothing;
        let mut show = lock(&self.shared.show);
        let Some(to) = std::mem::take(&mut show.outline).pop() else { return };
        let size = show.size;
        drop(show);
        let time = seconds(self.begun, at);
        let point = |place: [f64; 2]| {
            let [x, y] = place.map(|v| v as f32);
            StrokePoint { pressure, ..StrokePoint::mouse(x, y, time) }
        };
        let _ = self.painter.send(Job::Down { brush, point: point(from), at });
        let _ = self.painter.send(Job::Up { last: Some(point(to)), at });
        self.changes += 1;
        self.touched = true;
        (self.last_end, self.went_back) = (Some((to, size)), false);
        if !(brush.erases || brush.smudges) {
            self.paints_with(brush.color);
        }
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

    // Two fingers on a trackpad of a Mac. A gesture belongs to where it began: over the panels,
    // and while the hand does something with the drawing, none of them moves the drawing.

    /// Two fingers scrolled by so many pixels of the window, and the drawing follows at once and
    /// exactly as far. With `Cmd` they zoom, with `Shift` they turn. `momentum`: they are gone,
    /// and the system goes on by itself.
    pub fn swipe(
        &mut self,
        by: [f64; 2],
        phase: TouchPhase,
        momentum: bool,
        command: bool,
        at: Instant,
    ) {
        let does = match (self.held.shift, command) {
            (true, _) => Does::Turn,
            (_, true) => Does::Zoom,
            _ => Does::Move,
        };
        let mut swipe = match self.trackpad.swipe {
            // The system goes on with the same gesture, which does the same.
            Some(swipe) if momentum => swipe,
            None if momentum => return,
            Some(swipe) if swipe.down && phase != TouchPhase::Started => Swipe { does, ..swipe },
            // The fingers come down. Some things scroll without ever saying so, and count from
            // where the pointer is each time.
            _ => Swipe { gesture: self.begin(), does, down: phase == TouchPhase::Started },
        };
        if swipe.gesture.drawing {
            swipe.gesture.turned |= self.follow(swipe.does, by);
        }
        if is_over(phase) {
            swipe.down &= momentum;
            if swipe.gesture.drawing && swipe.gesture.turned {
                self.straighten(at);
            }
        }
        self.trackpad.swipe = Some(swipe);
    }

    /// Two fingers that pinch: the drawing gets `1 + by` times as big at the pointer.
    pub fn pinch(&mut self, by: f64, phase: TouchPhase) {
        let pinch = self.trackpad.pinch.filter(|_| phase != TouchPhase::Started);
        let pinch = pinch.unwrap_or_else(|| self.begin());
        let times = 1.0 + by;
        // winit says that it can be not a number.
        if pinch.drawing && times.is_finite() && times > 0.0 && times != 1.0 {
            self.with_fingers(|show, place| {
                let window = show.window();
                show.motion.fingers([0.0; 2], times, place, window);
            });
        }
        self.trackpad.pinch = (!is_over(phase)).then_some(pinch);
    }

    /// Two fingers that turn by so many degrees, counterclockwise as a Mac counts them. The
    /// drawing turns with them around the pointer.
    pub fn rotate(&mut self, degrees: f64, phase: TouchPhase, at: Instant) {
        let turn = self.trackpad.turn.filter(|_| phase != TouchPhase::Started);
        let mut turn = turn.unwrap_or_else(|| self.begin());
        if turn.drawing && degrees.is_finite() && degrees != 0.0 {
            // The angle of a view goes clockwise.
            turn.turned |= self.with_fingers(|show, place| {
                let window = show.window();
                show.motion.twist(-degrees.to_radians(), place, window);
            });
        }
        if is_over(phase) && turn.drawing && turn.turned {
            self.straighten(at);
        }
        self.trackpad.turn = (!is_over(phase)).then_some(turn);
    }

    /// A double tap with two fingers shows the whole drawing, and if it is all there already,
    /// 100% where the pointer is.
    pub fn double_tap(&mut self, at: Instant) {
        if !self.begin().drawing {
            return;
        }
        let mut show = lock(&self.shared.show);
        let Some(place) = show.pointer else { return };
        if !show.fitted {
            drop(show);
            self.change_view(&Action::Fit);
            return;
        }
        full_size(&mut show, place, at);
        show.fitted = false;
        drop(show);
        self.shared.bell.ring(Rung::More);
        self.shared.refresh_panels();
    }

    /// A gesture that begins now.
    fn begin(&self) -> Gesture {
        let show = lock(&self.shared.show);
        let over = show.pointer.is_some_and(|place| show.over_canvas(place));
        Gesture { drawing: over && !self.is_busy(), turned: false }
    }

    /// Does with the drawing what scrolling fingers say. Returns whether it turned it.
    fn follow(&self, does: Does, [x, y]: [f64; 2]) -> bool {
        let (slide, steps) = match does {
            Does::Move => ([x, y], 0.0),
            Does::Zoom => ([0.0; 2], y),
            // With `Shift`, a Mac may say that the fingers went sideways.
            Does::Turn => ([0.0; 2], x + y),
        };
        // Resting fingers change nothing, not even whether the drawing fills the window.
        if !(x.is_finite() && y.is_finite()) || (slide == [0.0; 2] && steps == 0.0) {
            return false;
        }
        let done = self.with_fingers(|show, place| {
            let steps = steps / show.scale / POINTS_PER_STEP;
            let window = show.window();
            if does == Does::Turn {
                show.motion.twist(-steps * TURN_STEP, place, window);
            } else {
                show.motion.fingers(slide, ZOOM_STEP.powf(steps), place, window);
            }
        });
        done && does == Does::Turn
    }

    /// Changes the view at once, if the pointer is over the drawing and the hand does nothing
    /// else. Returns whether it did.
    fn with_fingers(&self, change: impl FnOnce(&mut Show, [f64; 2])) -> bool {
        let mut show = lock(&self.shared.show);
        let Some(place) = show.pointer.filter(|&place| show.over_canvas(place)) else {
            return false;
        };
        if self.is_busy() {
            return false;
        }
        change(&mut show, place);
        show.fitted = false;
        drop(show);
        self.shared.bell.ring(Rung::More);
        self.shared.refresh_panels();
        true
    }

    /// The fingers stopped turning.
    fn straighten(&self, at: Instant) {
        self.with_fingers(|show, place| {
            let window = show.window();
            show.motion.straighten(place, window, at);
        });
    }

    // Actions

    pub fn act(&mut self, action: Action) {
        let asked = lock(&self.shared.status).question.is_some();
        let about_keys =
            matches!(action, Action::WaitForKey(_) | Action::NoKey(_) | Action::UsualKey(_));
        if asked && !about_keys && !matches!(action, Action::Answer(_)) {
            return;
        }
        let needs_hand = matches!(
            action,
            Action::Use(_)
                | Action::Warp
                | Action::Alone
                | Action::Activate(_)
                | Action::Together(_)
                | Action::PutDown
                | Action::PutBack
                | Action::Flip(_)
                | Action::Nudge(_)
                | Action::Copy
                | Action::CopyAsSeen
                | Action::Cut
                | Action::Paste
        );
        let lets_go = action == Action::PutBack && self.only_shows();
        if needs_hand && self.is_busy() && !lets_go {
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
            Action::Undo if !self.corners.is_empty() => {
                self.corners.pop();
                self.show_polygon();
            }
            Action::Undo | Action::Redo => {
                self.went_back = true;
                self.change(if action == Action::Undo { Job::Undo } else { Job::Redo });
            }
            Action::Fit | Action::FullSize | Action::ZoomIn | Action::ZoomOut | Action::Mirror => {
                self.change_view(&action)
            }
            Action::Alone => {
                let mut settings = lock(&self.shared.settings);
                settings.alone ^= true;
                let alone = settings.alone;
                drop(settings);
                if alone {
                    // Whoever came here by mistake has to find the way back.
                    let key = lock(&self.shared.keys).key_of(&Action::Alone);
                    self.shared.note(format!("{key} brings the bars back"));
                }
                self.shared.refresh_panels();
            }
            Action::Thumbnail | Action::ThumbnailGray => {
                let mut settings = lock(&self.shared.settings);
                if action == Action::Thumbnail {
                    settings.thumbnail ^= true;
                } else {
                    settings.thumbnail_gray ^= true;
                }
                drop(settings);
                self.shared.bell.ring(Rung::Once);
                self.shared.refresh_panels();
            }
            Action::Panel(panel) => {
                let mut settings = lock(&self.shared.settings);
                let open = !panel.is_open(&settings) || settings.alone;
                panel.open(&mut settings, open);
                settings.alone &= !open;
                drop(settings);
                self.shared.refresh_panels();
            }
            Action::UsualPanels => {
                let mut settings = lock(&self.shared.settings);
                (settings.spots, settings.widths) = (docks::USUAL_SPOTS, docks::USUAL_WIDTHS);
                (settings.colors, settings.layers, settings.alone) = (true, true, false);
                drop(settings);
                self.shared.refresh_panels();
            }
            Action::LookAt(place) => self.look_at(place),
            Action::Gray => {
                let mut settings = lock(&self.shared.settings);
                settings.gray ^= true;
                let gray = settings.gray;
                drop(settings);
                if gray {
                    // Or somebody could think that the colors are lost.
                    let key = lock(&self.shared.keys).key_of(&Action::Gray);
                    let back = if key.is_empty() {
                        "The colors are still there".to_owned()
                    } else {
                        format!("{key} brings the colors back")
                    };
                    self.shared.note(format!("Only seen in black and white. {back}"));
                }
                self.shared.bell.ring(Rung::Once);
                self.shared.refresh_panels();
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
                        let mut settings = lock(&self.shared.settings);
                        // Without the bars nobody would see it.
                        (settings.maker, settings.alone) = (true, false);
                        drop(settings);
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
            Action::BrushFromPicture => self.wishes.push_back(Wish::AskForTip),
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
            Action::PutBrush(id, folder) => {
                let mut shelf = lock(&self.shared.shelf);
                if let Some(brush) = shelf.iter_mut().find(|brush| brush.id == id) {
                    brush.folder = folder;
                }
                drop(shelf);
                self.shared.refresh_panels();
            }
            Action::RenameFolder(old, new) => {
                if !shelf::rename_folder(&mut lock(&self.shared.shelf), &old, &new) {
                    self.shared.note("There is a folder with this name already");
                }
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
            Action::Smudge => {
                lock(&self.shared.settings).smudge_or_draw();
                self.shared.bell.ring(Rung::Once);
                self.shared.refresh_panels();
            }
            Action::Brush => self.choose(|now| (now.kind, false)),
            Action::Pick => {
                lock(&self.shared.settings).picking ^= true;
                self.shared.bell.ring(Rung::Once);
                self.shared.refresh_panels();
            }
            Action::ColorBefore => {
                let mut settings = lock(&self.shared.settings);
                if let Some(color) = settings.color_before() {
                    settings.brush.color = color;
                    drop(settings);
                    self.shared.refresh_panels();
                }
            }
            Action::Use(tool) => self.use_this(tool),
            Action::Edit(edit) => {
                if matches!(edit, Edit::Turn(_)) {
                    // The last line ends somewhere else now.
                    self.last_end = None;
                }
                self.change(Job::Edit(edit));
            }
            Action::Activate(id) => drop(self.painter.send(Job::Activate(id))),
            Action::Together(ids) => drop(self.painter.send(Job::Choose(ids))),
            Action::FillSelection => {
                let Brush { color, opacity, .. } = lock(&self.shared.settings).brush;
                self.change(Job::Edit(Edit::FillSelection { color, opacity }));
                self.paints_with(color);
            }
            Action::Warp => {
                let warps = {
                    let settings = lock(&self.shared.settings);
                    settings.tool == Tool::Move && settings.warp
                };
                self.use_this(Tool::Move);
                lock(&self.shared.settings).warp = !warps;
                self.shared.refresh_panels();
            }
            Action::PutDown => self.put_down(true),
            Action::PutBack if lets_go => {
                self.hold = Hold::Nothing;
                lock(&self.shared.show).outline.clear();
                self.shared.bell.ring(Rung::Once);
            }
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
            Action::Nudge(by) => {
                let moves = self.tool() == Tool::Move;
                let mut show = lock(&self.shared.show);
                let (view, window) = (show.motion.view(), show.window());
                if let Some(lifted) = show.lifted.as_mut().filter(|_| moves) {
                    // From where it is seen: a drag can leave it half a pixel away from there,
                    // and then one key could move it by two.
                    let from = lifted.placement.settled(lifted.bounds);
                    lifted.placement = placing::nudged(from, &view, window, by);
                }
                drop(show);
                self.shared.bell.ring(Rung::Once);
            }
            Action::Export => self.ask(Some(Question::Export)),
            Action::ExportAgain => match self.exported.clone() {
                Some((path, how)) => self.export(path, how),
                None => self.ask(Some(Question::Export)),
            },
            Action::Place => self.wishes.push_back(Wish::AskWhatToPlace),
            Action::Copy => self.take_copy(false),
            Action::CopyAsSeen => self.take_copy(true),
            Action::Cut => {
                self.take_copy(false);
                self.change(Job::Edit(Edit::Clear));
            }
            Action::Paste => self.paste(),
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
            Action::Shortcuts => self.ask(Some(Question::Shortcuts)),
            Action::WaitForKey(index) => {
                let mut keys = lock(&self.shared.keys);
                keys.waiting = index;
                keys.said.clear();
                drop(keys);
                self.shared.refresh_panels();
            }
            Action::NoKey(index) => {
                lock(&self.shared.keys).give(index, None);
                self.shared.refresh_panels();
            }
            Action::UsualKey(index) => {
                let mut keys = lock(&self.shared.keys);
                match index {
                    Some(index) => keys.give_usual(index),
                    None => keys.all_usual(),
                }
                drop(keys);
                self.shared.refresh_panels();
            }
            Action::ClipLayer => {
                let status = lock(&self.shared.status);
                let active = status.layers.iter().find(|layer| layer.id == status.active_layer);
                let edit = active.map(|layer| Edit::Clip(layer.id, !layer.clipped));
                drop(status);
                if let Some(edit) = edit {
                    self.change(Job::Edit(edit));
                }
            }
            Action::NewFolder => {
                let layer = lock(&self.shared.status).active_layer;
                self.change(Job::Edit(Edit::NewFolder(layer)));
            }
            Action::LockLayer => {
                let status = lock(&self.shared.status);
                let active = status.layers.iter().find(|layer| layer.id == status.active_layer);
                let layer = active.map(|layer| (layer.id, !layer.locked));
                drop(status);
                if let Some((id, locked)) = layer {
                    self.change(Job::Edit(Edit::Lock(id, locked)));
                    self.shared.note(if locked {
                        "Locked: paint only goes where some is already"
                    } else {
                        "The layer is not locked any more"
                    });
                }
            }
            Action::Answer(answer) => {
                lock(&self.shared.keys).waiting = None;
                self.answer(answer);
            }
        }
    }

    /// Whether this key was not for the drawing, because the user chooses keys now.
    pub fn takes_key(&self, key: &Key, modifiers: ModifiersState, repeat: bool) -> bool {
        if lock(&self.shared.status).question != Some(Question::Shortcuts) {
            return false;
        }
        let mut keys = lock(&self.shared.keys);
        let waited = keys.waiting.is_some();
        if waited && !repeat {
            keys.hear(key, modifiers);
        }
        drop(keys);
        self.shared.refresh_panels();
        // One that is still held after it was chosen should not do something else.
        waited || repeat
    }

    // Tools

    fn tool(&self) -> Tool {
        lock(&self.shared.settings).tool
    }

    /// Whether something that is moved, or a tool like that, can stay while this happens.
    fn leaves_lifted(&self, action: &Action) -> bool {
        use Action::{Alone, Fit, FullSize, Gray, Mirror, ZoomIn, ZoomOut};
        use Action::{Answer, Flip, Nudge, PutBack, PutDown, Undo, Use};
        let view = matches!(action, Fit | FullSize | ZoomIn | ZoomOut | Mirror | Gray | Alone);
        let piece = matches!(action, Undo | PutDown | PutBack | Flip(_) | Nudge(_));
        view || piece
            || matches!(action, Answer(_))
            || *action == Use(self.tool())
            || (*action == Action::Warp && self.tool() == Tool::Move)
    }

    fn use_this(&mut self, tool: Tool) {
        let mut settings = lock(&self.shared.settings);
        let before = std::mem::replace(&mut settings.tool, tool);
        settings.picking = false;
        let new = before != tool;
        settings.warp &= !new;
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
        self.put_down(!matches!(self.tool(), Tool::Crop | Tool::Polygon));
    }

    /// The corners that are there, and a line to the pointer.
    fn show_polygon(&self) {
        let mut show = lock(&self.shared.show);
        show.outline.clone_from(&self.corners);
        if let Some(place) = show.pointer.filter(|_| !self.corners.is_empty()) {
            let place = show.motion.view().to_canvas(place, show.window());
            show.outline.push(place);
        }
        drop(show);
        self.shared.bell.ring(Rung::Once);
    }

    /// Selects what the corners go around, or forgets them.
    fn end_polygon(&mut self, stays: bool) {
        let corners = std::mem::take(&mut self.corners);
        self.show_polygon();
        if stays && corners.len() > 2 {
            self.change(Job::Edit(Edit::Select { corners, join: self.polygon_joins }));
        }
    }

    /// Ends moving, changing colors or cropping. `stays`: with what was done.
    fn put_down(&mut self, stays: bool) {
        if !self.corners.is_empty() {
            return self.end_polygon(stays);
        }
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

    fn export(&mut self, path: PathBuf, how: ExportAs) {
        self.exported = Some((path.clone(), how));
        let files = self.files.clone();
        self.copy(move |document, _| {
            let _ = files.send(FileJob::Export { document, path, how });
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

    /// Opens the file that a Mac asked for, as soon as nothing else comes first.
    #[cfg(target_os = "macos")]
    pub fn open_waiting(&mut self) {
        if self.waiting.is_none() || self.restoring || self.choosing || self.is_busy() {
            return;
        }
        // The question about unsaved work asks about this file too. Others come first.
        if matches!(lock(&self.shared.status).question, None | Some(Question::Unsaved))
            && let Some(file) = self.waiting.take()
        {
            self.from_mac = Some(file.clone());
            self.open_this(file);
        }
    }

    /// Whether something could be lost if the program ended now. Doubt counts.
    #[cfg(target_os = "macos")]
    pub fn at_risk(&self) -> bool {
        self.saving || self.is_unsaved() || self.tool().has_end()
    }

    /// A file was dropped into the window. A picture becomes a layer, unless nothing is there yet.
    pub fn dropped(&mut self, path: PathBuf) {
        if self.choosing || lock(&self.shared.status).question.is_some() {
            return;
        }
        let drawing = path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION));
        let nothing_yet = !self.touched && self.known_name().is_none();
        if drawing || nothing_yet {
            self.open_this(path);
        } else {
            let _ = self.files.send(FileJob::Place(path, None));
        }
    }

    /// As a new layer, with its middle at this place or in the middle.
    fn place(&mut self, picture: Box<Document>, name: Option<String>, middle: Option<[f64; 2]>) {
        if self.is_busy() {
            self.let_go(Instant::now());
        }
        self.end_tool();
        self.change(Job::Place(picture, name, middle));
        // Most of the time it belongs somewhere else.
        self.use_this(Tool::Move);
    }

    fn take_copy(&mut self, as_seen: bool) {
        #[cfg(target_os = "macos")]
        let ready = self.clipboard.expect();
        let files = self.files.clone();
        self.copy(move |document, _| {
            let _ = files.send(FileJob::Copy {
                document,
                as_seen,
                #[cfg(target_os = "macos")]
                ready,
            });
        });
    }

    fn paste(&mut self) {
        #[cfg(target_os = "macos")]
        if !self.clipboard.is_own() {
            let files = match self.clipboard.look() {
                Some(Found::Files(paths)) => {
                    // Like everything else that is pasted, they come to where the eyes are.
                    let seen = Some(self.seen_middle());
                    paths.into_iter().map(|path| FileJob::Place(path, seen)).collect()
                }
                Some(Found::Picture(bytes)) => vec![FileJob::PasteThis(bytes)],
                None => return self.shared.note(NOTHING_TO_PASTE),
            };
            files.into_iter().for_each(|job| drop(self.files.send(job)));
            return;
        }
        let files = self.files.clone();
        // Through the painter, so that it can't overtake a copy.
        self.copy(move |_, _| drop(files.send(FileJob::Paste)));
    }

    /// The place of the drawing in the middle of what is seen.
    #[cfg(target_os = "macos")]
    fn seen_middle(&self) -> [f64; 2] {
        let show = lock(&self.shared.show);
        show.motion.view().to_canvas(middle(show.region), show.window())
    }

    /// To where it was, if that is seen now. Otherwise to the middle of what is seen.
    fn put_in(&mut self, Copied { picture, home }: Copied) {
        let show = lock(&self.shared.show);
        let (view, window, region) = (show.motion.view(), show.window(), show.region);
        let is_seen = |place| {
            let [x, y] = view.to_window(place, window);
            let [left, top, right, bottom] = region;
            (left..right).contains(&x) && (top..bottom).contains(&y)
        };
        let home = home.filter(|&(place, size)| size == show.size && is_seen(place));
        let place = home.map_or_else(|| view.to_canvas(middle(region), window), |home| home.0);
        drop(show);
        self.place(Box::new(picture), None, Some(place));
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
        // What the system goes on with would push the view away again.
        self.trackpad.stop();
        let (now, window, around) = (Instant::now(), show.window(), middle(show.region));
        match action {
            Action::Fit => {
                let mirrored = show.motion.view().mirrored;
                let view = crate::motion::fit(show.size, show.region, window, mirrored);
                show.motion.glide(view, now);
            }
            Action::Mirror => show.motion.mirror(around, window),
            Action::FullSize => full_size(&mut show, around, now),
            Action::ZoomIn => show.motion.zoom_by(ZOOM_STEP * ZOOM_STEP, around, window, now),
            _ => show.motion.zoom_by(1.0 / (ZOOM_STEP * ZOOM_STEP), around, window, now),
        }
        // In a mirror it fits just as well.
        if *action != Action::Mirror {
            show.fitted = *action == Action::Fit;
        }
        drop(show);
        self.shared.bell.ring(Rung::More);
        self.shared.refresh_panels();
    }

    fn look_at(&mut self, place: [f64; 2]) {
        let mut show = lock(&self.shared.show);
        let Some(thumbnail) = show.thumbnail else { return };
        self.trackpad.stop();
        let (window, view) = (show.window(), show.motion.view());
        let small = crate::motion::fit(show.size, thumbnail.hole, window, view.mirrored);
        let place = small.to_canvas(place, window);
        let place = [0, 1].map(|i| place[i].clamp(0.0, f64::from(show.size[i])));
        let view = view.holding(place, middle(show.region), window);
        show.motion.jump(view, window);
        show.fitted = false;
        drop(show);
        self.shared.bell.ring(Rung::More);
    }

    fn resize_brush(&mut self, times: f32) {
        let mut settings = lock(&self.shared.settings);
        let paints = settings.tool == Tool::Paint;
        let old = if paints { settings.select_size } else { settings.brush.size };
        // Small brushes change by one pixel, big ones by a part of their size.
        let step =
            if times > 1.0 { (old * times).max(old + 1.0) } else { (old * times).min(old - 1.0) };
        let new = step.round().clamp(SMALLEST_BRUSH, BIGGEST_BRUSH);
        *if paints { &mut settings.select_size } else { &mut settings.brush.size } = new;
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
            Some(OwnBrush { name, folder, recipe, size, opacity, .. }) => OwnBrush {
                folder,
                ..OwnBrush::new(&shelf, format!("{name} copy"), recipe, size, opacity)
            },
            None => OwnBrush::new(&shelf, shelf::free_name(&shelf), Recipe::NEW, 30.0, 1.0),
        };
        let id = brush.id;
        shelf.push(brush);
        drop(shelf);
        self.choose_own(id);
    }

    /// A picture was read that becomes a brush.
    fn add_stamp(&mut self, name: String, pixels: &[u8]) {
        let Some(tip) = Tip::new(pixels) else { return };
        // Not in the middle of something else.
        if self.is_busy() {
            self.let_go(Instant::now());
        }
        self.end_tool();
        // Marks that lie closer blur the picture.
        let recipe = Recipe { shape: Shape::Drawn(tip), spacing: 0.25, ..Recipe::NEW };
        let mut shelf = lock(&self.shared.shelf);
        let brush = OwnBrush::new(&shelf, name, recipe, 120.0, 1.0);
        let id = brush.id;
        shelf.push(brush);
        drop(shelf);
        lock(&self.shared.settings).maker = true;
        self.choose_own(id);
    }

    // Files

    /// Puts unsaved work into the recovery file, if it is not there yet.
    pub fn autosave(&mut self) {
        if !self.is_unsaved() {
            return self.clear_recovery();
        }
        let status = lock(&self.shared.status);
        let (state, painted) = (status.state, status.finished == self.changes);
        drop(status);
        if self.autosaved != Some(state) {
            // What is not painted yet will be in the file, but not in this state.
            let exact = painted && !self.is_half_done();
            self.autosaved = Some(if exact { state } else { u64::MAX });
            let (files, desk, original) = (self.files.clone(), self.desk(), self.path.clone());
            self.copy(move |document, _| {
                let _ = files.send(FileJob::Recover { document, desk, original });
            });
        }
    }

    /// A line that is still being drawn is only partly in a file that is written now, so what is
    /// in that file is no state of the drawing. Undoing the line must not make it count as saved.
    fn is_half_done(&self) -> bool {
        matches!(self.hold, Hold::Drawing(_))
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
                self.asked_at = self.changes;
                let _ = self.files.send(FileJob::Open { path, desk: self.desk() });
            }
        }
    }

    fn answer(&mut self, answer: Answer) {
        let question = lock(&self.shared.status).question.take();
        self.ask(None);
        match answer {
            Answer::Save => self.save(),
            Answer::DontSave => {
                if let Some(then) = self.then.take() {
                    self.go_on(then);
                }
            }
            // That was no question. What was asked for goes on.
            Answer::Cancel if matches!(question, Some(Question::TwoVersions { .. })) => {
                if let Some(then) = self.then.take() {
                    self.leave(then);
                }
            }
            Answer::Cancel => self.then = None,
            Answer::Restore => {
                // The restored drawing comes first. A file that the Mac opened already is opened
                // again after it, so that neither of them is lost.
                #[cfg(target_os = "macos")]
                {
                    self.restoring = true;
                    self.waiting = self.waiting.take().or_else(|| self.from_mac.clone());
                }
                let _ = self.files.send(FileJob::Restore { desk: self.desk() });
            }
            Answer::Delete => {
                let _ = self.files.send(FileJob::DeleteOrphan);
            }
            Answer::Export(how) => {
                self.export_as = how;
                let mut name = self.name();
                if self.path.is_none() && self.called.is_some() {
                    // Not over the photo.
                    name += " edited";
                }
                self.wishes.push_back(Wish::AskWhereToExport { name, how });
            }
            Answer::Resize(size) => {
                let most = self.max_side;
                if size.iter().any(|side| !(1..=most).contains(side)) {
                    self.ask(Some(Question::Problem(format!(
                        "A drawing can be 1 to {most} pixels wide and high."
                    ))));
                } else {
                    // A picture that arrived after the size was asked for is in the hand. The
                    // painter can't give another size to the drawing under it.
                    self.end_tool();
                    self.change(Job::Edit(Edit::Resize(size)));
                }
            }
            Answer::Create([width, height]) => {
                let most = self.max_side;
                match Document::new(width, height) {
                    Ok(document) if width <= most && height <= most => {
                        self.start(Box::new(document), None);
                    }
                    _ => self.ask(Some(Question::Problem(format!(
                        "A drawing can be 1 to {most} pixels wide and high."
                    )))),
                }
            }
        }
        self.let_in();
    }

    fn save(&mut self) {
        if self.saving {
            self.again = true;
        } else if let Some(path) = self.path.clone() {
            self.save_to(path, false);
        } else {
            self.ask_where_to_save();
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

    /// `chosen`: the user just picked this place in the window of the system, and gets exactly
    /// that. Otherwise the drawing goes to its file, wherever that is by now.
    fn save_to(&mut self, path: PathBuf, chosen: bool) {
        self.saving = true;
        let (files, drawing) = (self.files.clone(), self.drawing);
        let (desk, half) = (self.desk(), self.is_half_done());
        self.copy(move |document, state| {
            let state = if half { u64::MAX } else { state };
            let _ = files.send(FileJob::Save { drawing, document, state, desk, path, chosen });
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
        // The mirror is only for now, but the same part should be seen again.
        let view = (!show.fitted).then(|| match show.motion.view() {
            view if view.mirrored => view.in_mirror(middle(show.region), show.window()),
            view => view,
        });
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
        // A gesture belongs to the drawing that it began on.
        self.trackpad.stop();
        let mut show = lock(&self.shared.show);
        (show.lifted, show.crop) = (None, None);
        show.outline = Vec::new();
        self.corners.clear();
        (self.last_end, self.went_back) = (None, false);
        show.size = [document.width(), document.height()];
        show.paper = document.paper;
        show.fitted = true;
        // Not in a mirror any more.
        show.motion = Motion::new();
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
        // What the files thread knows is about the file of the drawing before.
        let _ = self.files.send(FileJob::Forget);
        self.drawing += 1;
        (self.saving, self.again, self.chosen) = (false, false, None);
        (self.path, self.called, self.exported) = (None, None, None);
        self.saved_state = 0;
        self.then = None;
        let _ = self.painter.send(Job::Start(document));
        self.changes += 1;
        self.touched = false;
    }

    fn cant_open(&mut self, path: &Path, problem: &str) {
        let name = name_of(path);
        self.ask(Some(Question::Problem(format!("Can't open {name}: {problem}."))));
    }

    fn not_saved(&mut self, problem: &str) {
        let text = format!("The drawing could not be saved: {problem}.");
        self.ask(Some(Question::Problem(text)));
    }

    /// News from another thread.
    pub fn hear(&mut self, message: Message) {
        // "Create" asks nothing any more, and it would throw away what the crash left.
        let too_early = matches!(message, Message::Restored { .. })
            && matches!(lock(&self.shared.status).question, Some(Question::NewSize(_)));
        if brings_a_drawing(&message) && self.is_asking() || too_early {
            return self.arrived.push(message);
        }
        use Message::{ExportTo, OpenFrom, PlaceFrom, SaveTo, TipFrom};
        if matches!(message, SaveTo(_) | ExportTo(_) | OpenFrom(_) | PlaceFrom(_) | TipFrom(_)) {
            self.choosing = false;
        }
        match message {
            // The window sees to it that these come one after the other.
            #[cfg(target_os = "macos")]
            Message::Chosen(action) => self.act(action),
            // The one that it is about is not here any more.
            Message::Saved { drawing, result, .. } if drawing != self.drawing => {
                if let Err(problem) = result {
                    self.not_saved(&problem);
                }
            }
            Message::Saved { path, state, result, .. } => {
                self.saving = false;
                match result {
                    Ok(other) => {
                        let two = other.map(|other| Question::TwoVersions {
                            yours: name_of(&path),
                            other: name_of(&other),
                        });
                        self.path = Some(path);
                        self.saved_state = state;
                        self.clear_recovery();
                        // What was drawn during the save is not in it.
                        self.autosave();
                        self.shared.note("Saved");
                        let again = std::mem::take(&mut self.again);
                        if let Some(chosen) = self.chosen.take() {
                            self.save_to(chosen, true);
                        } else if again && self.is_unsaved() {
                            self.save();
                        }
                        if two.is_some() {
                            // The rest goes on after that.
                            self.ask(two);
                        } else if let Some(then) = self.then.take() {
                            // Something could have been drawn in the meantime.
                            self.leave(then);
                        }
                    }
                    Err(problem) => {
                        (self.then, self.again) = (None, false);
                        self.not_saved(&problem);
                        // Another place can still work.
                        if let Some(chosen) = self.chosen.take() {
                            self.save_to(chosen, true);
                        }
                    }
                }
            }
            Message::CopySaved { path, result } => match result {
                Ok(()) => {
                    let name = name_of(&path);
                    self.shared.note(format!("Saved a copy: {name}"));
                }
                Err(problem) => self.ask(Some(Question::Problem(format!(
                    "The copy could not be saved: {problem}."
                )))),
            },
            Message::Exported { path, result } => match result {
                Ok(()) => {
                    let name = name_of(&path);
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
                Ok((document, ..)) if document.width().max(document.height()) > self.max_side => {
                    self.ask(Some(Question::Problem(
                        "The drawing is too big for the graphics of this computer.".to_owned(),
                    )));
                }
                // Once that is settled it is read again, unless something newer waits already.
                Ok(_) if self.has_to_wait() => {
                    if self.then.is_none() {
                        self.open_this(path);
                    }
                }
                Ok((document, desk, saved)) => {
                    // Without a view of its own it fills the window.
                    self.start(document, Some(desk));
                    let _ = self.files.send(FileJob::Known(saved));
                    self.path = Some(path);
                    self.shared.refresh_panels();
                }
                Err(problem) => self.cant_open(&path, &problem),
            },
            Message::SaveTo(Some(path)) => {
                let path = files::with_ending(path, &[EXTENSION]);
                if self.saving {
                    self.chosen = Some(path);
                } else {
                    self.save_to(path, true);
                }
            }
            // Then whatever comes next must not happen either.
            Message::SaveTo(None) => self.then = None,
            Message::ExportTo(Some(path)) => {
                let how = self.export_as;
                self.export(files::with_ending(path, how.endings()), how);
            }
            Message::ExportTo(None) => {}
            Message::OpenFrom(Some(path)) => self.go_on(Then::OpenThis(path)),
            Message::PlaceFrom(Some(path)) => drop(self.files.send(FileJob::Place(path, None))),
            Message::TipFrom(Some(path)) => drop(self.files.send(FileJob::ReadTip(path))),
            Message::OpenFrom(None) | Message::PlaceFrom(None) | Message::TipFrom(None) => {}
            Message::TipRead { path, tip } => match tip {
                Ok(pixels) => self.add_stamp(stem(&path), &pixels),
                Err(problem) => self.ask(Some(Question::Problem(problem))),
            },
            Message::Picture { path, result, place, middle } => match result {
                Ok(picture) if place => self.place(picture, Some(stem(&path)), middle),
                Ok(picture) if picture.width().max(picture.height()) > self.max_side => {
                    self.ask(Some(Question::Problem(
                        "The picture is too big for the graphics of this computer.".to_owned(),
                    )));
                }
                Ok(_) if self.has_to_wait() => {
                    if self.then.is_none() {
                        self.open_this(path);
                    }
                }
                Ok(picture) => {
                    self.start(picture, None);
                    self.called = Some(stem(&path));
                    self.shared.refresh_panels();
                }
                Err(problem) => self.cant_open(&path, &problem),
            },
            Message::Copied(result) => {
                #[cfg(target_os = "macos")]
                self.clipboard.put();
                if let Err(problem) = result {
                    self.shared.note(problem);
                }
            }
            Message::Pasted(Ok(Some(copied))) => self.put_in(*copied),
            Message::Pasted(Ok(None)) => self.shared.note(NOTHING_TO_PASTE),
            Message::Pasted(Err(problem)) => {
                self.ask(Some(Question::Problem(format!("It can't be pasted: {problem}."))));
            }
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
                // It is tried again. What was written before can still be there, and has to go
                // when another drawing comes.
                self.autosaved = Some(u64::MAX);
                self.shared.note(format!("Autosave does not work: {problem}"));
            }
            // If somebody draws already, it is offered at the next start.
            Message::Found { name, minutes } => {
                if !self.is_unsaved() {
                    self.ask(Some(Question::Recover { name, minutes }));
                }
            }
            Message::Restored { original, outdated, known, result } => {
                #[cfg(target_os = "macos")]
                {
                    self.restoring = false;
                }
                match result {
                    // It must not take the place of what was drawn since the answer.
                    Ok(_) if self.is_unsaved() => {
                        self.ask(Some(Question::Problem(
                            "You had begun to draw already. The drawing from before is safe: \
                             Drawer offers it again at its next start."
                                .to_owned(),
                        )));
                    }
                    Ok((document, desk)) => {
                        self.start(document, Some(desk));
                        if outdated {
                            // Cmd+S asks where to, so the newer work stays unless the user
                            // says otherwise. The name is offered again.
                            self.called = original.as_deref().map(stem);
                        } else {
                            self.path = original;
                            if let Some(known) = known {
                                let _ = self.files.send(FileJob::Known(known));
                            }
                        }
                        // It is in no file of the user yet.
                        (self.touched, self.saved_state) = (true, u64::MAX);
                        // From here on an autosave is about this drawing, so it may replace what
                        // the crash left. Through the painter, behind the autosaves of the other.
                        let files = self.files.clone();
                        self.copy(move |_, _| drop(files.send(FileJob::TookOver)));
                        self.autosave();
                        self.shared.refresh_panels();
                    }
                    Err(problem) => {
                        self.ask(Some(Question::Problem(format!(
                            "It can't be restored: {problem}."
                        ))));
                    }
                }
            }
            #[cfg(target_os = "macos")]
            Message::Quit => self.close(),
            #[cfg(target_os = "macos")]
            Message::OpenThis(file) => self.waiting = Some(file),
            Message::Changed | Message::FirstPicture | Message::Stop(_) => {}
        }
        self.let_in();
    }
}

/// Whether another drawing takes the place of the one that is here.
fn brings_a_drawing(message: &Message) -> bool {
    use Message::{Opened, Picture, Restored};
    matches!(
        message,
        Opened { result: Ok(_), .. }
            | Restored { result: Ok(_), .. }
            | Picture { result: Ok(_), place: false, .. }
    )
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

fn name_of(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// The name of a file without its ending.
fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

fn middle([left, top, right, bottom]: [f64; 4]) -> [f64; 2] {
    [(left + right) / 2.0, (top + bottom) / 2.0]
}

/// 100% and straight, with the same place of the drawing at this place of the window.
fn full_size(show: &mut Show, around: [f64; 2], now: Instant) {
    let window = show.window();
    let place = show.motion.view().to_canvas(around, window);
    let mirrored = show.motion.view().mirrored;
    let view = View { zoom: 1.0, angle: 0.0, middle: place, mirrored };
    show.motion.glide(view.holding(place, around, window), now);
}

/// The last report of a gesture.
fn is_over(phase: TouchPhase) -> bool {
    matches!(phase, TouchPhase::Ended | TouchPhase::Cancelled)
}

/// A Mac speeds a wheel up by itself: a slow notch says about 0.1, a quick spin 10 or more. For
/// zooming, each report is one step, as other drawing programs count it.
pub fn notch(lines: f64) -> f64 {
    if lines.is_finite() && lines != 0.0 { lines.signum() } else { 0.0 }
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
