//! Draws by itself, for the speed test. It never touches the real mouse.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use canvas::Adjust;

use crate::shared::{Shared, Tool, lock};
use crate::studio::{Action, Hand, Message, Tell};

/// A good mouse says 1000 times a second where it is.
const EVERY: Duration = Duration::from_millis(1);
const STROKE: Duration = Duration::from_millis(1200);

pub struct Robot {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Robot {
    pub fn start(shared: &Arc<Shared>, tell: &Tell, tool: Tool) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, tell, over) = (Arc::clone(shared), Arc::clone(tell), Arc::clone(&stop));
        let run = move || {
            if tool != Tool::Draw {
                let actions = vec![Action::Use(tool)];
                tell(Message::Panels { output: Box::default(), actions });
            }
            scribble(&shared, &tell, &over);
        };
        let thread = std::thread::Builder::new().name("robot".to_owned()).spawn(run);
        Self { stop, thread: Some(thread.expect("threads can be started")) }
    }
}

impl Drop for Robot {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Big quick loops over the whole space, one stroke after the other.
fn scribble(shared: &Shared, tell: &Tell, stop: &AtomicBool) {
    let begun = Instant::now();
    let mut next = begun;
    let mut stroke = 0;
    while !stop.load(Ordering::Relaxed) {
        let now = Instant::now();
        let time = now - begun;
        let [left, top, right, bottom] = lock(&shared.show).region;
        let t = time.as_secs_f64();
        let place = [
            (left + right) / 2.0 + (right - left) * 0.42 * (t * 4.1).sin(),
            (top + bottom) / 2.0 + (bottom - top) * 0.42 * (t * 5.3 + 1.0).sin(),
        ];
        tell(Message::Hand(Hand::Move(place), now));
        {
            // Every slider at once, back and forth.
            let much = (t * 3.0).sin() as f32;
            let mut settings = lock(&shared.settings);
            settings.adjust = Adjust {
                brightness: much,
                contrast: -much,
                saturation: much,
                warmth: -much,
                hue: much * 180.0,
            };
        }
        let number = time.as_nanos() / STROKE.as_nanos() + 1;
        if number != stroke {
            stroke = number;
            tell(Message::Hand(Hand::Up, now));
            tell(Message::Hand(Hand::Down, now));
        }
        next = (next + EVERY).max(now);
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
    }
    tell(Message::Hand(Hand::Up, Instant::now()));
}
