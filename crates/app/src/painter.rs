//! The painter has the drawing and works on its own thread. Nothing else can slow a line down.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use brush::{Brush, Stroke};
use canvas::{
    Adjust, Around, Change, Document, History, Load, Patch, Piece, Placement, Tile, look_changes,
};
use input::StrokePoint;
use rayon::prelude::*;
use render::{Lifted, Part};

use crate::cropping;
use crate::edit::{Edit, can_paint};
use crate::platform;
use crate::shared::{LineEnd, Rung, Shared, Tool, lock};
use crate::studio::{Alarm, Message, Tell};

/// Tiles that are made ready at a time after opening a drawing.
const AT_ONCE: usize = 64;
/// More than this don't wait for the display at a time.
const MOST_WAITING: usize = 512;

const LOOK_AGAIN: Duration = Duration::from_millis(5);
/// Whoever moves a slider again after so long, begins another step.
const SAME_STEP: Duration = Duration::from_millis(900);
/// The longest side of the picture of a selection.
const SELECTION_SIDE: usize = 4096;

/// What to do with a copy of the drawing and the number of its state.
type WithCopy = Box<dyn FnOnce(Document, u64) + Send>;

pub enum Job {
    /// The button went down.
    Down {
        brush: Brush,
        point: StrokePoint,
        at: Instant,
    },
    Move {
        point: StrokePoint,
        at: Instant,
    },
    /// The last point is missing if the pointer had left the window.
    Up {
        last: Option<StrokePoint>,
        at: Instant,
    },
    /// Takes the color at this place of the canvas.
    Pick([f64; 2]),
    Undo,
    Redo,
    Edit(Edit),
    /// Draws on this layer from now on.
    Activate(u32),
    /// These are meant together from now on.
    Choose(Vec<u32>),
    /// Takes up what is selected on the chosen layers, to move it.
    Lift,
    /// Puts it down there, or back to where it was.
    Land(Option<Placement>),
    /// Lifts what will get other colors.
    LiftColors,
    /// Ends that, with these colors or without any change.
    Adjust(Option<Adjust>),
    /// Begins to crop: at the selection, if there is one.
    Crop,
    /// The picture becomes a layer, with this name and its middle at this place.
    Place(Box<Document>, Option<String>, Option<[f64; 2]>),
    /// Another drawing.
    Start(Box<Document>),
    Copy(WithCopy),
}

/// `threads` says how many threads paint, for tests. Otherwise the computer decides.
pub fn start(
    shared: Arc<Shared>,
    tell: Tell,
    threads: Option<usize>,
) -> (Sender<Job>, JoinHandle<()>) {
    let (sender, jobs) = channel();
    let thread = std::thread::Builder::new().name("painter".to_owned()).spawn(move || {
        let _alarm = Alarm::new(&tell, "painter");
        platform::hurry();
        let workers = rayon::ThreadPoolBuilder::new()
            .num_threads(threads.unwrap_or_else(workers))
            .thread_name(|i| format!("painting {i}"))
            .start_handler(|_| platform::hurry())
            .build()
            .expect("threads can be started");
        let document = Document::new(1, 1).expect("a possible size");
        let history = History::default();
        let around = Around::new(&document);
        let mut painter = Painter {
            shared,
            tell,
            workers,
            document,
            history,
            around,
            stroke: None,
            floating: None,
            waiting: Vec::new(),
            hand: None,
            series: None,
            last_end: None,
            ends: HashMap::new(),
            finished: 0,
        };
        painter.work(&jobs);
    });
    (sender, thread.expect("threads can be started"))
}

/// Half of what the processor has, and never more than four. Something is always left for
/// everything else on the computer.
fn workers() -> usize {
    let there = std::thread::available_parallelism().map_or(4, |count| count.get());
    (there / 2).clamp(1, 4)
}

struct Painter {
    shared: Arc<Shared>,
    tell: Tell,
    workers: rayon::ThreadPool,
    document: Document,
    history: History,
    /// The layers around the active one.
    around: Around,
    stroke: Option<Stroke>,
    floating: Option<Floating>,
    /// Tiles that the display has not got yet. They are taken from the end.
    waiting: Vec<(Part, usize)>,
    /// When the hand made the newest point of the stroke.
    hand: Option<Instant>,
    /// What the last step was, if it can go on, and when.
    series: Option<((u8, u32), Instant)>,
    /// Where the last line ended, now and in each state of the drawing that was there.
    last_end: Option<LineEnd>,
    ends: HashMap<u64, Option<LineEnd>>,
    finished: u64,
}

