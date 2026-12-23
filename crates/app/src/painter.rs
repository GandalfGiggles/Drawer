//! The painter has the drawing and works on its own thread. Nothing else can slow a line down.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use brush::{Brush, Stroke};
use canvas::{Document, History, Patch};
use input::StrokePoint;
use rayon::prelude::*;

use crate::shared::{Rung, Shared, lock};
use crate::studio::{Alarm, Message, Tell};

/// Tiles that are made ready at a time after opening a drawing.
const AT_ONCE: usize = 64;
/// More than this don't wait for the display at a time.
const MOST_WAITING: usize = 512;

const LOOK_AGAIN: Duration = Duration::from_millis(5);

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
        let workers = rayon::ThreadPoolBuilder::new()
            .num_threads(threads.unwrap_or_else(workers))
            .thread_name(|i| format!("painting {i}"))
            .build()
            .expect("threads can be started");
        let document = Document::new(1, 1).expect("a possible size");
        let history = History::default();
        let (stroke, waiting, hand) = (None, Vec::new(), None);
        let finished = 0;
        let mut painter =
            Painter { shared, tell, workers, document, history, stroke, waiting, hand, finished };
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
    stroke: Option<Stroke>,
    /// Tiles that the display has not got yet.
    waiting: Vec<usize>,
    /// When the hand made the newest point of the stroke.
    hand: Option<Instant>,
    finished: u64,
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
                self.stroke = Some(Stroke::new(&self.document, brush, point));
                self.hand = Some(at);
            }
            Job::Move { point, at } => {
                if let Some(stroke) = &mut self.stroke {
                    stroke.add(point);
                    self.hand = Some(at);
                }
            }
            Job::Up { last, at } => {
                if let (Some(stroke), Some(point)) = (&mut self.stroke, last) {
                    stroke.add(point);
                    self.hand = Some(at);
                }
                self.finish();
                self.publish();
            }
            Job::Pick(place) => {
                let Some(color) = self.document.color_at(place) else { return };
                let mut settings = lock(&self.shared.settings);
                settings.brush.color = color;
                drop(settings);
                self.shared.refresh_panels();
            }
            Job::Undo => {
                self.finish();
                let changed = self.history.undo(&mut self.document);
                self.after_history(changed);
            }
            Job::Redo => {
                self.finish();
                let changed = self.history.redo(&mut self.document);
                self.after_history(changed);
            }
            Job::Start(document) => {
                self.stroke = None;
                self.document = *document;
                self.history = History::default();
                let tiles = &self.document.layers[self.document.active].tiles;
                self.waiting = tiles.filled().map(|(index, _)| index).collect();
                self.waiting.reverse(); // They are taken from the end.
                let size = [self.document.width(), self.document.height()];
                let mut fresh = lock(&self.shared.fresh);
                fresh.patches.clear();
                fresh.started = Some(size);
                drop(fresh);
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
        let patches = self.workers.install(|| stroke.draw(&mut self.document));
        if patches.is_empty() {
            return false;
        }
        let hand = self.hand.take();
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
            self.history.push(change);
        }
    }

    fn after_history(&mut self, changed: Option<(u32, Vec<usize>)>) {
        if let Some((_, tiles)) = changed {
            self.waiting.extend(tiles);
            while self.show_waiting() {}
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
        let tiles = &self.document.layers[self.document.active].tiles;
        let patch = |&index: &usize| {
            (index, tiles.get(index).map_or_else(Patch::empty, |tile| Patch::new(tile.pixels())))
        };
        let patches = self.workers.install(|| some.par_iter().map(patch).collect());
        self.hand_over(patches, None, begun);
        true
    }

    fn hand_over(&mut self, patches: Vec<(usize, Patch)>, hand: Option<Instant>, begun: Instant) {
        let tiles = &self.document.layers[self.document.active].tiles;
        let mut fresh = lock(&self.shared.fresh);
        for (index, patch) in patches {
            let (column, row) = tiles.place(index);
            fresh.patches.insert([row as u32, column as u32], patch);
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
        let mut status = lock(&self.shared.status);
        status.can_undo = self.history.can_undo();
        status.can_redo = self.history.can_redo();
        status.state = self.history.state();
        status.finished = self.finished;
        drop(status);
        self.shared.refresh_panels();
        (self.tell)(Message::Changed);
    }
}