/// Something that is moved. The drawing itself does not change until it lands.
struct Floating {
    load: Load,
    /// The layers around it, if it is from several.
    around: Option<Around>,
    first_tile: [usize; 2],
    /// How the tiles look that it was taken from.
    rest: HashMap<usize, Option<Arc<Tile>>>,
}

impl Floating {
    fn piece(&self) -> &Piece {
        self.load.piece()
    }
}

impl Painter {
    fn work(&mut self, jobs: &Receiver<Job>) {
        loop {
            let job = match jobs.try_recv() {
                Ok(job) => job,
                Err(TryRecvError::Disconnected) => return,
                Err(TryRecvError::Empty) => {
                    // Every point has arrived. Now draw them together, then do what can wait.
                    if self.draw() || self.show_waiting() || self.history.pack_some() {
                        continue;
                    }
                    if self.waiting.is_empty() {
                        let Ok(job) = jobs.recv() else { return };
                        job
                    } else {
                        // The display has enough for now. Soon it can take more.
                        match jobs.recv_timeout(LOOK_AGAIN) {
                            Ok(job) => job,
                            Err(RecvTimeoutError::Timeout) => continue,
                            Err(RecvTimeoutError::Disconnected) => return,
                        }
                    }
                }
            };
            self.take(job);
        }
    }

    fn take(&mut self, job: Job) {
        match job {
            Job::Down { brush, point, at } => {
                self.finish();
                let locked = self.document.active_layer().info.locked && brush.erases;
                let problem = locked.then_some("This layer is locked");
                if let Some(problem) = can_paint(&self.document).err().or(problem) {
                    self.shared.note(problem);
                    return;
                }
                self.stroke = Some(Stroke::new(&self.document, brush, point));
                self.hand = Some(at);
            }
            Job::Move { point, at } => {
                if let Some(stroke) = &mut self.stroke {
                    stroke.add(point);
                    self.hand = Some(at);
                } else {
                    // Such as on a layer that is locked. The ring of the brush goes on.
                    self.shared.bell.ring(Rung::More);
                }
            }
            Job::Up { last, at } => {
                if let (Some(stroke), Some(point)) = (&mut self.stroke, last) {
                    stroke.add(point);
                    self.hand = Some(at);
                }
                // A line that was refused leaves the end of the one before.
                if self.stroke.is_some() {
                    let size = [self.document.width(), self.document.height()];
                    self.last_end = last.map(|point| ([point.x, point.y].map(f64::from), size));
                }
                self.finish();
                // Also a line that changed nothing is where the hand was.
                self.ends.insert(self.history.state(), self.last_end);
                self.publish();
            }
            Job::Pick(place) => {
                let Some(color) = self.document.color_at(place) else { return };
                let mut settings = lock(&self.shared.settings);
                settings.brush.color = color;
                drop(settings);
                self.shared.refresh_panels();
            }
            Job::Undo => self.change(|painter| {
                painter.workers.install(|| painter.history.undo(&mut painter.document));
            }),
            Job::Redo => self.change(|painter| {
                painter.workers.install(|| painter.history.redo(&mut painter.document));
            }),
            Job::Edit(edit) => self.edit(edit),
            Job::Activate(id) => {
                self.finish();
                if let Some(place) = self.document.place_of(id) {
                    self.document.active = place;
                    self.document.also.clear();
                    self.around = Around::new(&self.document);
                }
                self.show_status();
            }
            Job::Choose(ids) => {
                self.finish();
                self.document.choose(&ids);
                self.around = Around::new(&self.document);
                self.show_status();
            }
            Job::Lift => self.lift(Load::lift),
            Job::LiftColors => self.lift(Load::lift_in_place),
            Job::Land(placement) => self.land(|load, document| {
                if let Some(placement) = placement {
                    load.land(document, placement);
                }
            }),
            Job::Adjust(adjust) => self.land(|_, document| {
                if let Some(adjust) = adjust {
                    canvas::adjust(document, &adjust);
                }
            }),
            Job::Crop => {
                let size = [self.document.width(), self.document.height()];
                let selected = self.document.selection.as_ref().and_then(|mask| mask.bounds());
                let frame = selected.unwrap_or(cropping::everything(size));
                if lock(&self.shared.settings).tool == Tool::Crop {
                    lock(&self.shared.show).crop = Some(frame);
                    self.shared.bell.ring(Rung::Once);
                }
            }
            Job::Place(picture, name, middle) => self.step(None, false, |document| {
                document.place(&picture, name, middle);
                Ok(())
            }),
            Job::Start(document) => {
                (self.stroke, self.floating, self.series) = (None, None, None);
                self.document = *document;
                self.history = History::default();
                self.last_end = None;
                self.ends.clear();
                self.around = Around::new(&self.document);
                self.show_all(None);
                self.publish();
            }
            Job::Copy(with_copy) => {
                self.draw();
                with_copy(self.document.clone(), self.history.state());
            }
        }
    }

    /// Draws the new part of the stroke. Returns whether there was one.
    fn draw(&mut self) -> bool {
        let Some(stroke) = &mut self.stroke else { return false };
        let begun = Instant::now();
        let patches = self.workers.install(|| stroke.draw(&mut self.document, &self.around));
        let hand = self.hand.take();
        if patches.is_empty() {
            // The line changes nothing there, but the ring of the brush has to follow the hand.
            if hand.is_some() {
                self.shared.bell.ring(Rung::More);
            }
            return false;
        }
        let patches = patches.into_iter().map(|(i, patch)| (Part::Drawing, i, patch)).collect();
        self.hand_over(patches, hand, begun);
        true
    }

    fn finish(&mut self) {
        if let Some(stroke) = &mut self.stroke {
            stroke.finish();
        }
        self.draw();
        if let Some(stroke) = self.stroke.take()
            && let Some(change) = stroke.into_change(&mut self.document)
        {
            self.workers.install(|| self.history.push(change));
            self.series = None;
        }
    }

    /// Does something to the drawing, then shows what is different.
    fn change(&mut self, what: impl FnOnce(&mut Self)) {
        self.finish();
        let before = self.document.clone();
        what(self);
        self.series = None;
        self.show_changes(&before, true);
        self.publish();
    }

    fn edit(&mut self, edit: Edit) {
        if matches!(edit, Edit::Turn(_)) {
            // The last line ends somewhere else now.
            self.last_end = None;
        }
        // Half of it turned would look strange.
        let whole = matches!(edit, Edit::Turn(_));
        self.step(edit.series(), whole, |document| edit.run(document));
    }

    /// Does something that can be undone. `whole`: it is only seen when all of it is ready.
    fn step(
        &mut self,
        series: Option<(u8, u32)>,
        whole: bool,
        what: impl FnOnce(&mut Document) -> Result<(), &'static str> + Send,
    ) {
        self.finish();
        let before = self.document.clone();
        if let Err(problem) = self.workers.install(|| what(&mut self.document)) {
            self.shared.note(problem);
        }
        if let Some(change) = Change::between(&before, &self.document) {
            let now = Instant::now();
            let goes_on = self.series.is_some_and(|(last, at)| {
                Some(last) == series && now - at < SAME_STEP && !self.history.can_redo()
            });
            if goes_on {
                self.history.go_on();
            } else {
                self.workers.install(|| self.history.push(change));
            }
            self.series = series.map(|series| (series, now));
        }
        self.show_changes(&before, whole);
        self.publish();
    }

    fn show_changes(&mut self, before: &Document, whole: bool) {
        self.around = Around::new(&self.document);
        let size = [self.document.width(), self.document.height()];
        if size == [before.width(), before.height()] {
            let changed = look_changes(before, &self.document);
            self.waiting.extend(changed.into_iter().map(|index| (Part::Drawing, index)));
            if whole {
                // The old picture stays until the new one is complete.
                let mut fresh = lock(&self.shared.fresh);
                fresh.floats = Some(self.floating.is_some());
                fresh.more = !self.waiting.is_empty();
            }
        } else {
            self.show_all(Some(false));
            let mut show = lock(&self.shared.show);
            (show.size, show.fitted) = (size, true);
            show.refit();
        }
        self.show_selection(before);
        while self.show_waiting() {}
    }

    /// Another drawing, or another size.
    fn show_all(&mut self, floats: Option<bool>) {
        let layers = &self.document.layers;
        let filled = |&index: &usize| layers.iter().any(|l| l.tiles.get(index).is_some());
        let all = (0..layers[0].tiles.len()).rev().filter(filled);
        self.waiting = all.map(|index| (Part::Drawing, index)).collect();
        let mut fresh = lock(&self.shared.fresh);
        fresh.patches.clear();
        fresh.started = Some([self.document.width(), self.document.height()]);
        (fresh.lift, fresh.selection, fresh.floats) = (None, None, floats);
        fresh.more = !self.waiting.is_empty();
    }

    fn show_selection(&self, before: &Document) {
        let same = match (&before.selection, &self.document.selection) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if !same {
            let picture = |mask: &Arc<canvas::Mask>| mask.picture(SELECTION_SIDE);
            let new = self.workers.install(|| self.document.selection.as_ref().map(picture));
            lock(&self.shared.fresh).selection = Some(new);
            self.shared.bell.ring(Rung::Once);
        }
    }

    // Something that is moved

    fn lift(&mut self, how: fn(&Document) -> Option<Load>) {
        self.finish();
        if self.floating.is_some() {
            return;
        }
        let document = &self.document;
        let load = can_paint(document).and_then(|()| {
            let load = self.workers.install(|| how(document));
            load.ok_or("There is nothing on this layer, or not in the selection")
        });
        let load = match load {
            Ok(load) => load,
            Err(problem) => {
                lock(&self.shared.settings).tool = Tool::Draw;
                return self.shared.note(problem);
            }
        };
        let bounds = load.piece().bounds();
        let tile = canvas::TILE;
        let first_tile = [bounds[0] / tile, bounds[1] / tile];
        let size = [0, 1].map(|i| ((bounds[i + 2].div_ceil(tile) - first_tile[i]) * tile) as u32);
        let rest = load.piece().rest().iter().cloned().collect();
        let around = load.without().map(Around::new);
        self.floating = Some(Floating { load, around, first_tile, rest });
        let above = self.tiles_that(true);
        let clips = self.tiles_that(false);
        let Some(floating) = &self.floating else { return };
        let piece = floating.piece();
        let changed: BTreeSet<_> =
            piece.rest().iter().map(|(i, _)| *i).chain(above.clone()).collect();
        self.waiting.extend(changed.into_iter().map(|index| (Part::Drawing, index)));
        for (parts, tiles) in
            [([Part::Gone, Part::Add], &above), ([Part::ClipGone, Part::ClipAdd], &clips)]
        {
            for part in parts {
                self.waiting.extend(tiles.iter().map(|&index| (part, index)));
            }
        }
        self.waiting.extend(piece.tiles().filled().map(|(index, _)| (Part::Piece, index)));
        let info = &floating.load.without().unwrap_or(&self.document).active_layer().info;
        lock(&self.shared.show).lifted = Some(Lifted {
            bounds,
            first_tile,
            placement: Placement::at_home(bounds),
            opacity: info.opacity,
            blend: info.blend,
        });
        let mut fresh = lock(&self.shared.fresh);
        fresh.lift = Some(Some((size, [!above.is_empty(), !clips.is_empty()])));
        fresh.more = true;
        drop(fresh);
        while self.show_waiting() {}
        self.shared.refresh_panels();
    }

    /// What the picture is made of: the drawing, or if something from several layers is moved, the
    /// drawing without them.
    fn shown(&self) -> (&Document, &Around) {
        let floating = self.floating.as_ref();
        let without = floating.and_then(|f| f.load.without().zip(f.around.as_ref()));
        without.unwrap_or((&self.document, &self.around))
    }

    /// Where something is on the layers above the active one, or on those clipped to it.
    fn tiles_that(&self, are_above: bool) -> Vec<usize> {
        let (document, around) = self.shown();
        let layers = &document.layers;
        // What it is clipped to goes over everything, and what a folder weakens too.
        let folder = document.folder(document.active_layer().info.folder);
        let all_are = document.group_of(document.active).start != document.active
            || folder.is_some_and(|folder| folder.opacity < 1.0);
        let seen = |index: usize| {
            let above = layers[document.active + 1..].iter();
            all_are
                || above
                    .filter(|layer| layer.info.shown)
                    .any(|layer| layer.tiles.get(index).is_some())
        };
        let all = (0..layers[0].tiles.len()).into_par_iter();
        self.workers.install(|| {
            let there = |i: usize| match are_above {
                true => around.above(document, i).is_some(),
                false => around.clip(document, i).is_some(),
            };
            all.filter(|&i| seen(i) && there(i)).collect()
        })
    }

    fn land(&mut self, how: impl FnOnce(&Load, &mut Document) + Send) {
        lock(&self.shared.show).lifted = None;
        if let Some(floating) = self.floating.take() {
            let before = self.document.clone();
            self.workers.install(|| how(&floating.load, &mut self.document));
            if let Some(change) = Change::between(&before, &self.document) {
                self.workers.install(|| self.history.push(change));
                self.series = None;
            }
            self.waiting.retain(|(part, _)| *part == Part::Drawing);
            // Until now the layers above were not in the picture.
            let old = floating.rest.into_keys().chain(self.tiles_that(true));
            self.waiting.extend(old.map(|index| (Part::Drawing, index)));
            let mut fresh = lock(&self.shared.fresh);
            (fresh.lift, fresh.floats, fresh.more) = (Some(None), Some(false), true);
            drop(fresh);
            self.show_changes(&before, false);
        }
        self.publish();
    }

    /// Makes some of the waiting tiles ready. Returns whether there are more.
    fn show_waiting(&mut self) -> bool {
        if self.waiting.is_empty() || lock(&self.shared.fresh).patches.len() > MOST_WAITING {
            return false;
        }
        let begun = Instant::now();
        let some = self.waiting.split_off(self.waiting.len().saturating_sub(AT_ONCE));
        if self.floating.is_some() && some.iter().any(|(part, _)| *part == Part::Drawing) {
            // The piece is there completely. From here on the drawing is without it.
            lock(&self.shared.fresh).floats = Some(true);
        }
        let patches = self.workers.install(|| {
            some.par_iter().map(|&(part, index)| (part, index, self.look(part, index))).collect()
        });
        self.hand_over(patches, None, begun);
        true
    }

    fn look(&self, part: Part, index: usize) -> Patch {
        let (document, around) = self.shown();
        let own = document.active_layer().tiles.get(index);
        let Some(floating) = &self.floating else {
            let pixels = own.map(|tile| tile.pixels());
            return around.patch(document, index, pixels, false, true);
        };
        let above = || around.above(document, index);
        let clip = || around.clip(document, index);
        let patch = match part {
            Part::Piece => {
                floating.piece().tiles().get(index).map(|tile| Patch::new(tile.pixels()))
            }
            Part::Add => above().map(|above| Patch::flat(&above.add)),
            Part::Gone => above().map(|above| Patch::flat(&above.gone)),
            Part::ClipAdd => clip().map(|clip| Patch::flat(&clip.add)),
            Part::ClipGone => clip().map(|clip| Patch::flat(&clip.gone)),
            Part::Drawing => {
                let rest = floating.rest.get(&index).map_or(own, |rest| rest.as_ref());
                let pixels = rest.map(|tile| tile.pixels());
                Some(around.patch(document, index, pixels, false, false))
            }
        };
        patch.unwrap_or_else(Patch::empty)
    }

    fn hand_over(
        &mut self,
        patches: Vec<(Part, usize, Patch)>,
        hand: Option<Instant>,
        begun: Instant,
    ) {
        let tiles = &self.document.active_layer().tiles;
        let mut fresh = lock(&self.shared.fresh);
        for (part, index, patch) in patches {
            let (mut column, mut row) = tiles.place(index);
            if let (Part::Piece, Some(floating)) = (part, &self.floating) {
                column -= floating.first_tile[0];
                row -= floating.first_tile[1];
            }
            fresh.patches.insert((part, [row as u32, column as u32]), patch);
        }
        fresh.hand = hand.or(fresh.hand);
        fresh.painted += begun.elapsed();
        fresh.more = !self.waiting.is_empty();
        drop(fresh);
        self.shared.bell.ring(if hand.is_some() { Rung::More } else { Rung::Once });
    }

    /// After each job that can change the drawing: tells the others what can be done now.
    fn publish(&mut self) {
        self.finished += 1;
        // Undo also takes back where the last line ended.
        self.last_end = *self.ends.entry(self.history.state()).or_insert(self.last_end);
        self.show_status();
        (self.tell)(Message::Changed);
    }

    fn show_status(&self) {
        let document = &self.document;
        let mut status = lock(&self.shared.status);
        status.layers = document.layers.iter().map(|layer| layer.info.clone()).collect();
        status.folders.clone_from(&document.folders);
        status.active_layer = document.active_layer().info.id;
        status.chosen = document.chosen_ids();
        status.has_selection = document.selection.is_some();
        status.last_end = self.last_end;
        status.can_undo = self.history.can_undo();
        status.can_redo = self.history.can_redo();
        status.state = self.history.state();
        status.finished = self.finished;
        drop(status);
        self.shared.refresh_panels();
    }
}
