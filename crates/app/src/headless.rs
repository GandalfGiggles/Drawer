//! Drawer without a window, for tests: everything runs as always, but the pictures go nowhere.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use canvas::Document;
use render::Screen;

use crate::crew::Crew;
use crate::demo;
use crate::options::{LONGEST_TEST, Options};
use crate::panel_thread;
use crate::shared::lock;
use crate::studio::{Hand, Message, Tell};

const PICTURE: [u32; 2] = [1920, 1200];
const PATIENCE: Duration = Duration::from_secs(60);

type Problem = Box<dyn Error>;

pub fn run(options: &Options) -> Result<(), Problem> {
    let mut drawer = Headless::start(options.no_window.unwrap_or(PICTURE), 1.0, options)?;
    if let Some(file) = &options.demo {
        demo::draw(&mut drawer);
        drawer.save(&file.with_extension(project::EXTENSION))?;
        drawer.settle()?;
        let screen = drawer.crew.stop().ok_or("the display stopped")?;
        let colors = screen.look().ok_or("there is no picture")?;
        return write_png(file, screen.size(), &colors);
    }
    if options.speed_test.is_none() {
        return Err("without a window there has to be something to do".into());
    }
    let most = Duration::from_secs(LONGEST_TEST) + PATIENCE;
    let result = drawer.wait_up_to(most, |message| matches!(message, Message::Stop(_)))?;
    drawer.crew.stop();
    match result {
        Message::Stop(result) => result.map_err(Into::into),
        _ => Ok(()),
    }
}

pub fn write_png(file: &Path, [width, height]: [u32; 2], colors: &[u8]) -> Result<(), Problem> {
    let file = std::io::BufWriter::new(std::fs::File::create(file)?);
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.write_header()?.write_image_data(colors)?;
    Ok(())
}

pub struct Headless {
    pub crew: Crew,
    news: Receiver<Message>,
    /// The time of the hand. It can go faster than the real one.
    pub time: Instant,
}

impl Headless {
    pub fn start(size: [u32; 2], scale: f32, options: &Options) -> Result<Self, Problem> {
        let screen = Screen::without_window(size)?;
        let (sender, news) = channel();
        // Nobody listens any more when Drawer closes.
        let tell: Tell = Arc::new(move |message| drop(sender.send(message)));
        let points = size.map(|side| side as f32 / scale);
        let mut first = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, points.into())),
            max_texture_side: Some(screen.max_side() as usize),
            ..Default::default()
        };
        first.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point =
            Some(scale);
        let context = panel_thread::context();
        let crew = Crew::start(screen, options, &tell, context, first, false);
        let mut drawer = Self { crew, news, time: Instant::now() };
        // Now the panels have their places, and the drawing the rest.
        drawer.wait_for(|message| matches!(message, Message::FirstPicture))?;
        Ok(drawer)
    }

    /// Handles news until this one comes.
    pub fn wait_for(&mut self, wanted: impl Fn(&Message) -> bool) -> Result<Message, Problem> {
        self.wait_up_to(PATIENCE, wanted)
    }

    /// Others come all the time, so without an end this could wait for ever.
    fn wait_up_to(
        &mut self,
        most: Duration,
        wanted: impl Fn(&Message) -> bool,
    ) -> Result<Message, Problem> {
        let end = Instant::now() + most;
        loop {
            let message = self.news.recv_timeout(end.saturating_duration_since(Instant::now()))?;
            if wanted(&message) {
                return Ok(message);
            }
            if let Message::Stop(Err(problem)) = message {
                return Err(problem.into());
            }
            self.crew.studio.hear(message);
        }
    }

    /// The drawing after everything that was done until now, and the number of its state.
    pub fn document(&mut self) -> Result<(Document, u64), Problem> {
        let (sender, answer) = channel();
        self.crew.studio.copy(move |document, state| drop(sender.send((document, state))));
        let answer = answer.recv_timeout(PATIENCE)?;
        while let Ok(message) = self.news.try_recv() {
            self.crew.studio.hear(message);
        }
        Ok(answer)
    }

    /// Waits until everything is in the picture.
    pub fn settle(&mut self) -> Result<(), Problem> {
        self.document()?;
        let begun = Instant::now();
        loop {
            {
                let shared = self.crew.shared();
                let show = lock(&shared.show);
                let fresh = lock(&shared.fresh);
                if fresh.is_over() && !show.motion.is_moving() {
                    return Ok(());
                }
            }
            if begun.elapsed() > PATIENCE {
                return Err("the picture never got ready".into());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    pub fn save(&mut self, path: &Path) -> Result<(), Problem> {
        self.crew.studio.hear(Message::SaveTo(Some(path.to_owned())));
        let saved = self.wait_for(|message| matches!(message, Message::Saved { .. }))?;
        let problem = match &saved {
            Message::Saved { result: Err(problem), .. } => Some(problem.clone()),
            _ => None,
        };
        // As in the program, the studio also hears of a save that failed.
        self.crew.studio.hear(saved);
        problem.map_or(Ok(()), |problem| Err(problem.into()))
    }

    pub fn hand(&mut self, hand: Hand) {
        self.crew.studio.hear(Message::Hand(hand, self.time));
    }

    /// Draws a line through these places of the canvas. `speed` is in pixels of the canvas for a
    /// second, at the begin and at the end.
    pub fn line(&mut self, places: &[[f64; 2]], speed: [f64; 2]) {
        const STEP: f64 = 0.002;
        let Some(&first) = places.first() else { return };
        let to_window = |drawer: &Self, place| {
            let show = lock(&drawer.crew.shared().show);
            show.motion.view().to_window(place, show.window())
        };
        let start = to_window(self, first);
        self.hand(Hand::Move(start));
        self.hand(Hand::Down);
        let lengths = places.windows(2).map(|two| distance(two[0], two[1]));
        let whole: f64 = lengths.sum();
        let (mut done, mut passed, mut part) = (0.0, 0.0, 0);
        while done < whole {
            self.time += Duration::from_secs_f64(STEP);
            done += (speed[0] + (speed[1] - speed[0]) * done / whole).max(1.0) * STEP;
            while part + 2 < places.len()
                && passed + distance(places[part], places[part + 1]) < done
            {
                passed += distance(places[part], places[part + 1]);
                part += 1;
            }
            let (from, to) = (places[part], places[part + 1]);
            let way = ((done - passed) / distance(from, to).max(1e-9)).min(1.0);
            let place = [0, 1].map(|i| from[i] + (to[i] - from[i]) * way);
            let place = to_window(self, place);
            self.hand(Hand::Move(place));
        }
        self.hand(Hand::Up);
        self.time += Duration::from_millis(50);
    }
}

fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use canvas::{Edge, Turn, View, pixel_parts};
    use input::Pen;
    use project::ExportAs;
    use render::Lifted;
    use winit::event::TouchPhase;

    use super::*;
    #[cfg(target_os = "macos")]
    use crate::clipboard::Found;
    use crate::edit::Edit;
    use crate::placing;
    use crate::shared::{Crosshair, Middle, Question, Tool};
    use crate::studio::{Action, Answer, Button, Wish};

    const SIZE: [u32; 2] = [1200, 800];

    fn start(canvas: [u32; 2]) -> Headless {
        Headless::start(SIZE, 1.0, &Options { canvas, ..Default::default() }).unwrap()
    }

    /// A folder of its own for each test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("drawer-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn same(a: &Document, b: &Document) -> bool {
        a.paper == b.paper
            && [a.width(), a.height()] == [b.width(), b.height()]
            && a.layers.len() == b.layers.len()
            && a.layers.iter().zip(&b.layers).all(|(a, b)| {
                a.info == b.info
                    && (0..a.tiles.len()).all(|i| match (a.tiles.get(i), b.tiles.get(i)) {
                        (Some(a), Some(b)) => a.pixels()[..] == b.pixels()[..],
                        (None, None) => true,
                        _ => false,
                    })
            })
    }

    fn scribble(drawer: &mut Headless, lines: u32) {
        for i in 0..lines {
            let y = 200.0 + f64::from(i % 9) * 150.0;
            let places = [[150.0, y], [900.0, y + 90.0], [1500.0, y - 60.0]];
            drawer.line(&places, [1500.0, 9000.0]);
        }
    }

    fn act(drawer: &mut Headless, action: Action) {
        drawer.crew.studio.act(action);
    }

    fn question(drawer: &Headless) -> Option<Question> {
        lock(&drawer.crew.shared().status).question.clone()
    }

    #[test]
    fn a_saved_drawing_opens_exactly_as_it_was() {
        let folder = Folder::new("reopen");
        let file = folder.0.join("My first cat \u{1f408}.drawer");
        let mut drawer = start([1700, 1600]);
        lock(&drawer.crew.shared().settings).brush = brush::Brush::ink(37.0, [200, 30, 90]);
        lock(&drawer.crew.shared().settings).speed_pressure = true;
        scribble(&mut drawer, 12);
        act(&mut drawer, Action::ZoomIn);
        drawer.settle().unwrap();
        assert!(drawer.crew.studio.title().starts_with("\u{2022} New drawing"));

        // The first time it asks for a name, then never again.
        act(&mut drawer, Action::Save);
        let name = "Drawing".to_owned();
        assert_eq!(drawer.crew.studio.wish(), Some(Wish::AskWhereToSave { name }));
        drawer.save(&file).unwrap();
        assert!(!drawer.crew.studio.is_unsaved());
        assert!(drawer.crew.studio.title().starts_with("My first cat"));
        for y in [700.0, 800.0] {
            drawer.line(&[[600.0, y], [1000.0, y + 50.0]], [2000.0; 2]);
        }
        act(&mut drawer, Action::Undo);
        drawer.document().unwrap();
        assert!(drawer.crew.studio.is_unsaved());
        act(&mut drawer, Action::Save);
        assert_eq!(drawer.crew.studio.wish(), None);
        let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
        drawer.crew.studio.hear(saved);
        let (before, _) = drawer.document().unwrap();
        let view = lock(&drawer.crew.shared().show).motion.view();
        drawer.crew.stop();

        let options = Options { open: Some(file), ..Default::default() };
        let mut again = Headless::start(SIZE, 1.0, &options).unwrap();
        // It could have been opened before the first picture.
        let begun = Instant::now();
        while !again.crew.studio.title().starts_with("My first cat") {
            assert!(begun.elapsed() < PATIENCE && question(&again).is_none());
            again.document().unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }
        let (after, _) = again.document().unwrap();
        assert!(same(&before, &after));
        assert!(before.layers[0].tiles.filled().count() > 50);
        assert_eq!(lock(&again.crew.shared().show).motion.view(), view);
        let brush = lock(&again.crew.shared().settings).brush;
        assert_eq!((brush.size, brush.color), (37.0, [200, 30, 90]));
        assert!(!again.crew.studio.is_unsaved());
        again.crew.stop();
    }

    #[test]
    fn ink_lands_under_the_pointer() {
        let mut drawer = start([3000, 2000]);
        lock(&drawer.crew.shared().settings).brush = brush::Brush::ink(40.0, [0, 90, 180]);
        let window = [410.0, 333.0];
        drawer.hand(Hand::Move(window));
        drawer.crew.studio.held.shift = true;
        drawer.crew.studio.wheel(1.0, Instant::now()); // Turns.
        drawer.crew.studio.held.shift = false;
        drawer.crew.studio.wheel(-1.0, Instant::now()); // Zooms.
        drawer.settle().unwrap();
        drawer.hand(Hand::Down);
        drawer.hand(Hand::Up);
        drawer.settle().unwrap();
        let view = lock(&drawer.crew.shared().show).motion.view();
        assert!(view.angle.abs() > 0.1);
        let place = view.to_canvas(window, SIZE.map(f64::from));
        let (document, _) = drawer.document().unwrap();
        let pixel = |x: f64, y: f64| {
            let tiles = &document.layers[0].tiles;
            pixel_parts(tiles.pixel(x.round() as usize, y.round() as usize))
        };
        assert_eq!(pixel(place[0], place[1]), [0, 90, 180, 255]);
        assert_eq!(pixel(place[0] + 18.0, place[1]), [0, 90, 180, 255]);
        assert_eq!(pixel(place[0] - 23.0, place[1])[3], 0);

        // And the same place of the window shows it.
        drawer.hand(Hand::Move([1.0, 1.0]));
        let screen = drawer.crew.stop().unwrap();
        let colors = screen.look().unwrap();
        let at = (333 * SIZE[0] as usize + 410) * 3;
        assert_eq!(colors[at..at + 3], [0, 90, 180]);
    }

    #[test]
    fn drawing_goes_on_while_it_saves() {
        let folder = Folder::new("meanwhile");
        let file = folder.0.join("a.drawer");
        let mut drawer = start([1700, 1600]);
        scribble(&mut drawer, 5);
        let (wanted, _) = drawer.document().unwrap();
        // More lines begin before the save is done, or even begun.
        drawer.crew.studio.hear(Message::SaveTo(Some(file.clone())));
        scribble(&mut drawer, 3);
        let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
        drawer.crew.studio.hear(saved);
        drawer.document().unwrap();
        assert!(drawer.crew.studio.is_unsaved());
        // Without the new lines nothing is unsaved.
        for _ in 0..3 {
            act(&mut drawer, Action::Undo);
        }
        drawer.document().unwrap();
        assert!(!drawer.crew.studio.is_unsaved());
        drawer.crew.stop();
        let desk = project::Desk { view: None, brush: brush::Brush::ink(1.0, [0; 3]), own: 0 };
        assert!(same(&wanted, &project::open(&file, desk).unwrap().document));
    }

    #[test]
    fn nothing_is_lost_by_closing() {
        let folder = Folder::new("closing");
        let mut drawer = start([1700, 1600]);
        scribble(&mut drawer, 1);
        // Even in the middle of a stroke.
        drawer.hand(Hand::Down);
        drawer.crew.studio.close();
        assert_eq!(question(&drawer), Some(Question::Unsaved));
        drawer.hand(Hand::Up);
        drawer.crew.studio.close();
        assert_eq!(question(&drawer), Some(Question::Unsaved));
        assert_eq!(drawer.crew.studio.wish(), None);

        act(&mut drawer, Action::Answer(Answer::Cancel));
        assert_eq!((question(&drawer), drawer.crew.studio.wish()), (None, None));

        // Save, but then no name: it stays open.
        drawer.crew.studio.close();
        act(&mut drawer, Action::Answer(Answer::Save));
        assert!(matches!(drawer.crew.studio.wish(), Some(Wish::AskWhereToSave { .. })));
        drawer.crew.studio.hear(Message::SaveTo(None));
        drawer.save(&folder.0.join("no.such.folder").join("a.drawer")).unwrap_err();
        assert_eq!(drawer.crew.studio.wish(), None);

        drawer.crew.studio.close();
        act(&mut drawer, Action::Answer(Answer::Save));
        assert!(matches!(drawer.crew.studio.wish(), Some(Wish::AskWhereToSave { .. })));
        drawer.save(&folder.0.join("a.drawer")).unwrap();
        assert_eq!(drawer.crew.studio.wish(), Some(Wish::Close));
        assert!(folder.0.join("a.drawer").exists());
        drawer.crew.stop();
    }

    /// The painter needs a moment for a stroke. Closing in that moment must not lose it.
    /// The hand can be where a line changes nothing. What is around the brush has to be with it.
    #[test]
    fn the_ring_of_the_brush_follows_the_hand_even_if_nothing_is_painted() {
        let options = Options { canvas: [600, 400], brush: Some(100.0), ..Default::default() };
        let mut drawer = Headless::start(SIZE, 1.0, &options).unwrap();
        // With space around the paper.
        act(&mut drawer, Action::FullSize);
        drawer.settle().unwrap();
        drawer.line(&[[-50.0, 200.0], [650.0, 200.0]], [5000.0; 2]);
        let next_picture = |drawer: &Headless| {
            let (sender, picture) = channel();
            lock(&drawer.crew.shared().show).copy = Some(sender);
            picture
        };
        for case in ["ink on ink", "beside the paper", "an eraser over nothing", "a hidden layer"] {
            let [from, to] = match case {
                "ink on ink" => [[200.0, 200.0], [300.0, 200.0]],
                "beside the paper" => [[-80.0, 200.0], [-80.0, 350.0]],
                _ => [[150.0, 60.0], [450.0, 60.0]],
            };
            if case == "an eraser over nothing" {
                act(&mut drawer, Action::Eraser);
            } else if case == "a hidden layer" {
                let id = drawer.document().unwrap().0.layers[0].info.id;
                act(&mut drawer, Action::Edit(Edit::Show(id, false)));
            }
            let start = to_window(&drawer, from);
            drawer.hand(Hand::Move(start));
            drawer.hand(Hand::Down);
            assert!(drawer.crew.studio.is_busy(), "{case}");
            drawer.settle().unwrap();
            // Until no more pictures come by themselves.
            std::thread::sleep(crate::display::AFTERGLOW * 2);
            let before = next_picture(&drawer);
            drawer.crew.shared().bell.ring(crate::shared::Rung::Once);
            let before = before.recv_timeout(PATIENCE).unwrap();
            let after = next_picture(&drawer);
            let end = to_window(&drawer, to);
            drawer.hand(Hand::Move(end));
            let after = after.recv_timeout(Duration::from_secs(2));
            assert!(after.is_ok_and(|after| after != before), "{case}");
            drawer.hand(Hand::Up);
        }
        drawer.crew.stop();
    }

    #[test]
    fn a_stroke_counts_before_it_is_painted() {
        let mut drawer = start([1700, 1600]);
        drawer.document().unwrap();
        assert!(!drawer.crew.studio.is_unsaved());
        drawer.hand(Hand::Move([600.0, 400.0]));
        drawer.hand(Hand::Down);
        drawer.hand(Hand::Up);
        // Without listening to the painter in between.
        assert!(drawer.crew.studio.is_unsaved());
        drawer.document().unwrap();
        assert!(drawer.crew.studio.is_unsaved());
        act(&mut drawer, Action::Undo);
        drawer.document().unwrap();
        assert!(!drawer.crew.studio.is_unsaved());
        drawer.crew.stop();
    }

    #[test]
    fn a_failed_save_says_so_and_does_not_close() {
        let folder = Folder::new("failing");
        let mut drawer = start([1700, 1600]);
        scribble(&mut drawer, 1);
        drawer.document().unwrap();
        drawer.crew.studio.close();
        act(&mut drawer, Action::Answer(Answer::Save));
        drawer.crew.studio.wish().unwrap();
        let nowhere = folder.0.join("no such folder").join("a.drawer");
        drawer.crew.studio.hear(Message::SaveTo(Some(nowhere)));
        let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
        drawer.crew.studio.hear(saved);
        assert!(matches!(question(&drawer), Some(Question::Problem(_))));
        assert_eq!(drawer.crew.studio.wish(), None);
        assert!(drawer.crew.studio.is_unsaved());
        drawer.crew.stop();
    }

    #[test]
    fn a_broken_file_changes_nothing() {
        let folder = Folder::new("broken");
        let file = folder.0.join("broken.drawer");
        std::fs::write(&file, "This is not a drawing.").unwrap();
        let mut drawer = start([1700, 1600]);
        scribble(&mut drawer, 1);
        let (before, _) = drawer.document().unwrap();
        act(&mut drawer, Action::Open);
        act(&mut drawer, Action::Answer(Answer::DontSave));
        assert_eq!(drawer.crew.studio.wish(), Some(Wish::AskWhatToOpen));
        drawer.crew.studio.hear(Message::OpenFrom(Some(file.clone())));
        let opened = drawer.wait_for(|m| matches!(m, Message::Opened { .. })).unwrap();
        drawer.crew.studio.hear(opened);
        assert!(matches!(question(&drawer), Some(Question::Problem(_))));
        assert!(same(&before, &drawer.document().unwrap().0));
        assert!(drawer.crew.studio.is_unsaved());
        assert_eq!(std::fs::read(&file).unwrap(), b"This is not a drawing.");
        drawer.crew.stop();
    }

    /// A big file, or one that has to come from the cloud first, takes a while. Everything goes on
    /// meanwhile, saving too.
    /// Such as on the other computer, in a folder that is the same on both.
    #[test]
    fn what_somebody_else_has_saved_is_kept_beside_it() {
        let folder = Folder::new("two-versions");
        let file = folder.0.join("cat.drawer");
        let options = Options { canvas: [900, 600], ..Default::default() };
        let mut drawer = Headless::start(SIZE, 1.0, &options).unwrap();
        drawer.line(&[[500.0, 400.0], [900.0, 500.0]], [1000.0; 2]);
        drawer.save(&file).unwrap();
        let theirs = || {
            let mut opened = project::open(&file, desk()).unwrap();
            opened.document.new_layer();
            project::save(&opened.document, &opened.desk, &file, Some(&opened.saved)).unwrap();
            opened.document
        };
        let first = theirs();
        drawer.line(&[[500.0, 100.0], [800.0, 200.0]], [1000.0; 2]);
        act(&mut drawer, Action::Save);
        let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
        drawer.crew.studio.hear(saved);
        let (yours, other) = ("cat.drawer".into(), "cat (other version).drawer".into());
        assert_eq!(question(&drawer), Some(Question::TwoVersions { yours, other }));
        assert!(!drawer.crew.studio.is_unsaved());
        act(&mut drawer, Action::Answer(Answer::Cancel));
        assert_eq!(question(&drawer), None);
        let (mine, _) = drawer.document().unwrap();
        let open = |name: &str| project::open(&folder.0.join(name), desk()).unwrap().document;
        assert!(same(&open("cat.drawer"), &mine));
        assert!(same(&open("cat (other version).drawer"), &first));

        // Whoever is on the way out hears it too, and then goes.
        theirs();
        drawer.line(&[[500.0, 500.0], [700.0, 300.0]], [1000.0; 2]);
        drawer.crew.studio.close();
        act(&mut drawer, Action::Answer(Answer::Save));
        let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
        drawer.crew.studio.hear(saved);
        assert!(matches!(question(&drawer), Some(Question::TwoVersions { .. })));
        assert_eq!(drawer.crew.studio.wish(), None);
        act(&mut drawer, Action::Answer(Answer::Cancel));
        assert_eq!((question(&drawer), drawer.crew.studio.wish()), (None, Some(Wish::Close)));
        assert!(folder.0.join("cat (other version 2).drawer").is_file());
        drawer.crew.stop();
    }

    /// Many press Cmd+S twice. The second one must not go to the old name of the drawing.
    #[cfg(target_os = "macos")]
    #[test]
    fn saving_twice_after_a_rename_makes_no_second_file() {
        let folder = Folder::new("saving-twice");
        let [old, new] = ["cat.drawer", "dog.drawer"].map(|name| folder.0.join(name));
        let mut drawer = start([900, 600]);
        drawer.save(&old).unwrap();
        std::fs::rename(&old, &new).unwrap();
        act(&mut drawer, Action::Save);
        drawer.line(&[[200.0, 200.0], [700.0, 400.0]], [2000.0; 2]);
        act(&mut drawer, Action::Save);
        for _ in 0..2 {
            let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
            drawer.crew.studio.hear(saved);
        }
        assert!(!old.exists(), "there is a second file under the old name");
        assert!(drawer.crew.studio.title().starts_with("dog"), "{}", drawer.crew.studio.title());
        let kept = project::open(&new, desk()).unwrap().document;
        assert!(same(&kept, &drawer.document().unwrap().0));
        drawer.crew.stop();
    }

    /// A second save that is still under way must not give its name to a drawing that was made
    /// meanwhile, which the next save would then put into the old file.
    #[test]
    fn a_new_drawing_does_not_get_the_name_of_the_one_before() {
        let folder = Folder::new("saving-new");
        let [one, picture] = ["one.drawer", "new.png"].map(|name| folder.0.join(name));
        let mut drawer = start([900, 600]);
        drawer.save(&one).unwrap();
        act(&mut drawer, Action::Save);
        act(&mut drawer, Action::Save);
        let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
        drawer.crew.studio.hear(saved);
        act(&mut drawer, Action::New);
        act(&mut drawer, Action::Answer(Answer::Create([800, 600])));
        // The files thread does one thing after the other: once the picture is out, nothing of
        // before is on its way any more.
        drawer.crew.studio.hear(Message::ExportTo(Some(picture)));
        let exported = drawer.wait_for(|m| matches!(m, Message::Exported { .. })).unwrap();
        drawer.crew.studio.hear(exported);
        assert_eq!(drawer.crew.studio.title(), "New drawing - Drawer");
        drawer.crew.stop();
    }

    /// The first save can take long, such as to a disk in the network.
    #[test]
    fn a_place_that_is_chosen_during_a_save_comes_next() {
        let folder = Folder::new("chosen-later");
        let [one, two] = ["one.drawer", "two.drawer"].map(|name| folder.0.join(name));
        let mut drawer = start([900, 600]);
        drawer.save(&one).unwrap();
        act(&mut drawer, Action::Save);
        drawer.crew.studio.hear(Message::SaveTo(Some(two.clone())));
        drawer.line(&[[200.0, 200.0], [700.0, 400.0]], [2000.0; 2]);
        // It is not done with the first one, so this has to wait for both.
        act(&mut drawer, Action::New);
        assert_eq!(question(&drawer), None);
        for title in ["\u{2022} one - Drawer", "two - Drawer"] {
            let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
            drawer.crew.studio.hear(saved);
            assert_eq!(drawer.crew.studio.title(), title);
        }
        assert!(matches!(question(&drawer), Some(Question::NewSize(_))));
        let now = drawer.document().unwrap().0;
        assert!(same(&now, &project::open(&two, desk()).unwrap().document));
        assert!(!same(&now, &project::open(&one, desk()).unwrap().document));
        drawer.crew.stop();
    }

    /// What a crash left behind can take the place of a drawing that is just being saved.
    #[test]
    fn news_about_an_earlier_drawing_says_nothing_about_this_one() {
        let folder = Folder::new("earlier");
        let [one, two] = ["one.drawer", "two.drawer"].map(|name| folder.0.join(name));
        let mut drawer = start([900, 600]);
        drawer.save(&one).unwrap();
        act(&mut drawer, Action::Save);
        let result = Ok((Box::new(Document::new(800, 600).unwrap()), desk()));
        let (original, outdated, known) = (Some(two.clone()), false, None);
        drawer.crew.studio.hear(Message::Restored { original, outdated, known, result });
        for _ in 0..2 {
            let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
            drawer.crew.studio.hear(saved);
            assert!(drawer.crew.studio.title().contains("two"), "{}", drawer.crew.studio.title());
            act(&mut drawer, Action::Save);
        }
        drawer.crew.stop();
        let width = |path: &Path| project::open(path, desk()).unwrap().document.width();
        assert_eq!((width(&one), width(&two)), (900, 800));
    }

    /// A drawing is renamed in Finder to keep it, and then saved under its old name.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_name_chosen_in_the_save_window_is_the_one_that_is_written() {
        let folder = Folder::new("chosen-name");
        let [old, aside] = ["cat.drawer", "cat kept.drawer"].map(|name| folder.0.join(name));
        let mut drawer = start([900, 600]);
        drawer.save(&old).unwrap();
        std::fs::rename(&old, &aside).unwrap();
        let before = std::fs::read(&aside).unwrap();
        drawer.line(&[[200.0, 200.0], [700.0, 400.0]], [2000.0; 2]);
        act(&mut drawer, Action::SaveAs);
        assert!(matches!(drawer.crew.studio.wish(), Some(Wish::AskWhereToSave { .. })));
        drawer.save(&old).unwrap();
        assert!(old.exists(), "the chosen name was not written");
        assert!(std::fs::read(&aside).unwrap() == before, "the renamed one was written over");
        drawer.crew.stop();
    }

    /// Somebody else changed the drawing, and meanwhile another file was on its way in.
    #[test]
    fn a_file_that_loads_meanwhile_does_not_make_drawer_forget_this_one() {
        for picture in [false, true] {
            let folder = Folder::new(if picture { "forgetting-png" } else { "forgetting" });
            let file = folder.0.join("cat.drawer");
            let other = folder.0.join(if picture { "dog.png" } else { "dog.drawer" });
            let dog = Document::new(800, 600).unwrap();
            if picture {
                project::export(&dog, &other, ExportAs::Paper).unwrap();
            } else {
                project::save(&dog, &desk(), &other, None).unwrap();
            }
            let mut drawer = start([900, 600]);
            drawer.save(&file).unwrap();
            // Such as on the other computer.
            let mut theirs = project::open(&file, desk()).unwrap();
            theirs.document.new_layer();
            project::save(&theirs.document, &theirs.desk, &file, Some(&theirs.saved)).unwrap();
            // Another file is opened, and something is drawn before it arrives.
            drawer.crew.studio.hear(Message::OpenFrom(Some(other)));
            drawer.line(&[[200.0, 200.0], [700.0, 400.0]], [2000.0; 2]);
            let arrived = drawer
                .wait_for(|m| matches!(m, Message::Opened { .. } | Message::Picture { .. }))
                .unwrap();
            drawer.crew.studio.hear(arrived);
            assert_eq!(question(&drawer), Some(Question::Unsaved));
            act(&mut drawer, Action::Answer(Answer::Save));
            let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
            drawer.crew.studio.hear(saved);
            let aside = folder.0.join("cat (other version).drawer");
            assert!(aside.is_file(), "what somebody else saved is gone ({picture})");
            let layers = project::open(&aside, desk()).unwrap().document.layers.len();
            assert_eq!(layers, theirs.document.layers.len());
            drawer.crew.stop();
        }
    }

    #[test]
    fn a_save_while_another_file_loads_stays_with_its_own_drawing() {
        let folder = Folder::new("saving-loading");
        let [one, two] = ["one.drawer", "two.drawer"].map(|name| folder.0.join(name));
        let mut drawer = start([1700, 1600]);
        scribble(&mut drawer, 2);
        drawer.save(&two).unwrap();
        act(&mut drawer, Action::Undo);
        drawer.save(&one).unwrap();
        let (first, _) = drawer.document().unwrap();

        // The other one is asked for, and then comes Cmd+S, out of habit.
        drawer.crew.studio.hear(Message::OpenFrom(Some(two.clone())));
        act(&mut drawer, Action::Save);
        let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
        drawer.crew.studio.hear(saved);
        let begun = Instant::now();
        while !drawer.crew.studio.title().starts_with("two")
            && begun.elapsed() < Duration::from_secs(5)
        {
            drawer.document().unwrap();
            std::thread::sleep(Duration::from_millis(5));
        }
        act(&mut drawer, Action::Save);
        let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
        drawer.crew.studio.hear(saved);
        let kept = project::open(&one, desk()).unwrap().document;
        assert!(same(&first, &kept), "the first drawing was saved over");
        assert!(drawer.crew.studio.title().starts_with("two"));
        let second = project::open(&two, desk()).unwrap().document;
        assert!(same(&second, &drawer.document().unwrap().0));
        drawer.crew.stop();
    }

    #[test]
    fn what_is_drawn_while_another_file_loads_is_not_thrown_away() {
        let folder = Folder::new("drawn-loading");
        let other = folder.0.join("other.drawer");
        project::save(&Document::new(800, 600).unwrap(), &desk(), &other, None).unwrap();
        // A whole stroke, and one that is still on its way when the file arrives.
        for lifted in [true, false] {
            let mut drawer = start([1700, 1600]);
            drawer.crew.studio.hear(Message::OpenFrom(Some(other.clone())));
            if lifted {
                drawer.line(&[[200.0, 200.0], [900.0, 700.0]], [2000.0; 2]);
            } else {
                drawer.hand(Hand::Move([600.0, 400.0]));
                drawer.hand(Hand::Down);
            }
            let opened = drawer.wait_for(|m| matches!(m, Message::Opened { .. })).unwrap();
            drawer.crew.studio.hear(opened);
            assert_eq!(question(&drawer), Some(Question::Unsaved));
            if !lifted {
                drawer.hand(Hand::Up);
            }
            let (document, _) = drawer.document().unwrap();
            assert_eq!(document.width(), 1700);
            assert!(document.layers[0].tiles.filled().count() > 0);
            // Then the other one is read again, and comes.
            act(&mut drawer, Action::Answer(Answer::DontSave));
            let opened = drawer.wait_for(|m| matches!(m, Message::Opened { .. })).unwrap();
            drawer.crew.studio.hear(opened);
            assert_eq!(question(&drawer), None);
            assert_eq!(drawer.document().unwrap().0.width(), 800);
            drawer.crew.stop();
        }
    }

    #[test]
    fn copies_leave_the_real_file_alone() {
        let folder = Folder::new("copies");
        let file = folder.0.join("cat.drawer");
        let mut drawer = start([1700, 1600]);
        scribble(&mut drawer, 2);
        drawer.save(&file).unwrap();
        let before = std::fs::read(&file).unwrap();
        scribble(&mut drawer, 1);
        for number in [2, 3] {
            act(&mut drawer, Action::SaveNumbered);
            let saved = drawer.wait_for(|m| matches!(m, Message::CopySaved { .. })).unwrap();
            let Message::CopySaved { path, result } = saved else { unreachable!() };
            assert_eq!(result, Ok(()));
            assert_eq!(path, folder.0.join(format!("cat {number}.drawer")));
        }
        assert_eq!(std::fs::read(&file).unwrap(), before);
        // The drawing itself is still not saved.
        assert!(drawer.crew.studio.is_unsaved());
        assert!(drawer.crew.studio.title().contains("cat -"));
        drawer.crew.stop();
    }

    #[test]
    fn a_new_drawing_gets_its_size() {
        let mut drawer = start([1700, 1600]);
        act(&mut drawer, Action::New);
        assert_eq!(question(&drawer), Some(Question::NewSize([1700, 1600])));
        // Too big for any graphics chip.
        act(&mut drawer, Action::Answer(Answer::Create([200_000, 100])));
        assert!(matches!(question(&drawer), Some(Question::Problem(_))));
        act(&mut drawer, Action::Answer(Answer::Cancel));
        act(&mut drawer, Action::New);
        act(&mut drawer, Action::Answer(Answer::Create([640, 480])));
        let (document, state) = drawer.document().unwrap();
        assert_eq!([document.width(), document.height(), state as u32], [640, 480, 0]);
        assert!(!drawer.crew.studio.is_unsaved());
        drawer.crew.stop();
    }

    #[test]
    fn clicks_beside_the_drawing_space_do_not_draw() {
        let mut drawer = start([1700, 1600]);
        let press = |drawer: &mut Headless, place: [f64; 2]| {
            drawer.hand(Hand::Move(place));
            let used = drawer.crew.studio.button_down(Button::Left, drawer.time);
            drawer.crew.studio.button_up(Button::Left, drawer.time);
            used
        };
        assert!(!press(&mut drawer, [300.0, 5.0]) && !press(&mut drawer, [300.0, 795.0]));
        lock(&drawer.crew.shared().show).covered = true;
        assert!(!press(&mut drawer, [600.0, 400.0]));
        lock(&drawer.crew.shared().show).covered = false;
        assert!(press(&mut drawer, [600.0, 400.0]));
        assert_eq!(drawer.document().unwrap().0.layers[0].tiles.filled().count(), 1);
        drawer.crew.stop();
    }

    #[test]
    fn moving_the_drawing_does_not_draw() {
        let mut drawer = start([1700, 1600]);
        let view = |drawer: &Headless| lock(&drawer.crew.shared().show).motion.view();
        let before = view(&drawer);
        for (space, turn, button) in [
            (true, false, Button::Left),
            (false, false, Button::Middle),
            (false, true, Button::Left),
        ] {
            (drawer.crew.studio.held.space, drawer.crew.studio.held.turn) = (space, turn);
            drawer.hand(Hand::Move([500.0, 300.0]));
            assert!(drawer.crew.studio.button_down(button, drawer.time));
            for i in 1..=20 {
                drawer.hand(Hand::Move([500.0 + f64::from(i) * 5.0, 300.0]));
            }
            // Another button in between means nothing.
            let other = if button == Button::Left { Button::Middle } else { Button::Left };
            drawer.crew.studio.button_up(other, drawer.time);
            assert!(drawer.crew.studio.is_busy());
            drawer.crew.studio.button_up(button, drawer.time);
            assert!(!drawer.crew.studio.is_busy());
        }
        let after = view(&drawer);
        assert!(after.angle.abs() > 0.1 && after.zoom == before.zoom);
        let moved = (after.middle[0] - before.middle[0]) * after.zoom;
        assert!((moved + 200.0).abs() < 40.0, "{moved}");
        assert_eq!(drawer.document().unwrap().1, 0);
        drawer.crew.stop();
    }

    #[test]
    fn a_stroke_ends_even_if_the_pointer_is_gone() {
        let mut drawer = start([1700, 1600]);
        drawer.hand(Hand::Move([600.0, 400.0]));
        drawer.hand(Hand::Down);
        drawer.hand(Hand::Move([700.0, 420.0]));
        drawer.crew.studio.mouse(None, drawer.time);
        drawer.hand(Hand::Up);
        let (_, state) = drawer.document().unwrap();
        assert!(state != 0 && !drawer.crew.studio.is_busy());
        act(&mut drawer, Action::Undo);
        assert_eq!(drawer.document().unwrap().1, 0);
        drawer.crew.stop();
    }

    #[test]
    fn a_save_in_the_middle_of_a_line_does_not_count_once_the_line_is_undone() {
        let folder = Folder::new("half");
        let file = folder.0.join("a.drawer");
        let mut drawer = start([1700, 1600]);
        drawer.line(&[[200.0, 200.0], [900.0, 200.0]], [2000.0; 2]);
        drawer.save(&file).unwrap();
        drawer.hand(Hand::Move([400.0, 400.0]));
        drawer.hand(Hand::Down);
        drawer.hand(Hand::Move([700.0, 450.0]));
        act(&mut drawer, Action::Save);
        let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
        drawer.crew.studio.hear(saved);
        drawer.hand(Hand::Up);
        act(&mut drawer, Action::Undo);
        drawer.document().unwrap();
        // The file has a part of the line, which the drawing has not.
        assert!(drawer.crew.studio.is_unsaved());
        drawer.crew.stop();
    }

    #[test]
    fn an_autosave_in_the_middle_of_a_line_is_made_again_once_the_line_is_undone() {
        let folder = Folder::new("half-recovered");
        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        drawer.line(&[[200.0, 200.0], [900.0, 200.0]], [2000.0; 2]);
        drawer.document().unwrap();
        drawer.hand(Hand::Move([400.0, 400.0]));
        drawer.hand(Hand::Down);
        drawer.hand(Hand::Move([700.0, 450.0]));
        autosave(&mut drawer);
        drawer.hand(Hand::Up);
        act(&mut drawer, Action::Undo);
        // Waits for another one. The first has a part of the line, which the drawing has not.
        autosave(&mut drawer);
        drawer.crew.stop();
    }

    fn with_recovery(folder: &Folder) -> Options {
        let recovery = Some(folder.0.join("recovery"));
        Options { canvas: [1700, 1600], recovery, ..Default::default() }
    }

    fn autosave(drawer: &mut Headless) {
        drawer.document().unwrap();
        drawer.crew.studio.autosave();
        let done = drawer.wait_for(|m| matches!(m, Message::Recovered(_))).unwrap();
        assert!(matches!(done, Message::Recovered(Ok(()))));
    }

    fn recovery_files(folder: &Folder) -> usize {
        std::fs::read_dir(folder.0.join("recovery")).map_or(0, |files| files.count())
    }

    /// Runs only as a part of the next test, which kills it.
    #[test]
    fn drawing_until_killed() {
        let Some(folder) = std::env::var_os("DRAWER_TEST_CRASH") else { return };
        let folder = Folder(folder.into());
        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        scribble(&mut drawer, 2);
        drawer.save(&folder.0.join("cat.drawer")).unwrap();
        scribble(&mut drawer, 3);
        autosave(&mut drawer);
        let mut hand = scribble_more(&mut drawer);
        autosave(&mut drawer);
        project::save(&drawer.document().unwrap().0, &desk(), &folder.0.join("wanted"), None)
            .unwrap();
        std::fs::write(folder.0.join("ready"), "").unwrap();
        loop {
            hand += 1;
            std::thread::sleep(Duration::from_millis(50 + hand % 2));
        }
    }

    fn scribble_more(drawer: &mut Headless) -> u64 {
        act(drawer, Action::Eraser);
        drawer.line(&[[200.0, 200.0], [1500.0, 900.0]], [6000.0; 2]);
        1
    }

    fn desk() -> project::Desk {
        project::Desk { view: None, brush: brush::Brush::ink(1.0, [0; 3]), own: 0 }
    }

    #[test]
    fn a_crash_loses_nothing_that_was_autosaved() {
        let folder = Folder::new("crash");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "headless::tests::drawing_until_killed"])
            .env("DRAWER_TEST_CRASH", &folder.0)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let begun = Instant::now();
        while !folder.0.join("ready").exists() && begun.elapsed() < PATIENCE {
            std::thread::sleep(Duration::from_millis(20));
        }
        // While it runs, its drawing is offered to nobody.
        let other = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        assert_eq!(question(&other), None);
        other.crew.stop();
        child.kill().unwrap();
        child.wait().unwrap();
        let file = folder.0.join("cat.drawer");
        let saved_by_user = std::fs::read(&file).unwrap();

        // Asked twice, because "Not now" must not lose it.
        for answer in [Answer::Cancel, Answer::Restore] {
            let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
            let begun = Instant::now();
            while question(&drawer).is_none() {
                assert!(begun.elapsed() < PATIENCE);
                drawer.document().unwrap();
            }
            let asked = question(&drawer);
            assert!(matches!(asked, Some(Question::Recover { name, .. }) if name == "cat"));
            act(&mut drawer, Action::Answer(answer));
            if answer == Answer::Cancel {
                drawer.crew.stop();
                continue;
            }
            let done = drawer.wait_for(|m| matches!(m, Message::Recovered(_))).unwrap();
            assert!(matches!(done, Message::Recovered(Ok(()))));
            let wanted = project::open(&folder.0.join("wanted"), desk()).unwrap().document;
            assert!(same(&wanted, &drawer.document().unwrap().0));
            // It belongs to the old file, but is not saved there until the user does it.
            assert!(drawer.crew.studio.title().starts_with("\u{2022} cat"));
            assert!(std::fs::read(&file).unwrap() == saved_by_user);
            // The old one is gone, the own one is there.
            assert_eq!(recovery_files(&folder), 2);
            act(&mut drawer, Action::Save);
            let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
            drawer.crew.studio.hear(saved);
            assert!(!drawer.crew.studio.is_unsaved());
            assert!(same(&wanted, &project::open(&file, desk()).unwrap().document));
            drawer.crew.stop();
        }
        assert_eq!(recovery_files(&folder), 0);
    }

    /// What a crashed Drawer leaves: a drawing, an hour ago, and a lock that nobody holds. Then
    /// the next one restores it.
    /// Drawer after a crash. It asks what to do with a drawing that is 800 pixels wide.
    fn crashed(folder: &Folder, lock_text: &str) -> Headless {
        let recovery = folder.0.join("recovery");
        std::fs::create_dir_all(&recovery).unwrap();
        let left = recovery.join("1-1.drawer");
        project::save(&Document::new(800, 600).unwrap(), &desk(), &left, None).unwrap();
        std::fs::write(recovery.join("1-1.lock"), lock_text).unwrap();
        written_hours_ago(&left, 1);
        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(folder)).unwrap();
        let begun = Instant::now();
        while question(&drawer).is_none() {
            assert!(begun.elapsed() < PATIENCE);
            drawer.document().unwrap();
        }
        drawer
    }

    fn restore(folder: &Folder, lock_text: &str) -> Headless {
        let mut drawer = crashed(folder, lock_text);
        act(&mut drawer, Action::Answer(Answer::Restore));
        let restored = drawer.wait_for(|m| matches!(m, Message::Restored { .. })).unwrap();
        drawer.crew.studio.hear(restored);
        assert!(drawer.crew.studio.title().starts_with("\u{2022} cat"));
        drawer
    }

    fn written_hours_ago(path: &Path, hours: u64) {
        let time = std::time::SystemTime::now() - Duration::from_secs(3600 * hours);
        std::fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
    }

    /// After "Not now" the user can go on with the file and save newer work in it. Or that comes
    /// from another computer, and then the time of the file says nothing.
    #[test]
    fn what_is_restored_does_not_take_over_a_newer_file() {
        for (hours, note, newer) in [
            (2, None, false),
            (0, None, true),
            (2, Some(true), false),
            (0, Some(true), false),
            (2, Some(false), true),
            (0, Some(false), true),
        ] {
            let folder = Folder::new("outdated");
            let file = folder.0.join("cat.drawer");
            let document = Document::new(900, 600).unwrap();
            let saved = project::save(&document, &desk(), &file, None).unwrap();
            written_hours_ago(&file, hours);
            // Whether it is still the file that the crashed Drawer knew.
            let note = note.map(|same| if same { saved.note() } else { "1 2".to_owned() });
            let name = file.to_str().unwrap();
            let text = note.map_or(name.to_owned(), |note| format!("{name}\0{note}"));
            let mut drawer = restore(&folder, &text);
            act(&mut drawer, Action::Save);
            let asked = drawer.crew.studio.wish();
            if newer {
                assert_eq!(asked, Some(Wish::AskWhereToSave { name: "cat".to_owned() }));
            } else {
                assert_eq!(asked, None);
                let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
                drawer.crew.studio.hear(saved);
                assert_eq!(question(&drawer), None);
            }
            drawer.crew.stop();
            let kept = project::open(&file, desk()).unwrap().document;
            assert_eq!(kept.width(), if newer { 900 } else { 800 });
        }
    }

    /// After a crash the program that syncs folders can be slower than the user.
    #[test]
    fn what_arrives_after_restoring_is_kept_too() {
        let folder = Folder::new("synced-late");
        let file = folder.0.join("cat.drawer");
        let (one, two) = (Document::new(900, 600).unwrap(), Document::new(700, 600).unwrap());
        let known = project::save(&one, &desk(), &file, None).unwrap();
        let mut drawer = restore(&folder, &format!("{}\0{}", file.display(), known.note()));
        project::save(&two, &desk(), &file, Some(&known)).unwrap();
        written_hours_ago(&file, 2);
        act(&mut drawer, Action::Save);
        let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
        drawer.crew.studio.hear(saved);
        assert!(matches!(question(&drawer), Some(Question::TwoVersions { .. })));
        drawer.crew.stop();
        let width =
            |name: &str| project::open(&folder.0.join(name), desk()).unwrap().document.width();
        assert_eq!((width("cat.drawer"), width("cat (other version).drawer")), (800, 700));
    }

    /// Autosave fails, such as on a full disk. What it wrote before must not be taken for the
    /// drawing that comes next.
    #[cfg(unix)]
    #[test]
    fn a_failed_autosave_does_not_give_one_drawing_to_another() {
        use std::os::unix::fs::PermissionsExt;
        let folder = Folder::new("mixed-recovery");
        let dog = folder.0.join("dog.drawer");
        project::save(&Document::new(800, 600).unwrap(), &desk(), &dog, None).unwrap();
        let recovery = folder.0.join("recovery");
        let may = |mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(&recovery, mode).unwrap();
        };
        let fails = |drawer: &mut Headless| {
            drawer.document().unwrap();
            drawer.crew.studio.autosave();
            let done = drawer.wait_for(|m| matches!(m, Message::Recovered(_))).unwrap();
            assert!(matches!(done, Message::Recovered(Err(_))));
            drawer.crew.studio.hear(done);
        };
        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        scribble(&mut drawer, 1);
        autosave(&mut drawer);
        may(0o500);
        scribble(&mut drawer, 1);
        fails(&mut drawer);
        may(0o700);

        drawer.crew.studio.open_this(dog);
        act(&mut drawer, Action::Answer(Answer::DontSave));
        let opened = drawer.wait_for(|m| matches!(m, Message::Opened { .. })).unwrap();
        drawer.crew.studio.hear(opened);
        scribble(&mut drawer, 1);
        // Once more nothing can be written. Removing still works, as on a full disk.
        let mut files = std::fs::read_dir(&recovery).unwrap().map(|file| file.unwrap().path());
        let lock = files.find(|path| path.extension().is_some_and(|e| e == "lock")).unwrap();
        std::fs::create_dir(lock.with_extension("drawer.part")).unwrap();
        fails(&mut drawer);
        // Drawer crashes.
        drawer.crew.studio.rescue();
        drawer.crew.stop();
        // Whatever the next start offers, it is not the first drawing under the second name.
        let left = std::fs::read_dir(&recovery).unwrap().map(|file| file.unwrap().path());
        for path in left.filter(|path| path.extension().is_some_and(|e| e == "drawer")) {
            assert_eq!(project::open(&path, desk()).unwrap().document.width(), 800);
        }
    }

    /// A big file, or one from the cloud, takes a while. A place that is chosen meanwhile is for
    /// the drawing that was there.
    #[test]
    fn a_file_that_arrives_while_a_place_is_chosen_waits_for_the_answer() {
        for export in [false, true] {
            let folder = Folder::new(if export { "exported-loading" } else { "chosen-loading" });
            let [dog, chosen] = ["dog.drawer", "chosen"].map(|name| folder.0.join(name));
            project::save(&Document::new(800, 600).unwrap(), &desk(), &dog, None).unwrap();
            let mut drawer = start([900, 600]);
            drawer.crew.studio.hear(Message::OpenFrom(Some(dog)));
            let arrived = drawer.wait_for(|m| matches!(m, Message::Opened { .. })).unwrap();
            if export {
                act(&mut drawer, Action::Export);
                act(&mut drawer, Action::Answer(Answer::Export(ExportAs::Paper)));
            } else {
                act(&mut drawer, Action::Save);
            }
            assert!(drawer.crew.studio.wish().is_some());
            drawer.crew.studio.hear(arrived);
            let width = if export {
                let file = chosen.with_extension("png");
                drawer.crew.studio.hear(Message::ExportTo(Some(file.clone())));
                let done = drawer.wait_for(|m| matches!(m, Message::Exported { .. })).unwrap();
                drawer.crew.studio.hear(done);
                project::open_picture(&file).unwrap().width()
            } else {
                let file = chosen.with_extension(project::EXTENSION);
                drawer.save(&file).unwrap();
                project::open(&file, desk()).unwrap().document.width()
            };
            assert_eq!(width, 900, "the other drawing went to the chosen place");
            // Then it takes its place after all.
            let begun = Instant::now();
            while drawer.crew.studio.title() != "dog - Drawer" {
                assert!(begun.elapsed() < PATIENCE);
                drawer.document().unwrap();
            }
            drawer.crew.stop();
        }
    }

    /// The same with a question of Drawer itself.
    #[test]
    fn a_file_that_arrives_while_a_question_is_open_waits_for_the_answer() {
        for closes in [true, false] {
            let folder = Folder::new(if closes { "asked-loading" } else { "stays-loading" });
            let [dog, mine] = ["dog.drawer", "mine.drawer"].map(|name| folder.0.join(name));
            project::save(&Document::new(800, 600).unwrap(), &desk(), &dog, None).unwrap();
            let mut drawer = start([900, 600]);
            scribble(&mut drawer, 1);
            drawer.crew.studio.open_this(dog);
            act(&mut drawer, Action::Answer(Answer::DontSave));
            let arrived = drawer.wait_for(|m| matches!(m, Message::Opened { .. })).unwrap();
            // It takes too long, and the user thinks again.
            drawer.crew.studio.close();
            assert_eq!(question(&drawer), Some(Question::Unsaved));
            drawer.crew.studio.hear(arrived);
            assert_eq!(question(&drawer), Some(Question::Unsaved));
            if closes {
                act(&mut drawer, Action::Answer(Answer::Save));
                assert!(matches!(drawer.crew.studio.wish(), Some(Wish::AskWhereToSave { .. })));
                drawer.save(&mine).unwrap();
                assert_eq!(drawer.crew.studio.wish(), Some(Wish::Close));
                assert_eq!(project::open(&mine, desk()).unwrap().document.width(), 900);
            } else {
                act(&mut drawer, Action::Answer(Answer::Cancel));
                assert_eq!(drawer.crew.studio.title(), "dog - Drawer");
                assert_eq!(drawer.crew.studio.wish(), None);
            }
            drawer.crew.stop();
        }
    }

    /// "Restore" and at once Cmd+Q, before the drawing is back. The next start offers it again.
    #[test]
    fn what_is_restored_too_late_is_there_the_next_time() {
        let folder = Folder::new("restored-too-late");
        let mut drawer = crashed(&folder, "");
        act(&mut drawer, Action::Answer(Answer::Restore));
        drawer.crew.studio.close();
        assert_eq!(drawer.crew.studio.wish(), Some(Wish::Close));
        let restored = drawer.wait_for(|m| matches!(m, Message::Restored { .. })).unwrap();
        drawer.crew.studio.hear(restored);
        drawer.crew.studio.hear(Message::Tick);
        drawer.crew.stop();
        assert!(folder.0.join("recovery").join("1-1.drawer").exists());
    }

    #[test]
    fn what_is_drawn_during_a_save_stays_in_the_autosave() {
        let folder = Folder::new("drawn-while-saving");
        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        scribble(&mut drawer, 1);
        drawer.crew.studio.hear(Message::SaveTo(Some(folder.0.join("a.drawer"))));
        let saved = drawer.wait_for(|m| matches!(m, Message::Saved { .. })).unwrap();
        scribble(&mut drawer, 1);
        autosave(&mut drawer);
        let (now, _) = drawer.document().unwrap();
        drawer.crew.studio.hear(saved);
        // Drawer crashes right after that, so this can't wait for the next autosave.
        let soon = Duration::from_secs(5);
        drawer.wait_up_to(soon, |m| matches!(m, Message::Recovered(_))).unwrap();
        let files = std::fs::read_dir(folder.0.join("recovery")).unwrap();
        let mut files = files.map(|file| file.unwrap().path());
        let left = files.find(|path| path.extension().is_some_and(|e| e == "drawer")).unwrap();
        assert!(same(&project::open(&left, desk()).unwrap().document, &now));
        drawer.crew.stop();
    }

    /// "Restore" and at once Cmd+O. What comes back meanwhile is not thrown away without asking.
    #[test]
    fn what_is_restored_while_a_file_is_chosen_is_not_thrown_away() {
        let folder = Folder::new("restored-while-choosing");
        let dog = folder.0.join("dog.drawer");
        project::save(&Document::new(700, 500).unwrap(), &desk(), &dog, None).unwrap();
        let mut drawer = crashed(&folder, "");
        act(&mut drawer, Action::Answer(Answer::Restore));
        act(&mut drawer, Action::Open);
        assert_eq!(drawer.crew.studio.wish(), Some(Wish::AskWhatToOpen));
        let restored = drawer.wait_for(|m| matches!(m, Message::Restored { .. })).unwrap();
        drawer.crew.studio.hear(restored);
        drawer.crew.studio.hear(Message::OpenFrom(Some(dog)));
        let opened = drawer.wait_for(|m| matches!(m, Message::Opened { .. })).unwrap();
        drawer.crew.studio.hear(opened);
        assert_eq!(question(&drawer), Some(Question::Unsaved));
        assert_eq!(drawer.document().unwrap().0.width(), 800);
        drawer.crew.stop();
    }

    /// The panels learn in their own time that a question is gone, and until then nothing can be
    /// drawn. No news is read here: the restored drawing has to stay on its way.
    fn draw_after_the_question(drawer: &mut Headless) {
        let begun = Instant::now();
        while !drawer.crew.studio.is_unsaved() {
            assert!(begun.elapsed() < PATIENCE);
            std::thread::sleep(Duration::from_millis(2));
            scribble(drawer, 1);
        }
    }

    /// "Restore" and at once Cmd+N. "Create" must not throw away what comes back meanwhile.
    #[test]
    fn what_is_restored_while_a_new_size_is_asked_is_not_thrown_away() {
        let folder = Folder::new("restored-while-new");
        let mut drawer = crashed(&folder, "");
        act(&mut drawer, Action::Answer(Answer::Restore));
        act(&mut drawer, Action::New);
        assert!(matches!(question(&drawer), Some(Question::NewSize(_))));
        let restored = drawer.wait_for(|m| matches!(m, Message::Restored { .. })).unwrap();
        drawer.crew.studio.hear(restored);
        act(&mut drawer, Action::Answer(Answer::Create([500, 400])));
        assert_eq!(drawer.document().unwrap().0.width(), 800, "the restored drawing is gone");
        drawer.crew.stop();
    }

    /// A line is drawn before the drawing is back, and Cmd+Q asks about it. The autosave that
    /// comes while the question is open is about that line, not about what was restored.
    #[test]
    fn what_is_restored_and_still_waits_is_not_deleted_by_an_autosave() {
        let folder = Folder::new("restored-and-waiting");
        let mut drawer = crashed(&folder, "");
        act(&mut drawer, Action::Answer(Answer::Restore));
        draw_after_the_question(&mut drawer);
        drawer.crew.studio.close();
        assert_eq!(question(&drawer), Some(Question::Unsaved));
        let restored = drawer.wait_for(|m| matches!(m, Message::Restored { .. })).unwrap();
        drawer.crew.studio.hear(restored);
        autosave(&mut drawer);
        act(&mut drawer, Action::Answer(Answer::DontSave));
        assert_eq!(drawer.crew.studio.wish(), Some(Wish::Close));
        drawer.crew.stop();
        let left = folder.0.join("recovery").join("1-1.drawer");
        assert!(left.exists(), "the drawing from before the crash is gone for good");
    }

    /// The same line, and nothing is asked: it must not be replaced without a word.
    #[test]
    fn what_is_restored_does_not_replace_a_line_drawn_meanwhile() {
        let folder = Folder::new("restored-over-a-line");
        let mut drawer = crashed(&folder, "");
        act(&mut drawer, Action::Answer(Answer::Restore));
        draw_after_the_question(&mut drawer);
        let restored = drawer.wait_for(|m| matches!(m, Message::Restored { .. })).unwrap();
        drawer.crew.studio.hear(restored);
        assert_eq!(drawer.document().unwrap().0.width(), 1700, "the line is gone unasked");
        assert!(matches!(question(&drawer), Some(Question::Problem(_))));
        autosave(&mut drawer);
        drawer.crew.studio.rescue();
        drawer.crew.stop();
        // Both are there for the next start.
        assert!(folder.0.join("recovery").join("1-1.drawer").exists());
        assert_eq!(recovery_files(&folder), 4);
    }

    /// Once an autosave holds it, nobody needs the old one, which would be offered at each start.
    #[test]
    fn what_is_restored_is_not_offered_again() {
        let folder = Folder::new("restored-once");
        let mut drawer = crashed(&folder, "");
        act(&mut drawer, Action::Answer(Answer::Restore));
        let restored = drawer.wait_for(|m| matches!(m, Message::Restored { .. })).unwrap();
        drawer.crew.studio.hear(restored);
        let done = drawer.wait_for(|m| matches!(m, Message::Recovered(_))).unwrap();
        assert!(matches!(done, Message::Recovered(Ok(()))));
        assert!(!folder.0.join("recovery").join("1-1.drawer").exists());
        assert_eq!(recovery_files(&folder), 2); // The new one and its lock.
        drawer.crew.stop();
    }

    /// What a crash finds has to be what was noted before.
    #[test]
    fn an_autosave_notes_which_file_it_knows() {
        let folder = Folder::new("noted");
        let file = folder.0.join("cat.drawer");
        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        for _ in 0..2 {
            drawer.save(&file).unwrap();
            scribble(&mut drawer, 1);
            autosave(&mut drawer);
            let note = project::open(&file, desk()).unwrap().saved.note();
            let lock = std::fs::read_dir(folder.0.join("recovery")).unwrap();
            let lock = lock.map(|file| file.unwrap().path());
            let lock = lock.into_iter().find(|path| path.extension().unwrap() == "lock").unwrap();
            let text = std::fs::read_to_string(lock).unwrap();
            assert_eq!(text, format!("{}\0{note}", file.display()));
        }
        drawer.crew.stop();
    }

    #[test]
    fn recovery_files_go_when_everything_is_safe() {
        let folder = Folder::new("tidy");
        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        // The thread for files makes the lock in its own time.
        let begun = Instant::now();
        while recovery_files(&folder) == 0 && begun.elapsed() < PATIENCE {
            std::thread::sleep(Duration::from_millis(2));
        }
        drawer.document().unwrap();
        drawer.crew.studio.autosave();
        drawer.document().unwrap();
        assert_eq!(recovery_files(&folder), 1); // Only the lock: nothing is unsaved.
        scribble(&mut drawer, 1);
        autosave(&mut drawer);
        assert_eq!(recovery_files(&folder), 2);
        drawer.save(&folder.0.join("a.drawer")).unwrap();
        scribble(&mut drawer, 1);
        // Stopping without being asked keeps it.
        drawer.document().unwrap();
        drawer.crew.studio.rescue();
        drawer.crew.stop();
        assert_eq!(recovery_files(&folder), 2);
    }

    #[test]
    fn each_brush_keeps_its_size() {
        let mut drawer = start([1700, 1600]);
        let brush = |drawer: &Headless| lock(&drawer.crew.shared().settings).brush;
        lock(&drawer.crew.shared().settings).brush.size = 33.0;
        act(&mut drawer, Action::Eraser);
        assert!(brush(&drawer).erases && brush(&drawer).size == 40.0);
        lock(&drawer.crew.shared().settings).brush.size = 77.0;
        act(&mut drawer, Action::Eraser);
        assert!(!brush(&drawer).erases && brush(&drawer).size == 33.0);
        act(&mut drawer, Action::Choose(brush::Kind::Pencil));
        assert_eq!((brush(&drawer).kind, brush(&drawer).size), (brush::Kind::Pencil, 10.0));
        act(&mut drawer, Action::Choose(brush::Kind::Ink));
        act(&mut drawer, Action::Eraser);
        assert_eq!(brush(&drawer).size, 77.0);
        act(&mut drawer, Action::Brush);
        assert!(!brush(&drawer).erases);
        drawer.crew.stop();
    }

    /// `DRAWER_SAMPLES=file.png cargo test --release -p app -- --ignored brush_samples`
    #[test]
    #[ignore = "writes a picture to look at"]
    fn brush_samples() {
        let file = std::env::var_os("DRAWER_SAMPLES").expect("the name of a file");
        let options = Options { canvas: [1800, 1040], ..Default::default() };
        let mut drawer = Headless::start([1920, 1200], 1.0, &options).unwrap();
        act(&mut drawer, Action::FullSize);
        drawer.settle().unwrap();
        // Shaky on purpose.
        let wave = |x: f64, y: f64, long: f64| -> Vec<[f64; 2]> {
            let place = |i: i32| {
                let t = f64::from(i) / 60.0;
                let shake = f64::from(i * 7919 % 5 - 2) * 1.2;
                [x + t * long, y + 32.0 * (t * 9.0).sin() + shake]
            };
            (0..=60).map(place).collect()
        };
        for (row, kind) in brush::Kind::ALL.into_iter().enumerate() {
            let y = 130.0 + 200.0 * row as f64;
            act(&mut drawer, Action::Choose(kind));
            let sizes = [6.0, 24.0, 90.0];
            for (column, size) in sizes.into_iter().enumerate() {
                let color = [[30, 40, 90], [170, 50, 60], [30, 120, 90]][column];
                {
                    let mut settings = lock(&drawer.crew.shared().settings);
                    (settings.brush.size, settings.brush.color) = (size, color);
                    settings.speed_pressure = false;
                }
                drawer.line(&wave(60.0 + 440.0 * column as f64, y, 360.0), [900.0; 2]);
            }
            lock(&drawer.crew.shared().settings).speed_pressure = true;
            drawer.line(&wave(1390.0, y, 360.0), [300.0, 4000.0]);
        }
        // Half opacity, then the eraser through everything.
        act(&mut drawer, Action::Choose(brush::Kind::Ink));
        lock(&drawer.crew.shared().settings).speed_pressure = false;
        lock(&drawer.crew.shared().settings).brush.opacity = 0.5;
        lock(&drawer.crew.shared().settings).brush.size = 60.0;
        drawer.line(&wave(60.0, 930.0, 900.0), [900.0; 2]);
        drawer.line(&[[300.0, 870.0], [700.0, 990.0]], [900.0; 2]);
        for (x, kind) in [(780.0, brush::Kind::Ink), (1220.0, brush::Kind::Soft)] {
            act(&mut drawer, Action::Choose(kind));
            act(&mut drawer, Action::Eraser);
            drawer.line(&[[x, 60.0], [x - 60.0, 1000.0]], [3000.0; 2]);
        }
        drawer.settle().unwrap();
        let screen = drawer.crew.stop().unwrap();
        write_png(Path::new(&file), screen.size(), &screen.look().unwrap()).unwrap();
    }

    /// `DRAWER_LAYERS=folder cargo test --release -p app -- --ignored layer_samples`
    #[test]
    #[ignore = "writes pictures to look at"]
    fn layer_samples() {
        let folder = PathBuf::from(std::env::var_os("DRAWER_LAYERS").expect("a folder"));
        let options = Options { canvas: [2000, 1400], ..Default::default() };
        let mut drawer = Headless::start([1920, 1200], 1.0, &options).unwrap();
        let picture = |drawer: &mut Headless, name: &str| {
            drawer.settle().unwrap();
            drawer.crew.shared().refresh_panels();
            std::thread::sleep(Duration::from_millis(300));
            let (sender, answer) = channel();
            lock(&drawer.crew.shared().show).copy = Some(sender);
            drawer.crew.shared().bell.ring(crate::shared::Rung::Once);
            let colors = answer.recv_timeout(PATIENCE).unwrap();
            write_png(&folder.join(name), [1920, 1200], &colors).unwrap();
        };
        let ink = |drawer: &mut Headless, size: f32, color: [u8; 3]| {
            act(drawer, Action::Choose(brush::Kind::Ink));
            lock(&drawer.crew.shared().settings).brush = brush::Brush::ink(size, color);
        };
        let name = |drawer: &mut Headless, name: &str| {
            drawer.document().unwrap();
            let id = lock(&drawer.crew.shared().status).active_layer;
            act(drawer, Action::Edit(Edit::Name(id, name.to_owned())));
            id
        };
        let round = |x: f64, y: f64, wide: f64, high: f64| -> Vec<[f64; 2]> {
            let turn = |i: i32| f64::from(i) / 60.0 * std::f64::consts::TAU;
            (0..=62).map(|i| [x + wide * turn(i).cos(), y + high * turn(i).sin()]).collect()
        };
        // Lines above, colors below.
        let color = name(&mut drawer, "Color");
        act(&mut drawer, Action::Edit(Edit::NewLayer));
        name(&mut drawer, "Lines");
        ink(&mut drawer, 14.0, [30, 30, 40]);
        drawer.line(&round(700.0, 700.0, 330.0, 300.0), [2500.0; 2]);
        drawer.line(&round(590.0, 620.0, 40.0, 60.0), [2500.0; 2]);
        drawer.line(&round(810.0, 620.0, 40.0, 60.0), [2500.0; 2]);
        drawer.line(&[[560.0, 820.0], [700.0, 890.0], [840.0, 820.0]], [2500.0; 2]);
        act(&mut drawer, Action::Activate(color));
        for (place, paint) in [
            ([700.0, 480.0], [250, 200, 90]),
            ([590.0, 620.0], [90, 170, 230]),
            ([810.0, 620.0], [90, 170, 230]),
        ] {
            lock(&drawer.crew.shared().settings).brush.color = paint;
            act(&mut drawer, Action::Use(Tool::Fill));
            drag(&mut drawer, &[place]);
        }
        act(&mut drawer, Action::Edit(Edit::NewLayer));
        let shadow = name(&mut drawer, "Shadow");
        act(&mut drawer, Action::Edit(Edit::Blend(shadow, canvas::Blend::Multiply)));
        act(&mut drawer, Action::Edit(Edit::Opacity(shadow, 0.6)));
        act(&mut drawer, Action::Use(Tool::Lasso));
        drag(&mut drawer, &round(860.0, 760.0, 150.0, 210.0));
        lock(&drawer.crew.shared().settings).brush.color = [170, 120, 200];
        act(&mut drawer, Action::FillSelection);
        picture(&mut drawer, "stage-5-selection.png");
        act(&mut drawer, Action::Edit(Edit::SelectNothing));
        act(&mut drawer, Action::Edit(Edit::NewLayer));
        name(&mut drawer, "Star");
        ink(&mut drawer, 26.0, [220, 60, 80]);
        let star = |i: i32| {
            let turn = f64::from(i * 2) / 5.0 * std::f64::consts::TAU;
            [1450.0 + 190.0 * turn.sin(), 620.0 - 190.0 * turn.cos()]
        };
        drawer.line(&(0..=5).map(star).collect::<Vec<_>>(), [2500.0; 2]);
        act(&mut drawer, Action::Use(Tool::Move));
        drawer.document().unwrap();
        drag(&mut drawer, &[[1450.0, 620.0], [1480.0, 760.0]]);
        drag(&mut drawer, &[[1480.0, 380.0], [1580.0, 400.0]]);
        picture(&mut drawer, "stage-5-moving.png");
        drawer.crew.stop();
    }

    /// `DRAWER_OWN=file.png cargo test --release -p app -- --ignored own_brush_samples`
    /// Something like a photo in the evening, made up.
    fn made_up_photo(file: &Path, [wide, high]: [u32; 2]) {
        let mut colors = Vec::with_capacity((wide * high * 3) as usize);
        for (y, x) in (0..high).flat_map(|y| (0..wide).map(move |x| (y, x))) {
            let (u, v) = (f64::from(x) / f64::from(wide), f64::from(y) / f64::from(high));
            let hills = |a: f64, b: f64| 0.03 * ((u * a + b).sin() + (u * a * 2.3 + b).sin());
            let sun = (-((u - 0.68).powi(2) * 2.2 + (v - 0.42).powi(2)) * 90.0).exp();
            let mut color = [96.0 + 90.0 * v, 104.0 + 50.0 * v, 128.0 - 20.0 * v];
            color = [color[0] + 90.0 * sun, color[1] + 80.0 * sun, color[2] + 40.0 * sun];
            for (top, paint) in [
                (0.52 + hills(7.0, 0.4), [84.0, 82.0, 96.0]),
                (0.62 + hills(11.0, 2.0), [66.0, 74.0, 70.0]),
                (0.75 + hills(5.0, 4.0), [52.0, 62.0, 48.0]),
            ] {
                if v > top {
                    color = paint.map(|c: f64| c + 40.0 * (v - top));
                }
            }
            let grain = f64::from((x * 7919 + y * 104_729) % 97 % 7) - 3.0;
            colors.extend(color.map(|c| (c + grain).clamp(0.0, 255.0) as u8));
        }
        write_png(file, [wide, high], &colors).unwrap();
    }

    /// `DRAWER_PHOTOS=folder cargo test --release -p app -- --ignored photo_samples`
    #[test]
    #[ignore = "writes pictures to look at"]
    fn photo_samples() {
        let folder = PathBuf::from(std::env::var_os("DRAWER_PHOTOS").expect("a folder"));
        let scratch = Folder::new("sample-photo");
        let photo = scratch.0.join("evening.png");
        made_up_photo(&photo, [2400, 1600]);
        let mut drawer = Headless::start([1920, 1200], 1.0, &Options::default()).unwrap();
        let look = |drawer: &mut Headless, name: &str| {
            drawer.settle().unwrap();
            drawer.crew.shared().refresh_panels();
            std::thread::sleep(Duration::from_millis(300));
            let (sender, answer) = channel();
            lock(&drawer.crew.shared().show).copy = Some(sender);
            drawer.crew.shared().bell.ring(crate::shared::Rung::Once);
            let colors = answer.recv_timeout(PATIENCE).unwrap();
            write_png(&folder.join(name), [1920, 1200], &colors).unwrap();
        };
        drawer.crew.studio.open_this(photo.clone());
        picture(&mut drawer);
        // Only the left half gets new colors, to compare.
        let corners = vec![[0.0, 0.0], [1200.0, 0.0], [1200.0, 1600.0], [0.0, 1600.0]];
        let join = canvas::Join::Replace;
        act(&mut drawer, Action::Edit(Edit::Select { corners, join }));
        act(&mut drawer, Action::Use(Tool::Adjust));
        drawer.document().unwrap();
        lock(&drawer.crew.shared().settings).adjust = canvas::Adjust {
            brightness: 0.35,
            contrast: 0.45,
            saturation: 0.6,
            warmth: 0.3,
            hue: 0.0,
        };
        look(&mut drawer, "stage-6-colors.png");
        act(&mut drawer, Action::PutDown);
        act(&mut drawer, Action::Edit(Edit::SelectNothing));
        act(&mut drawer, Action::Use(Tool::Crop));
        drawer.document().unwrap();
        drag(&mut drawer, &[[500.0, 250.0], [2100.0, 1300.0]]);
        look(&mut drawer, "stage-6-crop.png");
        act(&mut drawer, Action::PutDown);
        act(&mut drawer, Action::Resize);
        look(&mut drawer, "stage-6-resize.png");
        act(&mut drawer, Action::Answer(Answer::Cancel));
        act(&mut drawer, Action::About);
        look(&mut drawer, "stage-7-about.png");
        drawer.crew.stop();
    }

    #[test]
    #[ignore = "writes a picture to look at"]
    fn own_brush_samples() {
        use brush::{Grain, Recipe, Shape, Tip};
        let file = std::env::var_os("DRAWER_OWN").expect("the name of a file");
        let options = Options { canvas: [1500, 1040], ..Default::default() };
        let mut drawer = Headless::start([1920, 1200], 1.0, &options).unwrap();
        lock(&drawer.crew.shared().settings).maker = true;
        drawer.crew.shared().refresh_panels();
        std::thread::sleep(Duration::from_millis(300));
        act(&mut drawer, Action::FullSize);
        drawer.settle().unwrap();
        let leaf: Vec<u8> = (0..Tip::SIDE * Tip::SIDE)
            .map(|i| {
                let [x, y] = [i % Tip::SIDE, i / Tip::SIDE].map(|v| v as f32 / 128.0 - 1.0);
                let wide = 0.45 * (1.0 - y * y);
                if x.abs() < wide && x.abs() > 0.03 { 255 } else { 0 }
            })
            .collect();
        let leaf = Shape::Drawn(Tip::new(&leaf).unwrap());
        let new = Recipe::NEW;
        let recipes = [
            ("Round", 30.0, new),
            (
                "Lettering",
                46.0,
                Recipe { height: 0.15, angle: -45.0, thinner: 0.0, hardness: 1.0, ..new },
            ),
            (
                "Airbrush",
                90.0,
                Recipe { hardness: 0.0, flow: 0.15, thinner: 0.0, fainter: 1.0, ..new },
            ),
            (
                "Chalk",
                46.0,
                Recipe { grain: Grain::Rough, depth: 1.0, flow: 0.6, thinner: 0.3, ..new },
            ),
            (
                "Marker",
                40.0,
                Recipe { shape: Shape::Square, height: 0.5, angle: 20.0, thinner: 0.0, ..new },
            ),
            ("Dots", 24.0, Recipe { spacing: 1.6, hardness: 1.0, thinner: 0.7, ..new }),
            (
                "Spray",
                9.0,
                Recipe { scatter: 3.0, spacing: 0.3, thinner: 0.6, hardness: 1.0, ..new },
            ),
            (
                "Leaves",
                60.0,
                Recipe {
                    shape: leaf,
                    turning: 1.0,
                    scatter: 0.6,
                    spacing: 0.5,
                    thinner: 0.6,
                    ..new
                },
            ),
        ];
        for (i, (name, size, recipe)) in recipes.into_iter().enumerate() {
            act(&mut drawer, Action::NewBrush);
            let id = lock(&drawer.crew.shared().settings).own;
            act(&mut drawer, Action::NameBrush(id, name.to_owned()));
            {
                let mut settings = lock(&drawer.crew.shared().settings);
                settings.brush.recipe = recipe;
                settings.brush.size = size;
                settings.brush.color = [[30, 40, 90], [170, 50, 60], [30, 120, 90]][i % 3];
            }
            let y = 80.0 + 122.0 * i as f64;
            let begin = Instant::now();
            for (from, wave) in [(60.0, false), (800.0, true)] {
                let place = |t: f64| {
                    let show = lock(&drawer.crew.shared().show);
                    let bend = if wave { (t * 12.0).sin() * 34.0 } else { 0.0 };
                    show.motion.view().to_window([from + 620.0 * t, y + bend], show.window())
                };
                let places: Vec<_> = (0..=200).map(|i| place(f64::from(i) / 200.0)).collect();
                let studio = &mut drawer.crew.studio;
                for (i, place) in places.into_iter().enumerate() {
                    let t = i as f32 / 200.0;
                    let pressure = if wave { 1.0 } else { 4.0 * t * (1.0 - t) };
                    let pen = Pen { pressure, tilt: [0.0; 2], eraser: false };
                    studio.pen(place, pen, i < 200, begin);
                }
            }
        }
        drawer.document().unwrap();
        drawer.crew.shared().refresh_panels();
        std::thread::sleep(Duration::from_millis(500));
        drawer.settle().unwrap();
        let screen = drawer.crew.stop().unwrap();
        write_png(Path::new(&file), screen.size(), &screen.look().unwrap()).unwrap();
    }

    fn to_window(drawer: &Headless, place: [f64; 2]) -> [f64; 2] {
        let show = lock(&drawer.crew.shared().show);
        show.motion.view().to_window(place, show.window())
    }

    /// Presses at the first place of the drawing, moves to all others and lets go.
    fn drag(drawer: &mut Headless, places: &[[f64; 2]]) {
        for (i, &place) in places.iter().enumerate() {
            let place = to_window(drawer, place);
            drawer.hand(Hand::Move(place));
            if i == 0 {
                drawer.hand(Hand::Down);
            }
        }
        drawer.hand(Hand::Up);
    }

    /// What the screen shows at these places of the drawing.
    fn on_screen(drawer: &mut Headless, places: &[[f64; 2]]) -> Vec<[u8; 3]> {
        // The ring of the brush would be in the way.
        drawer.crew.studio.mouse(None, drawer.time);
        // Another tool can give the panels another size.
        after_panels(drawer);
        // The next picture could have begun before the last thing was done. The one after it not.
        let copy = |drawer: &Headless| {
            let (sender, answer) = channel();
            lock(&drawer.crew.shared().show).copy = Some(sender);
            drawer.crew.shared().bell.ring(crate::shared::Rung::Once);
            answer.recv_timeout(PATIENCE).unwrap()
        };
        let view = |drawer: &Headless| lock(&drawer.crew.shared().show).motion.view();
        let begun = Instant::now();
        let (places, colors) = loop {
            drawer.settle().unwrap();
            let before = view(drawer);
            let places: Vec<_> = places.iter().map(|&place| to_window(drawer, place)).collect();
            copy(drawer);
            let colors = copy(drawer);
            // If the panels just got another size, the drawing moved to fit between them.
            if view(drawer) == before {
                break (places, colors);
            }
            assert!(begun.elapsed() < PATIENCE, "the drawing never stood still");
        };
        let color = |[x, y]: [f64; 2]| {
            let at = (y as usize * SIZE[0] as usize + x as usize) * 3;
            [colors[at], colors[at + 1], colors[at + 2]]
        };
        places.into_iter().map(color).collect()
    }

    fn near(a: [u8; 3], b: [u8; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 2)
    }

    /// The colors of the drawing on its paper.
    fn on_paper(document: &Document, place: [f64; 2]) -> [u8; 3] {
        document.color_at(place).unwrap()
    }

    const RED: [u8; 3] = [200, 30, 40];
    const BLUE: [u8; 3] = [20, 60, 210];

    fn paint(drawer: &mut Headless, color: [u8; 3]) {
        lock(&drawer.crew.shared().settings).brush = brush::Brush::ink(120.0, color);
    }

    #[test]
    fn shift_and_a_click_draw_a_straight_line_from_the_last_one() {
        let mut drawer = start([1000, 800]);
        paint(&mut drawer, RED);
        lock(&drawer.crew.shared().settings).brush.size = 40.0;
        let look = |drawer: &mut Headless, places: &[[f64; 2]]| {
            let (document, _) = drawer.document().unwrap();
            places.iter().map(|&place| on_paper(&document, place) == RED).collect::<Vec<_>>()
        };
        drawer.crew.studio.held.shift = true;
        // Nothing is there to go on from, so this is a line as always.
        drag(&mut drawer, &[[200.0, 200.0], [300.0, 100.0], [200.0, 400.0]]);
        assert_eq!(look(&mut drawer, &[[300.0, 110.0], [200.0, 200.0]]), [true, true]);
        // The hand can still look for the right place before it lets go. Until then only a thin
        // line is seen.
        let start = to_window(&drawer, [300.0, 700.0]);
        drawer.hand(Hand::Move(start));
        drawer.hand(Hand::Down);
        assert_eq!(look(&mut drawer, &[[250.0, 550.0]]), [false]);
        assert_ne!(on_screen(&mut drawer, &[[250.0, 550.0]]), [[255; 3]]);
        let end = to_window(&drawer, [800.0, 400.0]);
        drawer.hand(Hand::Move(end));
        drawer.hand(Hand::Up);
        assert!(lock(&drawer.crew.shared().show).outline.is_empty());
        let there =
            [[500.0, 400.0], [500.0, 384.0], [810.0, 400.0], [500.0, 424.0], [300.0, 700.0]];
        assert_eq!(look(&mut drawer, &there), [true, true, true, false, false]);
        // The next one goes on from there, and each is one step.
        drag(&mut drawer, &[[800.0, 700.0]]);
        assert_eq!(look(&mut drawer, &[[800.0, 550.0]]), [true]);
        act(&mut drawer, Action::Undo);
        assert_eq!(look(&mut drawer, &[[800.0, 550.0], [500.0, 400.0]]), [false, true]);

        // With a pen it is as strong as the pen was at most, wherever that was.
        let pen = |drawer: &mut Headless, places: &[([f64; 2], f32)]| {
            for (i, &(place, pressure)) in places.iter().enumerate() {
                let place = to_window(drawer, place);
                let pen = Pen { pressure, tilt: [0.0; 2], eraser: false };
                drawer.crew.studio.pen(place, pen, i + 1 < places.len(), drawer.time);
            }
        };
        let wide = |drawer: &mut Headless| {
            let layer = drawer.document().unwrap().0.layers.remove(1);
            (0..800).filter(|&y| pixel_parts(layer.tiles.pixel(300, y))[3] > 127).count()
        };
        act(&mut drawer, Action::Edit(Edit::NewLayer));
        drawer.crew.studio.held.shift = false;
        pen(&mut drawer, &[([100.0, 600.0], 0.6), ([500.0, 600.0], 0.6), ([500.0, 600.0], 0.0)]);
        let usual = wide(&mut drawer);
        act(&mut drawer, Action::Undo);
        pen(&mut drawer, &[([100.0, 600.0], 0.6), ([100.0, 600.0], 0.0)]);
        drawer.crew.studio.held.shift = true;
        let press = [([400.0, 700.0], 0.2), ([500.0, 600.0], 0.6), ([500.0, 600.0], 0.1)];
        pen(&mut drawer, &[press[0], press[1], press[2], ([500.0, 600.0], 0.0)]);
        let straight = wide(&mut drawer);
        assert!(usual > 10 && usual < 40 && straight == usual, "{straight} {usual}");

        // Another drawing knows nothing of all this.
        act(&mut drawer, Action::New);
        act(&mut drawer, Action::Answer(Answer::DontSave));
        act(&mut drawer, Action::Answer(Answer::Create([1000, 800])));
        drawer.crew.studio.mouse(None, drawer.time);
        drawer.crew.studio.pen_gone(drawer.time);
        drag(&mut drawer, &[[100.0, 100.0]]);
        assert_eq!(look(&mut drawer, &[[100.0, 100.0], [300.0, 350.0]]), [true, false]);
        drawer.crew.stop();
    }

    /// The last piece of a corner goes wrong, and is drawn again.
    #[test]
    fn undo_gives_back_the_end_of_the_line_before() {
        let mut drawer = start([1000, 800]);
        paint(&mut drawer, RED);
        lock(&drawer.crew.shared().settings).brush.size = 40.0;
        // Whether there is a line between the first two corners, the last two, and the first and
        // the last.
        let look = |drawer: &mut Headless| {
            let (document, _) = drawer.document().unwrap();
            let places = [[500.0, 100.0], [800.0, 400.0], [500.0, 400.0]];
            places.map(|place| on_paper(&document, place) == RED)
        };
        drag(&mut drawer, &[[200.0, 300.0], [200.0, 100.0]]);
        drawer.crew.studio.held.shift = true;
        drag(&mut drawer, &[[800.0, 100.0]]);
        drag(&mut drawer, &[[800.0, 700.0]]);
        assert_eq!(look(&mut drawer), [true, true, false]);
        act(&mut drawer, Action::Undo);
        assert_eq!(look(&mut drawer), [true, false, false]);
        drag(&mut drawer, &[[800.0, 700.0]]);
        assert_eq!(look(&mut drawer), [true, true, false]);
        // Back to the first line, over something that is no line.
        act(&mut drawer, Action::Edit(Edit::NewLayer));
        for _ in 0..3 {
            act(&mut drawer, Action::Undo);
        }
        assert_eq!(look(&mut drawer), [false; 3]);
        drag(&mut drawer, &[[800.0, 700.0]]);
        assert_eq!(look(&mut drawer), [false, false, true]);
        act(&mut drawer, Action::Undo);
        // Turned over it would end elsewhere, so nothing goes on there until that is undone.
        for steps in
            [&[Action::Edit(Edit::Turn(canvas::Turn::Over))][..], &[Action::Undo, Action::Redo]]
        {
            for step in steps {
                act(&mut drawer, step.clone());
            }
            drawer.document().unwrap();
            drag(&mut drawer, &[[800.0, 700.0]]);
            assert_eq!(look(&mut drawer), [false; 3]);
            act(&mut drawer, Action::Undo);
        }
        act(&mut drawer, Action::Undo);
        drawer.document().unwrap();
        drag(&mut drawer, &[[800.0, 700.0]]);
        assert_eq!(look(&mut drawer), [false, false, true]);
        // Another drawing begins to count from the start, but it knows nothing of these lines.
        act(&mut drawer, Action::New);
        act(&mut drawer, Action::Answer(Answer::DontSave));
        act(&mut drawer, Action::Answer(Answer::Create([1000, 800])));
        for step in [Action::Edit(Edit::NewLayer), Action::Undo, Action::Redo] {
            act(&mut drawer, step);
        }
        drawer.document().unwrap();
        drag(&mut drawer, &[[800.0, 700.0]]);
        assert_eq!(look(&mut drawer), [false; 3]);
        drawer.crew.stop();
    }

    #[test]
    fn a_refused_line_does_not_move_where_the_next_straight_one_begins() {
        let mut drawer = start([1000, 800]);
        paint(&mut drawer, RED);
        lock(&drawer.crew.shared().settings).brush.size = 40.0;
        drag(&mut drawer, &[[200.0, 200.0], [300.0, 200.0]]);
        act(&mut drawer, Action::Edit(Edit::NewLayer));
        let id = drawer.document().unwrap().0.layers[1].info.id;
        act(&mut drawer, Action::Edit(Edit::Show(id, false)));
        // Nothing comes of this one: nobody would see it.
        drag(&mut drawer, &[[800.0, 700.0]]);
        act(&mut drawer, Action::Edit(Edit::Show(id, true)));
        drawer.document().unwrap();
        drawer.crew.studio.held.shift = true;
        drag(&mut drawer, &[[300.0, 600.0]]);
        let (document, _) = drawer.document().unwrap();
        let red = [[300.0, 400.0], [550.0, 650.0]].map(|at| on_paper(&document, at) == RED);
        assert_eq!(red, [true, false]);
        drawer.crew.stop();
    }

    #[test]
    fn no_straight_line_goes_on_from_one_that_was_turned_with_the_drawing() {
        let mut drawer = start([1000, 800]);
        paint(&mut drawer, RED);
        lock(&drawer.crew.shared().settings).brush.size = 40.0;
        drag(&mut drawer, &[[200.0, 300.0], [200.0, 100.0]]);
        // As in a mirror: the line is on the right now.
        act(&mut drawer, Action::Edit(Edit::Turn(canvas::Turn::Over)));
        drawer.document().unwrap();
        drawer.crew.studio.held.shift = true;
        drag(&mut drawer, &[[500.0, 600.0]]);
        let (document, _) = drawer.document().unwrap();
        // The line, the click, and what would be between it and both places of the end.
        let places = [[800.0, 200.0], [500.0, 600.0], [350.0, 350.0], [650.0, 350.0]];
        assert_eq!(places.map(|at| on_paper(&document, at) == RED), [true, true, false, false]);
        drawer.crew.stop();
    }

    #[test]
    fn escape_lets_go_of_a_line_or_a_selection_that_is_held() {
        let mut drawer = start([1000, 800]);
        paint(&mut drawer, RED);
        drag(&mut drawer, &[[200.0, 200.0]]);
        let (before, _) = drawer.document().unwrap();
        for tool in [Tool::Draw, Tool::Box, Tool::Lasso] {
            act(&mut drawer, Action::Use(tool));
            drawer.crew.studio.held.shift = tool == Tool::Draw;
            let [from, to] = [[300.0, 700.0], [800.0, 400.0]].map(|at| to_window(&drawer, at));
            drawer.hand(Hand::Move(from));
            assert!(!drawer.crew.studio.only_shows());
            drawer.hand(Hand::Down);
            drawer.hand(Hand::Move(to));
            assert!(drawer.crew.studio.only_shows());
            act(&mut drawer, Action::PutBack);
            assert!(!drawer.crew.studio.only_shows());
            drawer.hand(Hand::Move(from));
            assert!(lock(&drawer.crew.shared().show).outline.is_empty());
            drawer.hand(Hand::Up);
            let (after, _) = drawer.document().unwrap();
            assert!(same(&before, &after) && after.selection.is_none(), "{tool:?}");
            assert_eq!(lock(&drawer.crew.shared().settings).tool, tool);
        }
        drawer.crew.stop();
    }

    #[test]
    fn in_a_mirror_the_ink_still_lands_under_the_pointer() {
        let folder = Folder::new("mirror");
        let mut drawer = start([1000, 800]);
        paint(&mut drawer, RED);
        drawer.line(&[[150.0, 150.0], [350.0, 150.0]], [5000.0; 2]);
        let red = [250.0, 150.0];
        let to_the_left = |drawer: &Headless| {
            let [x, y] = to_window(drawer, red);
            let [x_other, y_other] = to_window(drawer, [750.0, 150.0]);
            assert!((y - y_other).abs() < 1.0);
            x < x_other
        };
        assert!(to_the_left(&drawer));
        act(&mut drawer, Action::Mirror);
        assert!(!to_the_left(&drawer));
        let shared = Arc::clone(drawer.crew.shared());
        assert!(lock(&shared.show).fitted);
        assert_eq!(on_screen(&mut drawer, &[red, [750.0, 150.0]]), [RED, [255; 3]]);
        // Also when it is turned and seen from near, and there is something in the hand.
        let window = lock(&shared.show).window();
        let view = View { middle: [450.0, 330.0], zoom: 1.3, angle: 0.6, mirrored: true };
        lock(&shared.show).motion.jump(view, window);
        lock(&shared.show).fitted = false;
        paint(&mut drawer, BLUE);
        drag(&mut drawer, &[[600.0, 500.0], [800.0, 450.0]]);
        let blue = [700.0, 475.0];
        assert_eq!(on_paper(&drawer.document().unwrap().0, blue), BLUE);
        assert_eq!(on_screen(&mut drawer, &[red, blue, [700.0, 300.0]]), [RED, BLUE, [255; 3]]);
        act(&mut drawer, Action::Use(Tool::Move));
        drawer.document().unwrap();
        drag(&mut drawer, &[blue, [700.0, 300.0]]);
        assert_eq!(on_screen(&mut drawer, &[[250.0, -25.0], [700.0, 300.0]])[1], BLUE);
        act(&mut drawer, Action::PutBack);

        // The file knows nothing of the mirror, but the same part is seen again.
        let file = folder.0.join("mirror.drawer");
        drawer.save(&file).unwrap();
        let region = lock(&shared.show).region;
        let middle = [(region[0] + region[2]) / 2.0, (region[1] + region[3]) / 2.0];
        let there = lock(&shared.show).motion.view().to_canvas(middle, window);
        drawer.crew.studio.hear(Message::OpenFrom(Some(file)));
        let opened = drawer.wait_for(|m| matches!(m, Message::Opened { .. })).unwrap();
        drawer.crew.studio.hear(opened);
        let view = lock(&shared.show).motion.view();
        assert!(!view.mirrored && (view.angle + 0.6).abs() < 1e-9 && view.zoom == 1.3);
        assert!(distance(view.to_canvas(middle, window), there) < 1.0);
        act(&mut drawer, Action::New);
        act(&mut drawer, Action::Mirror);
        drawer.crew.stop();
    }

    #[test]
    fn the_thumbnail_shows_everything_and_leads_there() {
        let mut drawer = start([1000, 800]);
        let shared = Arc::clone(drawer.crew.shared());
        paint(&mut drawer, RED);
        lock(&shared.settings).brush.size = 120.0;
        drawer.line(&[[100.0, 100.0], [200.0, 100.0]], [5000.0; 2]);
        paint(&mut drawer, BLUE);
        lock(&shared.settings).brush.size = 120.0;
        drawer.line(&[[800.0, 700.0], [900.0, 700.0]], [5000.0; 2]);
        act(&mut drawer, Action::Thumbnail);
        let begun = Instant::now();
        while lock(&shared.show).thumbnail.is_none() {
            assert!(begun.elapsed() < PATIENCE);
            std::thread::sleep(Duration::from_millis(2));
        }
        // Where a place of the drawing is in the small window.
        let small = |drawer: &Headless, place: [f64; 2]| {
            let show = lock(&drawer.crew.shared().show);
            let (window, mirrored) = (show.window(), show.motion.view().mirrored);
            let hole = show.thumbnail.unwrap().hole;
            crate::motion::fit(show.size, hole, window, mirrored).to_window(place, window)
        };
        let seen = |drawer: &mut Headless, places: &[[f64; 2]]| {
            let places: Vec<_> = places
                .iter()
                .map(|&place| {
                    let place = small(drawer, place);
                    let show = lock(&drawer.crew.shared().show);
                    show.motion.view().to_canvas(place, show.window())
                })
                .collect();
            on_screen(drawer, &places)
        };
        let (red, blue, paper) = ([150.0, 100.0], [850.0, 700.0], [850.0, 100.0]);
        assert_eq!(seen(&mut drawer, &[red, blue, paper]), [RED, BLUE, [255; 3]]);

        // Each of the two has its own switch.
        act(&mut drawer, Action::ThumbnailGray);
        let colors = seen(&mut drawer, &[red, blue]);
        assert!(colors.iter().all(|[r, g, b]| r == g && g == b), "{colors:?}");
        assert_eq!(on_screen(&mut drawer, &[red]), [RED]);
        act(&mut drawer, Action::ThumbnailGray);
        act(&mut drawer, Action::Gray);
        assert_eq!(seen(&mut drawer, &[red, blue]), [RED, BLUE]);
        act(&mut drawer, Action::Gray);
        act(&mut drawer, Action::Mirror);
        assert_eq!(seen(&mut drawer, &[red, blue]), [RED, BLUE]);
        act(&mut drawer, Action::Mirror);

        // The big one goes where the small one is clicked, and the small one still shows all.
        lock(&shared.show).motion.jump(
            View { middle: [150.0, 100.0], zoom: 4.0, angle: 0.3, mirrored: false },
            SIZE.map(f64::from),
        );
        assert_eq!(seen(&mut drawer, &[red, blue]), [RED, BLUE]);
        let place = small(&drawer, blue);
        act(&mut drawer, Action::LookAt(place));
        let middle = {
            let show = lock(&shared.show);
            let [left, top, right, bottom] = show.region;
            let middle = [(left + right) / 2.0, (top + bottom) / 2.0];
            assert_eq!((show.motion.view().zoom, show.fitted), (4.0, false));
            show.motion.view().to_canvas(middle, show.window())
        };
        assert!((middle[0] - blue[0]).hypot(middle[1] - blue[1]) < 1e-6, "{middle:?}");
        assert_eq!(on_screen(&mut drawer, &[blue]), [BLUE]);

        // Nothing is painted through it.
        let before = drawer.document().unwrap();
        drawer.hand(Hand::Move(place));
        drawer.hand(Hand::Down);
        drawer.hand(Hand::Move([place[0] + 20.0, place[1]]));
        drawer.hand(Hand::Up);
        let after = drawer.document().unwrap();
        assert!(same(&before.0, &after.0) && before.1 == after.1);
        drawer.crew.stop();
    }

    #[test]
    fn black_and_white_is_only_seen_and_the_colors_stay() {
        let folder = Folder::new("gray");
        let mut drawer = start([1000, 800]);
        let shared = Arc::clone(drawer.crew.shared());
        let colors = [RED, BLUE, [250, 220, 40], [128; 3], [0; 3]];
        let places = [200.0, 300.0, 400.0, 500.0, 600.0].map(|y| [300.0, y]);
        for (color, [x, y]) in colors.into_iter().zip(places) {
            paint(&mut drawer, color);
            drawer.line(&[[x - 100.0, y], [x + 100.0, y]], [5000.0; 2]);
        }
        let seen = on_screen(&mut drawer, &places);
        assert_eq!(seen, colors);
        let before = drawer.document().unwrap();

        act(&mut drawer, Action::Gray);
        // As bright as the color, by the rule of sRGB.
        let gray = |color: [u8; 3]| {
            let light = |v: u8| {
                let v = f64::from(v) / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            let sum: f64 = color
                .into_iter()
                .zip([0.2126, 0.7152, 0.0722])
                .map(|(v, much)| light(v) * much)
                .sum();
            let v =
                if sum <= 0.003_130_8 { sum * 12.92 } else { 1.055 * sum.powf(1.0 / 2.4) - 0.055 };
            [(v * 255.0).round() as u8; 3]
        };
        let seen = on_screen(&mut drawer, &places);
        for (seen, color) in seen.iter().zip(colors) {
            assert!(near(*seen, gray(color)), "{color:?} is seen as {seen:?}");
            assert!(seen[0] == seen[1] && seen[1] == seen[2], "{seen:?}");
        }
        // The yellow is much lighter than the blue, and the paper stays white.
        assert!(seen[2][0] > seen[1][0] + 60);
        assert_eq!(on_screen(&mut drawer, &[[800.0, 200.0]]), [[255; 3]]);

        // Nothing was done to the drawing, and what is picked or painted is the real color.
        let after = drawer.document().unwrap();
        assert!(same(&before.0, &after.0) && before.1 == after.1);
        paint(&mut drawer, [1, 2, 3]);
        act(&mut drawer, Action::Pick);
        drag(&mut drawer, &[places[1], places[1]]);
        drawer.document().unwrap();
        assert_eq!(lock(&shared.settings).brush.color, BLUE);
        lock(&shared.settings).picking = false;
        paint(&mut drawer, RED);
        drawer.line(&[[700.0, 500.0], [900.0, 500.0]], [5000.0; 2]);
        let there = [800.0, 500.0];
        assert_eq!(on_paper(&drawer.document().unwrap().0, there), RED);
        assert!(near(on_screen(&mut drawer, &[there])[0], gray(RED)));
        // What is moved is gray too, and moving goes on when the switch is used.
        act(&mut drawer, Action::Use(Tool::Move));
        drawer.document().unwrap();
        assert!(near(on_screen(&mut drawer, &[there])[0], gray(RED)));
        act(&mut drawer, Action::Gray);
        assert_eq!(tool(&drawer), Tool::Move);
        assert_eq!(on_screen(&mut drawer, &[there]), [RED]);
        act(&mut drawer, Action::PutBack);

        // The picture for others has its colors.
        act(&mut drawer, Action::Gray);
        let file = folder.0.join("gray.png");
        act(&mut drawer, Action::Export);
        act(&mut drawer, Action::Answer(Answer::Export(ExportAs::Paper)));
        drawer.crew.studio.hear(Message::ExportTo(Some(file.clone())));
        let done = drawer.wait_for(|m| matches!(m, Message::Exported { .. })).unwrap();
        assert!(matches!(done, Message::Exported { result: Ok(()), .. }));
        let picture = project::open_picture(&file).unwrap();
        assert_eq!(on_paper(&picture, places[1]), BLUE);
        act(&mut drawer, Action::Gray);
        assert_eq!(on_screen(&mut drawer, &places), colors);
        drawer.crew.stop();
    }

    #[test]
    fn the_crosshair_is_seen_at_the_pointer_and_nowhere_else() {
        let mut drawer = start([1000, 800]);
        act(&mut drawer, Action::FullSize);
        drawer.settle().unwrap();
        let shared = Arc::clone(drawer.crew.shared());
        lock(&shared.settings).brush = brush::Brush::ink(100.0, BLUE);
        // Around this place of the window everything is white paper.
        let [x, y] = to_window(&drawer, [400.0, 400.0]).map(f64::floor);
        let dark = |drawer: &mut Headless, crosshair: Crosshair| {
            lock(&shared.settings).crosshair = crosshair;
            drawer.hand(Hand::Move([x, y]));
            drawer.settle().unwrap();
            let picture = || {
                let (sender, answer) = channel();
                lock(&shared.show).copy = Some(sender);
                shared.bell.ring(crate::shared::Rung::Once);
                answer.recv_timeout(PATIENCE).unwrap()
            };
            picture();
            let colors = picture();
            // How many pixels are not white, by how far they are from the pointer.
            let mut near_and_far = [0; 2];
            for (dx, dy) in (-80..80).flat_map(|dy| (-80..80).map(move |dx| (dx, dy))) {
                let at = ((y as i32 + dy) * SIZE[0] as i32 + x as i32 + dx) as usize * 3;
                let far = f64::from(dx).hypot(f64::from(dy)) > 35.0;
                near_and_far[usize::from(far)] += usize::from(colors[at] < 250);
            }
            near_and_far
        };
        let some = |ring, middle, size| Crosshair { ring, middle, size };
        // The cross of the system is in no picture. The ring is about 2 pi 50 pixels long.
        let [near, far] = dark(&mut drawer, some(true, Middle::Cross, 16.0));
        assert!(near == 0 && (300..700).contains(&far), "{near} {far}");
        assert_eq!(dark(&mut drawer, some(false, Middle::Cross, 16.0)), [0, 0]);
        let [near, far] = dark(&mut drawer, some(true, Middle::Dot, 16.0));
        assert!((5..60).contains(&near) && far > 300, "{near} {far}");
        // Every other one is seen too, and no two are the same.
        let mut seen = Vec::new();
        for middle in
            Middle::ALL.into_iter().filter(|m| !matches!(m, Middle::Cross | Middle::Nothing))
        {
            let there = dark(&mut drawer, some(false, middle, 40.0));
            assert!(there[0] + there[1] > 4, "{middle:?}: {there:?}");
            assert!(!seen.contains(&there), "{middle:?}: {there:?}");
            seen.push(there);
        }
        let small = dark(&mut drawer, some(false, Middle::OpenCross, 16.0));
        let big = dark(&mut drawer, some(false, Middle::OpenCross, 48.0));
        assert!(small[0] > 20 && big[0] > small[0] + 50 && big[1] == 0, "{small:?} {big:?}");
        // Nothing but a ring. Without a ring, or if it is too small, a dot says where it is.
        assert_eq!(dark(&mut drawer, some(true, Middle::Nothing, 16.0))[0], 0);
        assert!(dark(&mut drawer, some(false, Middle::Nothing, 16.0))[0] > 4);
        for size in [2.0, 1900.0] {
            lock(&shared.settings).brush.size = size;
            assert!(dark(&mut drawer, some(true, Middle::Nothing, 16.0))[0] > 4, "{size}");
        }
        // Neither with another tool, nor in the drawing.
        lock(&shared.settings).tool = Tool::Fill;
        assert_eq!(dark(&mut drawer, some(true, Middle::Dot, 16.0)), [0, 0]);
        assert_eq!(drawer.document().unwrap().0.layers[0].tiles.filled().count(), 0);
        drawer.crew.stop();
    }

    /// What is moved has to look the same as when it is put down.
    #[test]
    fn clipped_layers_and_folders_are_seen_as_they_are() {
        let mut drawer = start([1700, 1600]);
        let places =
            [[500.0, 700.0], [800.0, 700.0], [800.0, 500.0], [650.0, 720.0], [900.0, 900.0]];
        paint(&mut drawer, RED);
        drawer.line(&[[400.0, 700.0], [1000.0, 700.0]], [5000.0; 2]);
        act(&mut drawer, Action::Edit(Edit::NewLayer));
        paint(&mut drawer, BLUE);
        drawer.line(&[[800.0, 400.0], [800.0, 1100.0]], [5000.0; 2]);
        // The panels have to know the new layer first.
        drawer.document().unwrap();
        act(&mut drawer, Action::ClipLayer);
        let seen = on_screen(&mut drawer, &places[..3]);
        assert_eq!(seen, [RED, BLUE, [255; 3]]);
        // Also what is drawn right now, on both.
        drawer.line(&[[650.0, 300.0], [650.0, 900.0]], [5000.0; 2]);
        assert_eq!(on_screen(&mut drawer, &[[650.0, 700.0], [650.0, 400.0]]), [BLUE, [255; 3]]);
        let ids =
            lock(&drawer.crew.shared().status).layers.iter().map(|l| l.id).collect::<Vec<_>>();
        act(&mut drawer, Action::Activate(ids[0]));
        paint(&mut drawer, RED);
        drawer.line(&[[800.0, 500.0], [900.0, 900.0]], [5000.0; 2]);
        assert_eq!(on_screen(&mut drawer, &[places[2], places[4]]), [BLUE, RED]);

        for folder in [false, true] {
            if folder {
                act(&mut drawer, Action::Activate(ids[0]));
                drawer.document().unwrap();
                act(&mut drawer, Action::NewFolder);
                act(&mut drawer, Action::Edit(Edit::PutInFolder(ids[1], 1)));
                act(&mut drawer, Action::Edit(Edit::FolderOpacity(1, 0.5)));
            }
            for id in &ids {
                act(&mut drawer, Action::Activate(*id));
                act(&mut drawer, Action::Use(Tool::Move));
                let still = on_screen(&mut drawer, &places);
                let (document, _) = drawer.document().unwrap();
                for (seen, place) in still.into_iter().zip(places) {
                    let wanted = on_paper(&document, place);
                    assert!(near(seen, wanted), "{folder} {id} {place:?}: {seen:?} {wanted:?}");
                }
                drag(&mut drawer, &[[800.0, 700.0], [880.0, 740.0]]);
                let moving = on_screen(&mut drawer, &places);
                act(&mut drawer, Action::PutDown);
                let down = on_screen(&mut drawer, &places);
                let (document, _) = drawer.document().unwrap();
                for i in 0..places.len() {
                    assert!(near(moving[i], down[i]), "{folder} {id} {i}: {moving:?} {down:?}");
                    assert!(near(down[i], on_paper(&document, places[i])), "{folder} {id} {i}");
                }
                act(&mut drawer, Action::Undo);
            }
        }
        act(&mut drawer, Action::Edit(Edit::ShowFolder(1, false)));
        assert_eq!(on_screen(&mut drawer, &places), [[255; 3]; 5]);
        drawer.crew.stop();
    }

    /// The graphics chip bends it while it is held, and the processor when it is put down.
    #[test]
    fn a_warp_looks_the_same_when_it_is_put_down() {
        let mut drawer = start([1700, 1600]);
        paint(&mut drawer, RED);
        drawer.line(&[[400.0, 400.0], [1200.0, 400.0]], [5000.0; 2]);
        drawer.line(&[[400.0, 1000.0], [1200.0, 1000.0]], [5000.0; 2]);
        paint(&mut drawer, BLUE);
        drawer.line(&[[500.0, 400.0], [1100.0, 1000.0]], [5000.0; 2]);
        let (before, state) = drawer.document().unwrap();
        for turned in [false, true] {
            act(&mut drawer, Action::Warp);
            drawer.document().unwrap();
            assert!(lock(&drawer.crew.shared().settings).warp);
            let held = |drawer: &Headless| lock(&drawer.crew.shared().show).lifted.unwrap();
            if turned {
                let shared = Arc::clone(drawer.crew.shared());
                let mut show = lock(&shared.show);
                let placement = &mut show.lifted.as_mut().unwrap().placement;
                (placement.angle, placement.scale) = (0.4, [-0.8, 1.1]);
            }
            for (point, way) in [(5, [120.0, 60.0]), (3, [90.0, -110.0]), (14, [0.0, 170.0])] {
                let from = placing::points(&held(&drawer))[point];
                let to = [from[0] + way[0], from[1] + way[1]];
                drag(&mut drawer, &[from, to]);
                let there = placing::points(&held(&drawer))[point];
                assert!((there[0] - to[0]).hypot(there[1] - to[1]) < 3.0, "{there:?} {to:?}");
            }
            let places: Vec<_> = (0..400)
                .map(|i| [230.0 + (i % 20) as f64 * 61.0, 230.0 + (i / 20) as f64 * 61.0])
                .collect();
            // Without the lines and the points around it.
            let lifted = held(&drawer);
            let (edge, between) = placing::outline(&lifted);
            let lines: Vec<_> = edge.into_iter().chain(between.into_iter().flatten()).collect();
            let free = |place: &[f64; 2]| {
                lines.iter().all(|line| (line[0] - place[0]).hypot(line[1] - place[1]) > 40.0)
            };
            let places: Vec<_> = places.into_iter().filter(free).collect();
            assert!(places.len() > 100);
            let moving = on_screen(&mut drawer, &places);
            act(&mut drawer, Action::PutDown);
            let down = on_screen(&mut drawer, &places);
            let (document, _) = drawer.document().unwrap();
            // Right at an edge both can be a pixel apart.
            let is_edge = |[x, y]: [f64; 2]| {
                let around = [[-4.0, 0.0], [4.0, 0.0], [0.0, -4.0], [0.0, 4.0]];
                around.iter().any(|by| {
                    on_paper(&document, [x + by[0], y + by[1]]) != on_paper(&document, [x, y])
                })
            };
            for i in (0..places.len()).filter(|&i| !is_edge(places[i])) {
                assert!(near(moving[i], down[i]), "{:?}: {:?} {:?}", places[i], moving[i], down[i]);
            }
            let changed =
                places.iter().filter(|&&p| on_paper(&before, p) != on_paper(&document, p));
            assert!(changed.count() > 10);
            act(&mut drawer, Action::Undo);
            assert_eq!(drawer.document().unwrap().1, state);
        }
        // The next time it only moves.
        act(&mut drawer, Action::Use(Tool::Move));
        assert!(!lock(&drawer.crew.shared().settings).warp);
        drawer.crew.stop();
    }

    #[test]
    fn smudging_pulls_paint_and_can_be_undone() {
        let mut drawer = start([1000, 800]);
        paint(&mut drawer, RED);
        drawer.line(&[[300.0, 300.0], [300.0, 500.0]], [5000.0; 2]);
        let before = drawer.document().unwrap().0;
        let brush = lock(&drawer.crew.shared().settings).brush;
        act(&mut drawer, Action::Smudge);
        let last = lock(&drawer.crew.shared().settings).last_two;
        lock(&drawer.crew.shared().settings).brush.size = 60.0;
        drawer.line(&[[300.0, 400.0], [450.0, 400.0]], [5000.0; 2]);
        let there = [380.0, 400.0];
        let [seen] = on_screen(&mut drawer, &[there])[..] else { panic!("one place") };
        let wanted = on_paper(&drawer.document().unwrap().0, there);
        assert!(near(seen, wanted) && seen[1] < 200, "{seen:?} {wanted:?}");
        // It is no color that was used, and the brush is as it was.
        assert_eq!(lock(&drawer.crew.shared().settings).last_two, last);
        act(&mut drawer, Action::Undo);
        assert!(same(&before, &drawer.document().unwrap().0));
        act(&mut drawer, Action::Smudge);
        assert_eq!(lock(&drawer.crew.shared().settings).brush, brush);
        act(&mut drawer, Action::Smudge);
        assert_eq!(lock(&drawer.crew.shared().settings).brush.size, 60.0);
        act(&mut drawer, Action::Eraser);
        assert!(!lock(&drawer.crew.shared().settings).brush.smudges);
        drawer.crew.stop();
    }

    #[test]
    fn layers_are_seen_as_they_are_ordered() {
        let mut drawer = start([1700, 1600]);
        let both = [800.0, 700.0];
        paint(&mut drawer, RED);
        drawer.line(&[[400.0, 700.0], [1200.0, 700.0]], [5000.0; 2]);
        act(&mut drawer, Action::Edit(Edit::NewLayer));
        paint(&mut drawer, BLUE);
        drawer.line(&[[800.0, 400.0], [800.0, 1100.0]], [5000.0; 2]);
        assert_eq!(on_screen(&mut drawer, &[both, [500.0, 700.0]]), [BLUE, RED]);
        let status = lock(&drawer.crew.shared().status).clone();
        let [lower, upper] = [status.layers[0].id, status.layers[1].id];
        assert_eq!(status.active_layer, upper);

        // Drawing on the lower one goes under the upper one.
        act(&mut drawer, Action::Activate(lower));
        paint(&mut drawer, RED);
        drawer.line(&[both, [900.0, 700.0]], [5000.0; 2]);
        assert_eq!(on_screen(&mut drawer, &[both]), [BLUE]);

        act(&mut drawer, Action::Edit(Edit::Blend(upper, canvas::Blend::Multiply)));
        let dark = [0, 1, 2].map(|i| (f32::from(RED[i]) * f32::from(BLUE[i]) / 255.0) as u8);
        let seen = on_screen(&mut drawer, &[both])[0];
        assert!(near(seen, dark), "{seen:?} {dark:?}");
        act(&mut drawer, Action::Edit(Edit::Show(upper, false)));
        assert_eq!(on_screen(&mut drawer, &[both, [800.0, 500.0]]), [RED, [255; 3]]);

        // Nothing is drawn where nobody would see it.
        act(&mut drawer, Action::Activate(upper));
        let (_, state) = drawer.document().unwrap();
        drawer.line(&[both, [900.0, 700.0]], [5000.0; 2]);
        assert_eq!(drawer.document().unwrap().1, state);

        // A slider that moves is one step.
        act(&mut drawer, Action::Edit(Edit::Show(upper, true)));
        for i in 0..20 {
            act(&mut drawer, Action::Edit(Edit::Opacity(upper, 1.0 - i as f32 / 20.0)));
        }
        act(&mut drawer, Action::Undo);
        let (document, _) = drawer.document().unwrap();
        assert_eq!(document.layers[1].info.opacity, 1.0);
        assert!(document.layers[1].info.shown);
        // Back to the begin, and forward again.
        for _ in 0..30 {
            act(&mut drawer, Action::Undo);
        }
        let (document, state) = drawer.document().unwrap();
        assert_eq!((document.layers.len(), state), (1, 0));
        assert_eq!(on_screen(&mut drawer, &[both]), [[255; 3]]);
        for _ in 0..30 {
            act(&mut drawer, Action::Redo);
        }
        act(&mut drawer, Action::Edit(Edit::MergeDown));
        let (document, _) = drawer.document().unwrap();
        assert_eq!(document.layers.len(), 1);
        let seen = on_screen(&mut drawer, &[both, [500.0, 700.0]]);
        assert_eq!(seen, [both, [500.0, 700.0]].map(|place| on_paper(&document, place)));
        drawer.crew.stop();
    }

    #[test]
    fn selections_keep_everything_inside() {
        let mut drawer = start([1700, 1600]);
        act(&mut drawer, Action::Use(Tool::Box));
        drag(&mut drawer, &[[500.0, 500.0], [700.0, 620.0], [900.0, 800.0]]);
        act(&mut drawer, Action::Use(Tool::Lasso));
        drawer.crew.studio.held.shift = true;
        drag(&mut drawer, &[[1000.0, 500.0], [1200.0, 500.0], [1200.0, 800.0], [1000.0, 800.0]]);
        drawer.crew.studio.held.shift = false;
        drawer.document().unwrap();
        assert!(lock(&drawer.crew.shared().status).has_selection);
        act(&mut drawer, Action::Choose(brush::Kind::Ink));
        paint(&mut drawer, RED);
        drawer.line(&[[300.0, 650.0], [1400.0, 650.0]], [5000.0; 2]);
        let places = [[400.0, 650.0], [700.0, 650.0], [950.0, 650.0], [1100.0, 650.0]];
        let white = [255; 3];
        assert_eq!(on_screen(&mut drawer, &places), [white, RED, white, RED]);

        // Filling stays in there too.
        lock(&drawer.crew.shared().settings).brush.color = BLUE;
        act(&mut drawer, Action::Use(Tool::Fill));
        drag(&mut drawer, &[[700.0, 520.0]]);
        let places = [[700.0, 520.0], [700.0, 480.0], [700.0, 650.0], [1100.0, 520.0]];
        assert_eq!(on_screen(&mut drawer, &places), [BLUE, white, RED, white]);

        // Everything else is cleared.
        act(&mut drawer, Action::Edit(Edit::InvertSelection));
        act(
            &mut drawer,
            Action::Edit(Edit::SelectAlike {
                place: [700.0, 520.0],
                alike: canvas::Alike { tolerance: 0.1, all_layers: true, gap: 0 },
                join: canvas::Join::Replace,
            }),
        );
        act(&mut drawer, Action::Edit(Edit::Clear));
        act(&mut drawer, Action::Edit(Edit::SelectNothing));
        let seen = on_screen(&mut drawer, &[[700.0, 520.0], [700.0, 650.0]]);
        assert_eq!(seen, [white, RED]);
        assert!(!lock(&drawer.crew.shared().status).has_selection);
        // A click with a selecting tool selects nothing, also if the hand shakes a little.
        for tool in [Tool::Box, Tool::Ellipse, Tool::Lasso] {
            for click in [&[[700.0, 520.0]][..], &[[700.0, 520.0], [703.0, 520.0], [702.0, 522.0]]]
            {
                act(&mut drawer, Action::Edit(Edit::SelectAll));
                act(&mut drawer, Action::Use(tool));
                drag(&mut drawer, click);
                assert!(drawer.document().unwrap().0.selection.is_none(), "{tool:?} {click:?}");
            }
        }
        drawer.crew.stop();
    }

    #[test]
    fn several_layers_are_moved_together() {
        let mut drawer = start([1700, 1600]);
        // A line on each of four layers, all over each other. The third is clipped to the second.
        for (i, color) in [RED, [0, 160, 0], [0, 0, 255], [240, 200, 0]].into_iter().enumerate() {
            if i > 0 {
                act(&mut drawer, Action::Edit(Edit::NewLayer));
            }
            paint(&mut drawer, color);
            let y = 500.0 + 70.0 * i as f64;
            drawer.line(&[[400.0, y], [900.0, y]], [5000.0; 2]);
        }
        let ids: Vec<u32> =
            drawer.document().unwrap().0.layers.iter().map(|layer| layer.info.id).collect();
        act(&mut drawer, Action::Edit(Edit::Clip(ids[2], true)));
        act(&mut drawer, Action::Together(vec![ids[1], ids[2]]));
        drawer.document().unwrap();
        assert_eq!(lock(&drawer.crew.shared().status).chosen, ids[1..3]);

        let places: Vec<[f64; 2]> = (0..12)
            .flat_map(|x| {
                (0..8).map(move |y| [f64::from(x) * 80.0 + 410.0, f64::from(y) * 50.0 + 445.0])
            })
            .collect();
        let before = on_screen(&mut drawer, &places);
        act(&mut drawer, Action::Use(Tool::Move));
        drawer.document().unwrap();
        let held = lock(&drawer.crew.shared().show).lifted;
        // The box and its handles are only there while something is moved.
        let free = |place: [f64; 2], held: Option<Lifted>| {
            let Some(Lifted { bounds, placement, .. }) = held else { return true };
            let [x, y] = placement.back(bounds, place);
            let [left, top, right, bottom] = bounds.map(|side| side as f64);
            (left - x).max(x - right).max(top - y).max(y - bottom).abs() > 12.0
        };
        let near = |a: &[[u8; 3]], b: &[[u8; 3]], held: Option<Lifted>| {
            let all = a.iter().zip(b).zip(&places).filter(|(_, place)| free(**place, held));
            let far = all.flat_map(|((a, b), _)| a.iter().zip(b));
            far.map(|(a, b)| a.abs_diff(*b)).max().unwrap()
        };
        let lifted = on_screen(&mut drawer, &places);
        assert!(near(&lifted, &before, held) <= 4, "lifting changes how it looks");
        drag(&mut drawer, &[[600.0, 580.0], [700.0, 640.0], [900.0, 680.0]]);
        let held = lock(&drawer.crew.shared().show).lifted;
        let moving = on_screen(&mut drawer, &places);
        assert!(near(&moving, &before, held) > 100);
        act(&mut drawer, Action::PutDown);
        drawer.document().unwrap();
        let landed = on_screen(&mut drawer, &places);
        assert!(near(&landed, &moving, held) <= 4, "it lands where it was shown");
        // One step back brings all of them back, and they can be copied and merged.
        act(&mut drawer, Action::Undo);
        drawer.document().unwrap();
        assert!(near(&on_screen(&mut drawer, &places), &before, None) <= 1);
        act(&mut drawer, Action::Edit(Edit::CopyLayer));
        assert_eq!(drawer.document().unwrap().0.layers.len(), 6);
        act(&mut drawer, Action::Edit(Edit::MergeDown));
        assert_eq!(drawer.document().unwrap().0.layers.len(), 5);
        act(&mut drawer, Action::Together(ids.clone()));
        act(&mut drawer, Action::Edit(Edit::DeleteLayer));
        assert_eq!(drawer.document().unwrap().0.layers.len(), 1);
        assert_eq!(lock(&drawer.crew.shared().status).chosen.len(), 1);
        drawer.crew.stop();
    }

    /// How long a fill takes on a big drawing. Only to look at.
    #[test]
    #[ignore = "measures"]
    fn how_long_filling_takes() {
        let mut drawer = start([6000, 6000]);
        paint(&mut drawer, RED);
        drawer.line(&[[300.0, 700.0], [5400.0, 700.0]], [5000.0; 2]);
        for gap in [0, 8, 40, 100] {
            lock(&drawer.crew.shared().settings).alike.gap = gap;
            act(&mut drawer, Action::Use(Tool::Fill));
            let begun = std::time::Instant::now();
            drag(&mut drawer, &[[3000.0, 3000.0]]);
            drawer.document().unwrap();
            println!("{gap}: {:?}", begun.elapsed());
            act(&mut drawer, Action::Undo);
        }
        drawer.crew.stop();
    }

    #[test]
    fn round_and_painted_selections_and_polygons() {
        let mut drawer = start([1700, 1600]);
        let selected = |drawer: &mut Headless, places: &[[usize; 2]]| {
            let selection = drawer.document().unwrap().0.selection;
            places
                .iter()
                .map(|&[x, y]| selection.as_ref().map_or(0, |mask| mask.at(x, y)) == 255)
                .collect::<Vec<_>>()
        };
        act(&mut drawer, Action::Use(Tool::Ellipse));
        drag(&mut drawer, &[[400.0, 400.0], [500.0, 900.0], [800.0, 700.0]]);
        let places = [[600, 550], [410, 550], [600, 410], [420, 420], [790, 690]];
        assert_eq!(selected(&mut drawer, &places), [true, true, true, false, false]);

        // Painting adds to it, and Alt takes away.
        act(&mut drawer, Action::Use(Tool::Paint));
        lock(&drawer.crew.shared().settings).select_size = 100.0;
        drag(&mut drawer, &[[1000.0, 550.0], [1300.0, 550.0]]);
        let places = [[600, 550], [960, 550], [1150, 510], [1340, 550], [1150, 490], [1360, 550]];
        assert_eq!(selected(&mut drawer, &places), [true, true, true, true, false, false]);
        drawer.crew.studio.held.alt = true;
        drag(&mut drawer, &[[600.0, 550.0]]);
        drawer.crew.studio.held.alt = false;
        assert_eq!(selected(&mut drawer, &places[..2]), [false, true]);
        // The keys for the size of a brush are for it now.
        act(&mut drawer, Action::Bigger);
        assert_eq!(lock(&drawer.crew.shared().settings).select_size, 115.0);

        // A polygon is closed by its first corner, by a double click or by Enter.
        let corners = [[300.0, 300.0], [900.0, 300.0], [900.0, 900.0]];
        let places = [[800, 400], [400, 800]];
        act(&mut drawer, Action::Use(Tool::Polygon));
        for end in 0..3 {
            act(&mut drawer, Action::Edit(Edit::SelectNothing));
            for corner in corners {
                drag(&mut drawer, &[corner]);
            }
            assert!(drawer.crew.studio.has_corners());
            assert_eq!(selected(&mut drawer, &places), [false, false]);
            match end {
                0 => drag(&mut drawer, &corners[..1]),
                1 => drag(&mut drawer, &corners[2..]),
                _ => act(&mut drawer, Action::PutDown),
            }
            assert!(!drawer.crew.studio.has_corners());
            assert_eq!(selected(&mut drawer, &places), [true, false], "{end}");
        }
        // Undo takes back a corner, Esc all of them, and another tool too.
        for corner in corners {
            drag(&mut drawer, &[corner]);
        }
        act(&mut drawer, Action::Undo);
        act(&mut drawer, Action::PutDown);
        assert_eq!(selected(&mut drawer, &places), [true, false]);
        for end in [Action::PutBack, Action::Use(Tool::Lasso)] {
            act(&mut drawer, Action::Use(Tool::Polygon));
            drag(&mut drawer, &corners[..1]);
            act(&mut drawer, end);
            assert!(!drawer.crew.studio.has_corners());
            assert!(lock(&drawer.crew.shared().show).outline.is_empty());
        }
        drawer.crew.stop();
    }

    /// While something is moved the graphics chip shows it, and at the end the processor
    /// calculates it. Both have to be the same.
    #[test]
    fn what_is_moved_looks_the_same_before_and_after() {
        let mut drawer = start([1700, 1600]);
        paint(&mut drawer, RED);
        drawer.line(&[[300.0, 700.0], [1400.0, 700.0]], [5000.0; 2]);
        act(&mut drawer, Action::Edit(Edit::NewLayer));
        paint(&mut drawer, BLUE);
        drawer.line(&[[500.0, 650.0], [900.0, 650.0]], [5000.0; 2]);
        act(&mut drawer, Action::Edit(Edit::Opacity(2, 0.8)));
        act(&mut drawer, Action::Edit(Edit::Blend(2, canvas::Blend::Multiply)));
        act(&mut drawer, Action::Edit(Edit::NewLayer));
        paint(&mut drawer, [30, 160, 60]);
        drawer.line(&[[850.0, 300.0], [850.0, 1200.0]], [5000.0; 2]);
        act(&mut drawer, Action::Edit(Edit::Opacity(3, 0.6)));
        act(&mut drawer, Action::Edit(Edit::Blend(3, canvas::Blend::Screen)));
        let (before, state) = drawer.document().unwrap();
        let id = before.layers[1].info.id;
        act(&mut drawer, Action::Activate(id));

        let places: Vec<_> = (0..2000)
            .map(|i| [330.0 + f64::from(i * 53 % 1050), 420.0 + f64::from(i * 37 % 611)])
            .collect();
        let first = on_screen(&mut drawer, &places);
        act(&mut drawer, Action::Use(Tool::Move));
        let lifted = on_screen(&mut drawer, &places);
        let differ = |a: &[[u8; 3]], b: &[[u8; 3]], box_around: Option<Lifted>| {
            // The box and its handles are only there while something is moved.
            let free = |place: [f64; 2]| {
                let Some(Lifted { bounds, placement, .. }) = box_around else { return true };
                let [x, y] = placement.back(bounds, place);
                let [left, top, right, bottom] = bounds.map(|side| side as f64);
                let out = (left - x).max(x - right).max(top - y).max(y - bottom);
                out.abs() > 12.0
            };
            let all = a.iter().zip(b).zip(&places);
            all.filter(|((a, b), place)| free(**place) && !near(**a, **b)).count()
        };
        let held = |drawer: &Headless| lock(&drawer.crew.shared().show).lifted;
        assert_eq!(differ(&first, &lifted, held(&drawer)), 0);

        // Back is really back, also with Undo.
        drag(&mut drawer, &[[700.0, 650.0], [800.0, 900.0]]);
        act(&mut drawer, Action::Undo);
        assert_eq!(drawer.document().unwrap().1, state);
        assert_eq!(on_screen(&mut drawer, &places), first);
        assert_eq!(lock(&drawer.crew.shared().settings).tool, Tool::Draw);

        act(&mut drawer, Action::Use(Tool::Move));
        drawer.document().unwrap();
        drag(&mut drawer, &[[700.0, 650.0], [800.0, 760.0]]);
        // Turns, and one corner gets bigger.
        let middle = lock(&drawer.crew.shared().show).lifted.unwrap().placement.middle;
        drag(&mut drawer, &[[middle[0], middle[1] - 200.0], [middle[0] + 90.0, middle[1] - 180.0]]);
        let corner = placing::handles(&lock(&drawer.crew.shared().show).lifted.unwrap())[2].1;
        drag(&mut drawer, &[corner, [corner[0] + 60.0, corner[1] + 40.0]]);
        act(&mut drawer, Action::Flip([true, false]));
        let moving = on_screen(&mut drawer, &places);
        assert!(differ(&first, &moving, None) > 300);
        let box_around = held(&drawer);
        // Nothing is in the drawing yet, and drawing files don't get half a thing.
        assert!(same(&before, &drawer.document().unwrap().0));
        act(&mut drawer, Action::PutDown);
        let landed = on_screen(&mut drawer, &places);
        // The chip is less exact at soft edges.
        let count = differ(&moving, &landed, box_around);
        assert!(count < 12, "{count}");
        let (document, after) = drawer.document().unwrap();
        assert_ne!(after, state);
        let wanted: Vec<_> = places.iter().map(|&place| on_paper(&document, place)).collect();
        // Seen from a little further away, edges are softer.
        let count = differ(&landed, &wanted, None);
        assert!(count < 60, "{count}");
        act(&mut drawer, Action::Undo);
        assert!(same(&before, &drawer.document().unwrap().0));
        assert_eq!(on_screen(&mut drawer, &places), first);
        drawer.crew.stop();
    }

    #[test]
    fn arrow_keys_move_a_piece_by_whole_pixels() {
        let mut drawer = start(SIZE);
        paint(&mut drawer, RED);
        // Before there is a piece they do nothing.
        act(&mut drawer, Action::Nudge([1, 0]));
        drawer.line(&[[600.0, 500.0], [900.0, 500.0]], [5000.0; 2]);
        let (before, state) = drawer.document().unwrap();
        for (by, way) in
            [(vec![[1, 0]], [1_isize, 0]), (vec![[-10, 0], [0, 10], [0, -1]], [-10, 9])]
        {
            act(&mut drawer, Action::Use(Tool::Move));
            drawer.document().unwrap();
            for by in by {
                act(&mut drawer, Action::Nudge(by));
            }
            act(&mut drawer, Action::PutDown);
            let (after, _) = drawer.document().unwrap();
            // Not one pixel is softer than before.
            let (old, new) = (&before.layers[0].tiles, &after.layers[0].tiles);
            for (x, y) in (580_usize..920).flat_map(|x| (470_usize..530).map(move |y| (x, y))) {
                let there = new.pixel(x.strict_add_signed(way[0]), y.strict_add_signed(way[1]));
                assert_eq!(there, old.pixel(x, y), "{x} {y}");
            }
            // It is one step, however many keys there were.
            act(&mut drawer, Action::Undo);
            assert_eq!(drawer.document().unwrap().1, state);
        }
        drawer.crew.stop();
    }

    #[test]
    fn an_arrow_moves_one_pixel_also_from_half_a_pixel() {
        let mut drawer = start(SIZE);
        paint(&mut drawer, RED);
        drawer.line(&[[600.0, 500.0], [900.0, 500.0]], [5000.0; 2]);
        act(&mut drawer, Action::Use(Tool::Move));
        drawer.document().unwrap();
        let held = |drawer: &Headless| lock(&drawer.crew.shared().show).lifted.unwrap();
        // Where the left side is seen.
        let left = |drawer: &Headless| {
            let Lifted { bounds, placement, .. } = held(drawer);
            placement.settled(bounds).corners(bounds)[0][0]
        };
        // A drag with the mouse can leave it half a pixel outside of the drawing.
        let bounds = held(&drawer).bounds;
        lock(&drawer.crew.shared().show).lifted.as_mut().unwrap().placement.middle[0] =
            (bounds[2] - bounds[0]) as f64 / 2.0 - 0.5;
        let before = left(&drawer);
        act(&mut drawer, Action::Nudge([1, 0]));
        assert_eq!(left(&drawer) - before, 1.0);
        drawer.crew.stop();
    }

    #[test]
    fn moving_ends_when_something_else_begins() {
        let folder = Folder::new("landing");
        let mut drawer = start([1700, 1600]);
        let tool = |drawer: &Headless| lock(&drawer.crew.shared().settings).tool;
        // There is nothing to move yet.
        act(&mut drawer, Action::Use(Tool::Move));
        drawer.document().unwrap();
        assert_eq!(tool(&drawer), Tool::Draw);

        paint(&mut drawer, RED);
        drawer.line(&[[500.0, 600.0], [700.0, 600.0]], [5000.0; 2]);
        act(
            &mut drawer,
            Action::Edit(Edit::Select {
                corners: vec![[400.0, 400.0], [600.0, 400.0], [600.0, 800.0], [400.0, 800.0]],
                join: canvas::Join::Replace,
            }),
        );
        act(&mut drawer, Action::Use(Tool::Move));
        drawer.document().unwrap();
        drag(&mut drawer, &[[550.0, 600.0], [550.0, 1000.0]]);
        // A saved file has it at its new place.
        act(&mut drawer, Action::Save);
        assert_eq!(tool(&drawer), Tool::Draw);
        drawer.save(&folder.0.join("a.drawer")).unwrap();
        let saved = project::open(&folder.0.join("a.drawer"), desk()).unwrap().document;
        let white = [255; 3];
        let places = [[550.0, 600.0], [550.0, 1000.0], [650.0, 600.0]];
        assert_eq!(places.map(|place| on_paper(&saved, place)), [white, RED, RED]);
        assert_eq!(on_screen(&mut drawer, &places), [white, RED, RED]);

        // Closing in the middle of it asks, and keeps it.
        act(&mut drawer, Action::Use(Tool::Move));
        drawer.document().unwrap();
        drag(&mut drawer, &[[550.0, 1000.0], [550.0, 1200.0]]);
        drawer.crew.studio.close();
        assert_eq!(question(&drawer), Some(Question::Unsaved));
        act(&mut drawer, Action::Answer(Answer::Cancel));
        let (document, _) = drawer.document().unwrap();
        assert_eq!(on_paper(&document, [550.0, 1200.0]), RED);
        // Drawer can stop while something is in the hand.
        act(&mut drawer, Action::Use(Tool::Move));
        drawer.crew.stop();
    }

    fn tool(drawer: &Headless) -> Tool {
        lock(&drawer.crew.shared().settings).tool
    }

    #[test]
    fn new_colors_look_the_same_before_and_after() {
        let mut drawer = start([1700, 1600]);
        act(&mut drawer, Action::Use(Tool::Adjust));
        drawer.document().unwrap();
        // There is nothing to change yet.
        assert_eq!(tool(&drawer), Tool::Draw);

        paint(&mut drawer, [180, 90, 60]);
        for y in [500.0, 600.0, 700.0] {
            drawer.line(&[[300.0, y], [1300.0, y]], [9000.0; 2]);
            lock(&drawer.crew.shared().settings).brush.color[2] += 60;
        }
        // Something see-through above it.
        act(&mut drawer, Action::Edit(Edit::NewLayer));
        paint(&mut drawer, BLUE);
        drawer.line(&[[1100.0, 400.0], [1100.0, 900.0]], [9000.0; 2]);
        let upper = drawer.document().unwrap().0.active_layer().info.id;
        act(&mut drawer, Action::Edit(Edit::Opacity(upper, 0.5)));
        let lower = lock(&drawer.crew.shared().status).layers[0].id;
        act(&mut drawer, Action::Activate(lower));
        // The left half is selected.
        let corners = vec![[0.0, 0.0], [800.0, 0.0], [800.0, 1600.0], [0.0, 1600.0]];
        let join = canvas::Join::Replace;
        act(&mut drawer, Action::Edit(Edit::Select { corners, join }));

        let places: Vec<_> = [500.0, 610.0, 720.0]
            .into_iter()
            .flat_map(|y| [400.0, 700.0, 900.0, 1100.0].map(|x| [x, y]))
            .chain([[600.0, 1200.0]])
            .collect();
        act(&mut drawer, Action::Edit(Edit::SelectNothing));
        let old = on_screen(&mut drawer, &places);
        let (whole, before) = drawer.document().unwrap();
        for (selected, adjust) in [
            (false, canvas::Adjust { brightness: 0.4, warmth: -0.5, ..Default::default() }),
            (false, canvas::Adjust { contrast: 0.7, saturation: 0.8, ..Default::default() }),
            (false, canvas::Adjust { contrast: -0.6, hue: 140.0, ..Default::default() }),
            (true, canvas::Adjust { brightness: -0.7, hue: -60.0, ..Default::default() }),
        ] {
            if selected {
                act(&mut drawer, Action::Undo);
            }
            act(&mut drawer, Action::Use(Tool::Adjust));
            drawer.document().unwrap();
            let set = |drawer: &Headless| {
                lock(&drawer.crew.shared().settings).adjust = adjust;
                drawer.crew.shared().bell.ring(crate::shared::Rung::Once);
            };
            // First without any change.
            assert_eq!(on_screen(&mut drawer, &places), old, "{adjust:?}");
            set(&drawer);
            let shown = on_screen(&mut drawer, &places);
            assert_ne!(shown, old);
            // Cancel brings everything back.
            act(&mut drawer, Action::PutBack);
            assert_eq!(on_screen(&mut drawer, &places), old);
            act(&mut drawer, Action::Use(Tool::Adjust));
            drawer.document().unwrap();
            assert!(lock(&drawer.crew.shared().settings).adjust.is_nothing());
            set(&drawer);
            // Another tool keeps it, like Enter.
            act(&mut drawer, Action::Use(Tool::Fill));
            assert_eq!(tool(&drawer), Tool::Fill);
            let after = on_screen(&mut drawer, &places);
            for (i, (shown, after)) in shown.iter().zip(&after).enumerate() {
                assert!(near(*shown, *after), "{:?} {shown:?} {after:?}", places[i]);
                let right = places[i][0] > 800.0;
                if selected && right || i == places.len() - 1 {
                    assert_eq!(*after, old[i]);
                }
            }
            // All of it is one step.
            act(&mut drawer, Action::Undo);
            if !selected {
                let (document, state) = drawer.document().unwrap();
                assert!(state == before && same(&document, &whole));
            }
        }
        drawer.crew.stop();
    }

    fn size(drawer: &Headless) -> [u32; 2] {
        lock(&drawer.crew.shared().show).size
    }

    #[test]
    fn a_drawing_can_be_cropped() {
        let folder = Folder::new("cropping");
        let file = folder.0.join("a.drawer");
        let mut drawer = start([1700, 1600]);
        paint(&mut drawer, RED);
        drawer.line(&[[200.0, 300.0], [1500.0, 300.0]], [9000.0; 2]);
        act(&mut drawer, Action::Edit(Edit::NewLayer));
        paint(&mut drawer, BLUE);
        drawer.line(&[[900.0, 300.0], [900.0, 1400.0]], [9000.0; 2]);
        drawer.save(&file).unwrap();
        let (whole, state) = drawer.document().unwrap();

        act(&mut drawer, Action::Use(Tool::Crop));
        drawer.document().unwrap();
        let frame = |drawer: &Headless| lock(&drawer.crew.shared().show).crop;
        assert_eq!(frame(&drawer), Some([0, 0, 1700, 1600]));
        // Whoever begins something else didn't want to crop.
        drag(&mut drawer, &[[500.0, 200.0], [600.0, 300.0]]);
        act(&mut drawer, Action::Choose(brush::Kind::Ink));
        assert_eq!((tool(&drawer), frame(&drawer)), (Tool::Draw, None));
        assert_eq!(drawer.document().unwrap().1, state);

        act(&mut drawer, Action::Use(Tool::Crop));
        drawer.document().unwrap();
        drag(&mut drawer, &[[500.0, 200.0], [900.0, 700.0], [1100.0, 1000.0]]);
        let [left, top, right, bottom] = frame(&drawer).unwrap();
        assert!(
            [left, top, right, bottom]
                .iter()
                .zip([500, 200, 1100, 1000])
                .all(|(a, b)| a.abs_diff(b) <= 1)
        );
        // A click beside it is no new box.
        drag(&mut drawer, &[[300.0, 900.0], [303.0, 898.0]]);
        assert_eq!(frame(&drawer), Some([left, top, right, bottom]));
        // What will be gone is dark.
        let seen = on_screen(&mut drawer, &[[800.0, 300.0], [300.0, 300.0], [300.0, 900.0]]);
        assert_eq!(seen[0], RED);
        assert!(near(seen[1], RED.map(|v| (f32::from(v) * 0.35) as u8)), "{seen:?}");
        assert!(near(seen[2], [89; 3]), "{seen:?}");
        // A handle, then all of it.
        drag(&mut drawer, &[[right as f64, 600.0], [right as f64 + 200.0, 650.0]]);
        drag(&mut drawer, &[[700.0, 600.0], [690.0, 580.0]]);
        let new = frame(&drawer).unwrap();
        assert!(new[0].abs_diff(left - 10) <= 1 && new[2].abs_diff(right + 190) <= 1, "{new:?}");
        assert!(new[1].abs_diff(top - 20) <= 1 && new[3].abs_diff(bottom - 20) <= 1, "{new:?}");
        act(&mut drawer, Action::PutDown);
        let (document, _) = drawer.document().unwrap();
        let [wide, high] = [new[2] - new[0], new[3] - new[1]].map(|side| side as u32);
        assert_eq!([document.width(), document.height()], [wide, high]);
        assert_eq!(size(&drawer), [wide, high]);
        assert!(same(&document, &whole.cropped(new)));
        // The screen shows it completely, and the hand still draws where it is.
        let moved = |x: f64, y: f64| [x - new[0] as f64, y - new[1] as f64];
        let places = [moved(600.0, 300.0), moved(900.0, 700.0), moved(600.0, 700.0)];
        assert_eq!(on_screen(&mut drawer, &places), [RED, BLUE, [255; 3]]);
        paint(&mut drawer, RED);
        drawer.line(&[moved(550.0, 700.0), moved(650.0, 700.0)], [5000.0; 2]);
        assert_eq!(on_screen(&mut drawer, &places), [RED, BLUE, RED]);

        // Saving into the same file, and opening it.
        let (document, _) = drawer.document().unwrap();
        drawer.save(&file).unwrap();
        assert!(same(&project::open(&file, desk()).unwrap().document, &document));
        act(&mut drawer, Action::Undo);
        act(&mut drawer, Action::Undo);
        let (document, now) = drawer.document().unwrap();
        assert!(now == state && same(&document, &whole));
        assert_eq!(size(&drawer), [1700, 1600]);
        let places = [[300.0, 300.0], [900.0, 1300.0], [600.0, 700.0]];
        assert_eq!(on_screen(&mut drawer, &places), [RED, BLUE, [255; 3]]);
        drawer.save(&file).unwrap();
        assert!(same(&project::open(&file, desk()).unwrap().document, &whole));

        // It begins at what is selected.
        let corners = vec![[100.0, 200.0], [400.0, 200.0], [400.0, 600.0], [100.0, 600.0]];
        let join = canvas::Join::Replace;
        act(&mut drawer, Action::Edit(Edit::Select { corners, join }));
        act(&mut drawer, Action::Use(Tool::Crop));
        drawer.document().unwrap();
        assert_eq!(frame(&drawer), Some([100, 200, 400, 600]));
        act(&mut drawer, Action::PutDown);
        let (document, _) = drawer.document().unwrap();
        assert_eq!([document.width(), document.height()], [300, 400]);
        assert!(document.selection.is_none());
        act(&mut drawer, Action::Undo);
        assert!(drawer.document().unwrap().0.selection.is_some());
        drawer.crew.stop();
    }

    #[test]
    fn a_drawing_can_be_resized() {
        let mut drawer = start([1000, 800]);
        paint(&mut drawer, RED);
        drawer.line(&[[200.0, 400.0], [800.0, 400.0]], [9000.0; 2]);
        let (whole, _) = drawer.document().unwrap();
        act(&mut drawer, Action::Resize);
        drawer.document().unwrap();
        assert_eq!(question(&drawer), Some(Question::Resize([1000, 800])));
        act(&mut drawer, Action::Answer(Answer::Resize([500, 1600])));
        let (document, _) = drawer.document().unwrap();
        assert_eq!([document.width(), document.height()], [500, 1600]);
        let places = [[250.0, 800.0], [250.0, 600.0], [50.0, 800.0]];
        assert_eq!(on_screen(&mut drawer, &places), [RED, [255; 3], [255; 3]]);
        act(&mut drawer, Action::Undo);
        assert!(same(&drawer.document().unwrap().0, &whole));
        act(&mut drawer, Action::Redo);
        assert_eq!(on_screen(&mut drawer, &places), [RED, [255; 3], [255; 3]]);
        // The same size changes nothing, and an impossible one is refused.
        let (_, state) = drawer.document().unwrap();
        act(&mut drawer, Action::Answer(Answer::Resize([500, 1600])));
        assert_eq!(drawer.document().unwrap().1, state);
        // Asked right after another change, it knows the new size.
        act(&mut drawer, Action::Undo);
        act(&mut drawer, Action::Resize);
        drawer.document().unwrap();
        assert_eq!(question(&drawer), Some(Question::Resize([1000, 800])));
        act(&mut drawer, Action::Answer(Answer::Resize([0, 99_999])));
        assert!(matches!(question(&drawer), Some(Question::Problem(_))));
        drawer.crew.stop();
    }

    #[test]
    fn a_brush_stays_inside_of_what_is_painted() {
        let mut drawer = start([1000, 800]);
        // Nothing is there yet, so nothing gets selected.
        act(&mut drawer, Action::Edit(Edit::SelectPainted));
        assert!(drawer.document().unwrap().0.selection.is_none());
        assert!(lock(&drawer.crew.shared().status).note.is_some());
        paint(&mut drawer, RED);
        drawer.line(&[[200.0, 400.0], [800.0, 400.0]], [9000.0; 2]);
        act(&mut drawer, Action::Edit(Edit::SelectPainted));
        act(&mut drawer, Action::Edit(Edit::NewLayer));
        paint(&mut drawer, BLUE);
        drawer.line(&[[500.0, 100.0], [500.0, 700.0]], [9000.0; 2]);
        let look = |drawer: &mut Headless, places: &[[f64; 2]]| {
            let (document, _) = drawer.document().unwrap();
            places.iter().map(|&place| on_paper(&document, place)).collect::<Vec<_>>()
        };
        let places = [[500.0, 400.0], [300.0, 400.0], [500.0, 300.0], [500.0, 465.0]];
        assert_eq!(look(&mut drawer, &places), [BLUE, RED, [255; 3], [255; 3]]);
        // The line is 120 wide. 20 further out, the last of these places is inside.
        act(&mut drawer, Action::Undo);
        act(&mut drawer, Action::Edit(Edit::Edge(Edge::Bigger(20))));
        drawer.line(&[[500.0, 100.0], [500.0, 700.0]], [9000.0; 2]);
        assert_eq!(look(&mut drawer, &places), [BLUE, RED, [255; 3], BLUE]);
        // So much smaller, nothing would be left, so it stays as it is.
        let (before, state) = drawer.document().unwrap();
        act(&mut drawer, Action::Edit(Edit::Edge(Edge::Smaller(100))));
        assert_eq!(drawer.document().unwrap().1, state);
        // Each change of the edge is one step.
        act(&mut drawer, Action::Edit(Edit::Edge(Edge::Softer(10))));
        assert_ne!(drawer.document().unwrap().1, state);
        act(&mut drawer, Action::Undo);
        let (after, _) = drawer.document().unwrap();
        assert_eq!(after.selection, before.selection);
        drawer.crew.stop();
    }

    #[test]
    fn a_drawing_can_be_turned_and_flipped() {
        let folder = Folder::new("turned");
        let mut drawer = start([1000, 800]);
        paint(&mut drawer, RED);
        drawer.line(&[[100.0, 100.0], [100.0, 300.0]], [9000.0; 2]);
        act(&mut drawer, Action::Edit(Edit::NewLayer));
        paint(&mut drawer, BLUE);
        drawer.line(&[[700.0, 700.0], [900.0, 700.0]], [9000.0; 2]);
        let (whole, _) = drawer.document().unwrap();
        let nothing = [255; 3];
        for (turn, new, red, blue) in [
            (Turn::Right, [800, 1000], [600.0, 100.0], [100.0, 800.0]),
            (Turn::Left, [800, 1000], [200.0, 900.0], [700.0, 200.0]),
            (Turn::Over, [1000, 800], [900.0, 200.0], [200.0, 700.0]),
        ] {
            act(&mut drawer, Action::Edit(Edit::Turn(turn)));
            assert_eq!(on_screen(&mut drawer, &[red, blue, [400.0, 500.0]]), [RED, BLUE, nothing]);
            assert_eq!(size(&drawer), new);
            // It can be saved in the same file and opened again.
            let file = folder.0.join("turned.drawer");
            drawer.save(&file).unwrap();
            let (turned, _) = drawer.document().unwrap();
            assert!(same(&project::open(&file, desk()).unwrap().document, &turned));
            // The end of the last line is not where it was. So this is only a dot.
            drawer.crew.studio.held.shift = true;
            drag(&mut drawer, &[[400.0, 500.0]]);
            drawer.crew.studio.held.shift = false;
            assert_eq!(on_screen(&mut drawer, &[[400.0, 500.0]]), [BLUE]);
            let (dotted, _) = drawer.document().unwrap();
            let changed = canvas::look_changes(&turned, &dotted).len();
            assert!(changed <= 4, "{turn:?}: {changed}");
            act(&mut drawer, Action::Undo);
            act(&mut drawer, Action::Undo);
            assert!(same(&drawer.document().unwrap().0, &whole));
        }
        drawer.crew.stop();
    }

    #[test]
    fn a_drawing_is_never_seen_half_flipped() {
        let mut drawer = start([3000, 2000]);
        for (color, left) in [(RED, 0.0), (BLUE, 1500.0)] {
            let right = left + 1500.0;
            let corners = vec![[left, 0.0], [right, 0.0], [right, 2000.0], [left, 2000.0]];
            let join = canvas::Join::Replace;
            act(&mut drawer, Action::Edit(Edit::Select { corners, join }));
            act(&mut drawer, Action::Edit(Edit::FillSelection { color, opacity: 1.0 }));
        }
        act(&mut drawer, Action::Edit(Edit::SelectNothing));
        let rows: Vec<f64> = (0..10).map(|row| 100.0 + 200.0 * f64::from(row)).collect();
        let side = |x: f64| rows.iter().map(|&y| [x, y]).collect::<Vec<_>>();
        assert_eq!(on_screen(&mut drawer, &side(300.0)), [RED; 10]);
        let places = [300.0, 2700.0].map(|x| {
            side(x).into_iter().map(|place| to_window(&drawer, place)).collect::<Vec<_>>()
        });
        let flip = Action::Edit(Edit::Turn(Turn::Over));
        let steps = [flip.clone(), Action::Undo, Action::Redo, flip, Action::Undo, Action::Undo];
        for (i, step) in steps.into_iter().enumerate() {
            let [before, after] = if i % 2 == 0 { [RED, BLUE] } else { [BLUE, RED] };
            act(&mut drawer, step);
            loop {
                let (sender, answer) = channel();
                lock(&drawer.crew.shared().show).copy = Some(sender);
                drawer.crew.shared().bell.ring(crate::shared::Rung::Once);
                let colors = answer.recv_timeout(PATIENCE).unwrap();
                let [left, right] = [0, 1].map(|i| {
                    let color = |&[x, y]: &[f64; 2]| {
                        let at = (y as usize * SIZE[0] as usize + x as usize) * 3;
                        [colors[at], colors[at + 1], colors[at + 2]]
                    };
                    places[i].iter().map(color).collect::<Vec<_>>()
                });
                if left == [after; 10] {
                    assert_eq!(right, [before; 10]);
                    break;
                }
                assert_eq!((left, right), (vec![before; 10], vec![after; 10]));
            }
        }
        drawer.crew.stop();
    }

    fn picture(drawer: &mut Headless) {
        let news = drawer.wait_for(|m| matches!(m, Message::Picture { .. })).unwrap();
        drawer.crew.studio.hear(news);
    }

    #[test]
    fn photos_can_be_opened_and_added() {
        let folder = Folder::new("photos");
        let photo = folder.0.join("holiday.png");
        let colors: Vec<u8> = (0..600 * 400).flat_map(|_| BLUE).collect();
        write_png(&photo, [600, 400], &colors).unwrap();
        let original = std::fs::read(&photo).unwrap();

        // Dropped on nothing, it is a drawing of its own.
        let mut drawer = start([1000, 800]);
        drawer.crew.studio.dropped(photo.clone());
        picture(&mut drawer);
        assert_eq!(size(&drawer), [600, 400]);
        assert_eq!(drawer.crew.studio.title(), "holiday - Drawer");
        assert!(!drawer.crew.studio.is_unsaved());
        assert_eq!(on_screen(&mut drawer, &[[5.0, 5.0], [595.0, 395.0]]), [BLUE; 2]);
        // Saving never touches the photo.
        paint(&mut drawer, RED);
        drawer.line(&[[100.0, 200.0], [300.0, 200.0]], [5000.0; 2]);
        act(&mut drawer, Action::Save);
        let name = "holiday".to_owned();
        assert_eq!(drawer.crew.studio.wish(), Some(Wish::AskWhereToSave { name }));
        drawer.save(&folder.0.join("holiday.drawer")).unwrap();
        assert_eq!(std::fs::read(&photo).unwrap(), original);

        // Now something is there, so the next one becomes a layer that can be moved.
        drawer.crew.studio.dropped(photo.clone());
        picture(&mut drawer);
        drawer.document().unwrap();
        assert_eq!((tool(&drawer), size(&drawer)), (Tool::Move, [600, 400]));
        let names = |drawer: &Headless| {
            let status = lock(&drawer.crew.shared().status);
            status.layers.iter().map(|layer| layer.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(names(&drawer), ["Picture", "holiday"]);
        assert_eq!(on_screen(&mut drawer, &[[200.0, 200.0]]), [BLUE]);
        act(&mut drawer, Action::PutBack);
        act(&mut drawer, Action::Undo);
        assert_eq!(on_screen(&mut drawer, &[[200.0, 200.0]]), [RED]);
        assert_eq!(names(&drawer), ["Picture"]);

        // Through the menus.
        act(&mut drawer, Action::Place);
        assert_eq!(drawer.crew.studio.wish(), Some(Wish::AskWhatToPlace));
        drawer.crew.studio.hear(Message::PlaceFrom(Some(folder.0.join("nothing.png"))));
        picture(&mut drawer);
        assert!(matches!(question(&drawer), Some(Question::Problem(_))));
        act(&mut drawer, Action::Answer(Answer::Cancel));
        drawer.crew.studio.hear(Message::OpenFrom(Some(photo.clone())));
        picture(&mut drawer);
        drawer.document().unwrap();
        assert_eq!(on_screen(&mut drawer, &[[200.0, 200.0]]), [BLUE]);
        // The export doesn't offer the name of the photo.
        act(&mut drawer, Action::Answer(Answer::Export(ExportAs::Paper)));
        let (name, how) = ("holiday edited".to_owned(), ExportAs::Paper);
        assert_eq!(drawer.crew.studio.wish(), Some(Wish::AskWhereToExport { name, how }));
        // Something that is no picture changes nothing.
        std::fs::write(&photo, "nothing").unwrap();
        drawer.crew.studio.open_this(photo);
        picture(&mut drawer);
        assert!(matches!(question(&drawer), Some(Question::Problem(_))));
        assert_eq!(size(&drawer), [600, 400]);
        drawer.crew.stop();
    }

    /// Something is lifted while its colors change. On a layer that is see-through, or that mixes
    /// with the others, what stays below would be seen too.
    #[test]
    fn new_colors_look_the_same_on_any_layer() {
        let mut drawer = start([1000, 800]);
        paint(&mut drawer, [220, 160, 90]);
        drawer.line(&[[300.0, 200.0], [300.0, 600.0]], [9000.0; 2]);
        act(&mut drawer, Action::Edit(Edit::NewLayer));
        paint(&mut drawer, [90, 60, 150]);
        drawer.line(&[[100.0, 400.0], [900.0, 400.0]], [9000.0; 2]);
        // The edge of the selection goes through some of the tiles.
        let corners = vec![[0.0, 0.0], [450.0, 0.0], [450.0, 800.0], [0.0, 800.0]];
        let join = canvas::Join::Replace;
        act(&mut drawer, Action::Edit(Edit::Select { corners, join }));
        let id = drawer.document().unwrap().0.active_layer().info.id;
        let places = [200.0, 300.0, 400.0, 440.0, 460.0, 600.0].map(|x| [x, 400.0]);
        for blend in canvas::Blend::ALL {
            for opacity in [1.0, 0.5] {
                act(&mut drawer, Action::Edit(Edit::Blend(id, blend)));
                act(&mut drawer, Action::Edit(Edit::Opacity(id, opacity)));
                act(&mut drawer, Action::Use(Tool::Adjust));
                drawer.document().unwrap();
                lock(&drawer.crew.shared().settings).adjust.hue = 90.0;
                let shown = on_screen(&mut drawer, &places);
                act(&mut drawer, Action::PutDown);
                let after = on_screen(&mut drawer, &places);
                let same = shown.iter().zip(&after).all(|(shown, after)| near(*shown, *after));
                assert!(same, "{blend:?} {opacity}: {shown:?} {after:?}");
                act(&mut drawer, Action::Undo);
            }
        }
        drawer.crew.stop();
    }

    /// Numbers that only look random and are the same every time, so that a failure comes back.
    struct Dice(u64);

    impl Dice {
        fn below(&mut self, count: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % count
        }

        fn one_of<T: Clone, const N: usize>(&mut self, all: [T; N]) -> T {
            all[self.below(N as u64) as usize].clone()
        }

        fn place(&mut self, size: [u32; 2]) -> [f64; 2] {
            size.map(|side| self.below(side.into()) as f64)
        }
    }

    /// One of the things that somebody does to a drawing.
    fn anything(drawer: &mut Headless, dice: &mut Dice) {
        let size = size(drawer);
        let layers = lock(&drawer.crew.shared().status).layers.clone();
        let id = layers[dice.below(layers.len() as u64) as usize].id;
        let new_size = [200 + dice.below(200) as u32, 150 + dice.below(150) as u32];
        let folder = dice.below(3) as u32;
        let edit = match dice.below(20) {
            0 if layers.len() < 5 => dice.one_of([Edit::NewLayer, Edit::CopyLayer]),
            1 => dice.one_of([Edit::DeleteLayer, Edit::MergeDown, Edit::Clear]),
            2 => Edit::MoveLayer(id, dice.below(layers.len() as u64) as usize),
            3 => Edit::Name(id, dice.below(3).to_string()),
            4 => dice.one_of([Edit::Show(id, false), Edit::Show(id, true)]),
            5 => dice.one_of([Edit::Lock(id, true), Edit::Lock(id, false)]),
            6 => Edit::Blend(id, dice.one_of(canvas::Blend::ALL)),
            7 => dice.one_of([Edit::SelectAll, Edit::SelectNothing, Edit::InvertSelection]),
            // A slider that is dragged.
            8 => {
                for _ in 0..3 {
                    let much = dice.below(5) as f32 / 4.0;
                    act(drawer, Action::Edit(Edit::Opacity(id, much)));
                }
                return;
            }
            9 => return act(drawer, Action::Activate(id)),
            10 => return act(drawer, Action::FillSelection),
            11 => return act(drawer, dice.one_of([Action::Undo, Action::Redo])),
            // A selection, a filled area or a line.
            12 | 13 => {
                let color = [0; 3].map(|_| dice.below(256) as u8);
                let erases = dice.below(4) == 0;
                lock(&drawer.crew.shared().settings).brush =
                    brush::Brush { erases, ..brush::Brush::ink(40.0, color) };
                let tools =
                    [Tool::Draw, Tool::Draw, Tool::Lasso, Tool::Box, Tool::Fill, Tool::Wand];
                act(drawer, Action::Use(dice.one_of(tools)));
                let places = [dice.place(size), dice.place(size), dice.place(size)];
                return drag(drawer, &places);
            }
            // Something is lifted, recolored or cut, and then done, dropped, undone or left.
            14 => {
                let tool = dice.one_of([Tool::Move, Tool::Adjust, Tool::Crop]);
                act(drawer, Action::Use(tool));
                drawer.document().unwrap();
                lock(&drawer.crew.shared().settings).adjust.hue = dice.below(360) as f32 - 180.0;
                let corner = [0.0; 2];
                let inward = [size[0] as f64 / 5.0, size[1] as f64 / 5.0];
                if tool == Tool::Crop {
                    drag(drawer, &[corner, inward]);
                } else {
                    let line = [dice.place(size), dice.place(size)];
                    drag(drawer, &line);
                }
                let ends = [Action::PutDown, Action::PutBack, Action::Undo, Action::Brush];
                return act(drawer, dice.one_of(ends));
            }
            // Another size, also while a picture arrives after it was asked for.
            15 => {
                act(drawer, Action::Resize);
                drawer.document().unwrap();
                if dice.below(2) == 0 {
                    arrive(drawer);
                    drawer.document().unwrap();
                }
                return act(drawer, Action::Answer(Answer::Resize(new_size)));
            }
            16 => return arrive(drawer),
            17 => dice.one_of([Edit::Clip(id, true), Edit::Clip(id, true), Edit::Clip(id, false)]),
            18 => dice.one_of([
                Edit::NewFolder(id),
                Edit::NewFolder(id),
                Edit::PutInFolder(id, 0),
                match lock(&drawer.crew.shared().status).folders.first() {
                    Some(folder) => Edit::PutInFolder(id, folder.id),
                    None => Edit::NewFolder(id),
                },
            ]),
            19 => dice.one_of([
                Edit::ShowFolder(folder, false),
                Edit::ShowFolder(folder, true),
                Edit::ShowFolder(folder, true),
                Edit::FolderOpacity(folder, 0.5),
                Edit::MoveFolder(folder, true),
                Edit::MoveFolder(folder, false),
                Edit::RemoveFolder(folder),
            ]),
            _ => return,
        };
        act(drawer, Action::Edit(edit));
    }

    /// A part of the drawing arrives as a picture that is added.
    fn arrive(drawer: &mut Headless) {
        let part = drawer.document().unwrap().0.cropped([0, 0, 90, 70]);
        drawer.crew.studio.hear(Message::Picture {
            path: "part.png".into(),
            result: Ok(Box::new(part)),
            place: true,
            middle: None,
        });
    }

    /// Looks at the drawing: a state has to be the same whenever it is there again.
    fn look(drawer: &mut Headless, states: &mut HashMap<u64, Document>) -> u64 {
        let (document, state) = drawer.document().unwrap();
        let first = states.entry(state).or_insert_with(|| document.clone());
        assert!(
            same(first, &document) && first.selection == document.selection,
            "state {state} came back different"
        );
        state
    }

    #[test]
    fn whatever_was_done_comes_back_exactly_with_undo_and_redo() {
        for seed in 1..=4_u64 {
            println!("seed {seed}");
            let mut drawer = start([300, 200]);
            let mut dice = Dice(seed * 0x9E37_79B9_7F4A_7C15);
            let mut states = HashMap::new();
            look(&mut drawer, &mut states);
            for _ in 0..80 {
                anything(&mut drawer, &mut dice);
                look(&mut drawer, &mut states);
            }
            // Puts down whatever is still lifted. Then to the newest state, back to the first
            // one, and forward again.
            act(&mut drawer, Action::Brush);
            let mut ends = Vec::new();
            for (step, forward) in
                [(Action::Redo, true), (Action::Undo, false), (Action::Redo, true)]
            {
                loop {
                    let state = look(&mut drawer, &mut states);
                    let status = lock(&drawer.crew.shared().status).clone();
                    if !(if forward { status.can_redo } else { status.can_undo }) {
                        ends.push(state);
                        break;
                    }
                    act(&mut drawer, step.clone());
                }
            }
            assert_eq!(ends[1], 0, "not back at the beginning");
            assert_eq!(ends[0], ends[2], "not forward again");
            drawer.crew.stop();
        }
    }

    #[test]
    fn whoever_draws_does_not_write_any_more() {
        let mut drawer = start([1000, 800]);
        let shared = Arc::clone(drawer.crew.shared());
        let button = |pos: [f32; 2], pressed| {
            let button = egui::PointerButton::Primary;
            let modifiers = egui::Modifiers::NONE;
            egui::Event::PointerButton { pos: pos.into(), button, pressed, modifiers }
        };
        let mut tell = |events| {
            let input = egui::RawInput { events, ..Default::default() };
            drawer.crew.shared().to_panels(panel_thread::PanelEvent::Input(Box::new(input)));
            after_panels(&mut drawer);
        };
        let typing = || lock(&shared.show).typing;
        let [left, top, right, bottom] = lock(&shared.show).region.map(|side| side as f32);
        // Down through the layers, until there is a field to write into.
        let mut place = [right + 70.0, top + 30.0];
        while !typing() {
            assert!(place[1] < bottom, "there is no field");
            place[1] += 6.0;
            tell(vec![egui::Event::PointerMoved(place.into()), button(place, true)]);
            tell(vec![button(place, false)]);
        }
        // A line is no click, and that is all that egui looks for.
        let (from, to) = ([left + 100.0, top + 100.0], [left + 300.0, top + 200.0]);
        tell(vec![egui::Event::PointerMoved(from.into()), button(from, true)]);
        assert!(!typing());
        tell(vec![egui::Event::PointerMoved(to.into())]);
        tell(vec![button(to, false)]);
        assert!(!typing());
        drawer.crew.stop();
    }

    #[test]
    fn a_new_size_puts_down_a_picture_that_arrived_while_it_was_asked() {
        let folder = Folder::new("late");
        let photo = folder.0.join("big.png");
        let colors: Vec<u8> = (0..600 * 400).flat_map(|_| BLUE).collect();
        write_png(&photo, [600, 400], &colors).unwrap();
        let mut drawer = start([1000, 800]);
        paint(&mut drawer, RED);
        drawer.line(&[[900.0, 700.0], [950.0, 750.0]], [5000.0; 2]);
        // A big picture takes a moment, and the size is asked before it is there.
        drawer.crew.studio.dropped(photo);
        let late = drawer.wait_for(|m| matches!(m, Message::Picture { .. })).unwrap();
        act(&mut drawer, Action::Resize);
        drawer.document().unwrap();
        drawer.crew.studio.hear(late);
        drawer.document().unwrap();
        assert_eq!(tool(&drawer), Tool::Move);
        assert!(matches!(question(&drawer), Some(Question::Resize(_))));
        act(&mut drawer, Action::Answer(Answer::Resize([300, 200])));
        assert_eq!(tool(&drawer), Tool::Draw);
        // Done, in case it were still in the hand.
        act(&mut drawer, Action::PutDown);
        let (document, _) = drawer.document().expect("the painter goes on");
        assert_eq!([document.width(), document.height()], [300, 200]);
        assert_eq!(document.layers.len(), 2);
        assert_eq!(on_paper(&document, [150.0, 100.0]), BLUE);
        drawer.crew.stop();
    }

    #[test]
    fn a_picture_is_added_whole_although_something_is_selected() {
        let folder = Folder::new("selected");
        let photo = folder.0.join("cat.png");
        let colors: Vec<u8> = (0..600 * 400).flat_map(|_| BLUE).collect();
        write_png(&photo, [600, 400], &colors).unwrap();
        let mut drawer = start([1000, 800]);
        let corners = vec![[400.0, 300.0], [500.0, 300.0], [500.0, 450.0], [400.0, 450.0]];
        act(&mut drawer, Action::Edit(Edit::Select { corners, join: canvas::Join::Replace }));
        drawer.crew.studio.dropped(photo);
        picture(&mut drawer);
        drawer.document().unwrap();
        let lifted = lock(&drawer.crew.shared().show).lifted.unwrap();
        assert_eq!(lifted.bounds, [200, 200, 800, 600]);
        // One step back, and what was selected is so again.
        act(&mut drawer, Action::PutBack);
        assert!(drawer.document().unwrap().0.selection.is_none());
        act(&mut drawer, Action::Undo);
        assert!(drawer.document().unwrap().0.selection.is_some());
        drawer.crew.stop();
    }

    /// Waits for a copy or a paste.
    fn clip(drawer: &mut Headless) {
        let news = |m: &Message| matches!(m, Message::Copied(_) | Message::Pasted(_));
        let news = drawer.wait_for(news).unwrap();
        drawer.crew.studio.hear(news);
    }

    fn select(drawer: &mut Headless, [left, top, right, bottom]: [f64; 4]) {
        let corners = vec![[left, top], [right, top], [right, bottom], [left, bottom]];
        act(drawer, Action::Edit(Edit::Select { corners, join: canvas::Join::Replace }));
    }

    fn note(drawer: &Headless) -> Option<String> {
        lock(&drawer.crew.shared().status).note.clone().map(|note| note.text)
    }

    #[test]
    fn a_copied_part_comes_back_to_its_place() {
        let mut drawer = start([1700, 1600]);
        scribble(&mut drawer, 9);
        select(&mut drawer, [300.0, 250.0, 1100.0, 1000.0]);
        // The paste does not wait until the copy is there.
        act(&mut drawer, Action::Copy);
        act(&mut drawer, Action::Paste);
        clip(&mut drawer);
        clip(&mut drawer);
        act(&mut drawer, Action::PutDown);
        let (document, _) = drawer.document().unwrap();
        assert_eq!((document.layers.len(), document.active), (2, 1));
        assert_eq!(document.layers[1].info.name, "Layer 2");
        for (x, y) in (0..1700).step_by(7).flat_map(|x| (0..1600).step_by(7).map(move |y| (x, y))) {
            let [old, new] = [0, 1].map(|layer| document.layers[layer].tiles.pixel(x, y));
            let inside = (300..1100).contains(&x) && (250..1000).contains(&y);
            assert_eq!(new, if inside { old } else { 0 }, "{x} {y}");
        }
        act(&mut drawer, Action::Undo);
        assert_eq!(drawer.document().unwrap().0.layers.len(), 1);
        drawer.crew.stop();
    }

    #[test]
    fn what_is_cut_out_is_gone_until_it_is_pasted() {
        let mut drawer = start([1700, 1600]);
        scribble(&mut drawer, 9);
        let (before, _) = drawer.document().unwrap();
        select(&mut drawer, [300.0, 250.0, 1100.0, 1000.0]);
        act(&mut drawer, Action::Cut);
        clip(&mut drawer);
        let (document, _) = drawer.document().unwrap();
        let in_it = |document: &Document| {
            let tiles = &document.layers[0].tiles;
            (300..1100).step_by(9).any(|x| (250..1000).any(|y| tiles.pixel(x, y) != 0))
        };
        assert!(in_it(&before) && !in_it(&document));
        act(&mut drawer, Action::Paste);
        clip(&mut drawer);
        act(&mut drawer, Action::PutDown);
        act(&mut drawer, Action::Edit(Edit::MergeDown));
        let (after, _) = drawer.document().unwrap();
        for index in 0..before.layers[0].tiles.len() {
            assert!(canvas::on_paper(&before, index)[..] == canvas::on_paper(&after, index)[..]);
        }
        drawer.crew.stop();
    }

    #[test]
    fn a_paste_into_another_drawing_goes_to_the_middle_of_what_is_seen() {
        let mut drawer = start([1700, 1600]);
        scribble(&mut drawer, 9);
        select(&mut drawer, [300.0, 250.0, 500.0, 450.0]);
        act(&mut drawer, Action::CopyAsSeen);
        clip(&mut drawer);
        act(&mut drawer, Action::New);
        act(&mut drawer, Action::Answer(Answer::DontSave));
        act(&mut drawer, Action::Answer(Answer::Create([3000, 2000])));
        let shared = Arc::clone(drawer.crew.shared());
        let window = lock(&shared.show).window();
        let view = View { middle: [2000.0, 700.0], zoom: 2.0, angle: 0.4, mirrored: false };
        lock(&shared.show).motion.jump(view, window);
        act(&mut drawer, Action::Paste);
        clip(&mut drawer);
        drawer.document().unwrap();
        let show = lock(&shared.show);
        let lifted = show.lifted.unwrap();
        // The paper came along, so it is just as big as what was selected.
        let [left, top, right, bottom] = lifted.bounds;
        assert_eq!([right - left, bottom - top], [200, 200]);
        let place = view.to_window(lifted.placement.middle, window);
        let [left, top, right, bottom] = show.region;
        let middle = [(left + right) / 2.0, (top + bottom) / 2.0];
        assert!(distance(place, middle) < 3.0, "{place:?} {middle:?}");
        drop(show);
        drawer.crew.stop();
    }

    #[test]
    fn nothing_can_be_copied_where_nothing_is_seen() {
        let mut drawer = start([1700, 1600]);
        act(&mut drawer, Action::Copy);
        clip(&mut drawer);
        assert_eq!(note(&drawer).as_deref(), Some("There is nothing to copy"));
        act(&mut drawer, Action::Paste);
        if cfg!(not(target_os = "macos")) {
            clip(&mut drawer);
        }
        assert_eq!(note(&drawer).as_deref(), Some("There is no picture to paste"));
        scribble(&mut drawer, 3);
        let id = drawer.document().unwrap().0.layers[0].info.id;
        act(&mut drawer, Action::Edit(Edit::Show(id, false)));
        let (before, state) = drawer.document().unwrap();
        act(&mut drawer, Action::Cut);
        clip(&mut drawer);
        assert_eq!(note(&drawer).as_deref(), Some("This layer is hidden"));
        let (after, same_state) = drawer.document().unwrap();
        assert!(same(&before, &after) && state == same_state);
        drawer.crew.stop();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn pictures_go_from_and_to_other_programs() {
        let mut drawer = start([1700, 1600]);
        paint(&mut drawer, RED);
        drawer.line(&[[400.0, 700.0], [1200.0, 700.0]], [5000.0; 2]);
        act(&mut drawer, Action::Copy);
        clip(&mut drawer);
        // Other programs get the same, just as big as it is.
        let Some(Found::Picture(png)) = drawer.crew.studio.clipboard.look() else {
            panic!("there should be a picture")
        };
        let picture = project::read_picture(&png).unwrap();
        let [width, height] = [picture.width(), picture.height()];
        assert!((900..940).contains(&width) && (110..130).contains(&height), "{width} {height}");
        let color = picture.layers[0].tiles.pixel(width as usize / 2, height as usize / 2);
        assert_eq!(pixel_parts(color), [RED[0], RED[1], RED[2], 255]);

        // Somebody copies something else in between.
        let folder = Folder::new("other-program");
        let file = folder.0.join("blue.png");
        let colors: Vec<u8> = (0..60 * 40).flat_map(|_| BLUE).collect();
        write_png(&file, [60, 40], &colors).unwrap();
        let other = std::fs::read(&file).unwrap();
        drawer.crew.studio.clipboard.put_other("public.png", &other);
        act(&mut drawer, Action::Paste);
        clip(&mut drawer);
        act(&mut drawer, Action::PutDown);
        let (document, _) = drawer.document().unwrap();
        assert_eq!(
            document.layers[1].tiles.pixel(850, 800),
            canvas::pixel([BLUE[0], BLUE[1], BLUE[2], 255])
        );
        assert_eq!(document.layers[1].tiles.filled().count(), 1);

        // A file that was copied in Finder has a name.
        let address = format!("file://{}", file.display());
        drawer.crew.studio.clipboard.put_other("public.file-url", address.as_bytes());
        act(&mut drawer, Action::Paste);
        self::picture(&mut drawer);
        assert_eq!(drawer.document().unwrap().0.layers[2].info.name, "blue");

        // Whatever is no picture changes nothing.
        act(&mut drawer, Action::PutDown);
        let (_, state) = drawer.document().unwrap();
        drawer.crew.studio.clipboard.put_other("public.utf8-plain-text", b"a text");
        act(&mut drawer, Action::Paste);
        assert_eq!(note(&drawer).as_deref(), Some("There is no picture to paste"));
        drawer.crew.studio.clipboard.put_other("public.png", &other[..other.len() / 2]);
        act(&mut drawer, Action::Paste);
        clip(&mut drawer);
        assert!(matches!(question(&drawer), Some(Question::Problem(_))));
        assert_eq!(drawer.document().unwrap().1, state);
        drawer.crew.stop();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_copy_arrives_although_drawer_is_closed_at_once() {
        let mut drawer = start([1700, 1600]);
        paint(&mut drawer, RED);
        drawer.line(&[[400.0, 700.0], [1200.0, 700.0]], [5000.0; 2]);
        let others = drawer.crew.studio.clipboard.of_others();
        act(&mut drawer, Action::Copy);
        drawer.crew.stop();
        let Some(Found::Picture(png)) = others.look() else { panic!("there should be a picture") };
        assert!((900..940).contains(&project::read_picture(&png).unwrap().width()));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_pasted_file_lands_in_what_is_seen() {
        let mut drawer = start([1700, 1600]);
        let folder = Folder::new("paste-file");
        let file = folder.0.join("blue.png");
        let colors: Vec<u8> = (0..60 * 40).flat_map(|_| BLUE).collect();
        write_png(&file, [60, 40], &colors).unwrap();
        // Close to the top left corner, so the middle of the drawing is far out of view.
        let seen = {
            let mut show = lock(&drawer.crew.shared().show);
            let (window, [left, top, right, bottom]) = (show.window(), show.region);
            let middle = [(left + right) / 2.0, (top + bottom) / 2.0];
            let view = View { middle: [200.0, 150.0], zoom: 4.0, ..show.motion.view() };
            show.motion.jump(view, window);
            show.fitted = false;
            view.to_canvas(middle, window)
        };
        let address = format!("file://{}", file.display());
        drawer.crew.studio.clipboard.put_other("public.file-url", address.as_bytes());
        act(&mut drawer, Action::Paste);
        picture(&mut drawer);
        act(&mut drawer, Action::PutDown);
        assert_eq!(on_paper(&drawer.document().unwrap().0, seen), BLUE);
        drawer.crew.stop();
    }

    #[test]
    fn a_picture_can_be_exported() {
        let folder = Folder::new("export");
        let mut drawer = start([300, 200]);
        paint(&mut drawer, RED);
        drawer.line(&[[100.0, 100.0], [200.0, 100.0]], [5000.0; 2]);
        act(&mut drawer, Action::ExportAgain);
        assert_eq!(question(&drawer), Some(Question::Export));
        act(&mut drawer, Action::Answer(Answer::Export(ExportAs::SeeThrough)));
        let (name, how) = ("Drawing".to_owned(), ExportAs::SeeThrough);
        assert_eq!(drawer.crew.studio.wish(), Some(Wish::AskWhereToExport { name, how }));
        drawer.crew.studio.hear(Message::ExportTo(Some(folder.0.join("cat"))));
        let file = folder.0.join("cat.png");
        let look = |drawer: &mut Headless| {
            let done = drawer.wait_for(|m| matches!(m, Message::Exported { .. })).unwrap();
            assert!(matches!(done, Message::Exported { result: Ok(()), .. }));
            drawer.crew.studio.hear(done);
            let read = std::io::BufReader::new(std::fs::File::open(&file).unwrap());
            let mut read = png::Decoder::new(read).read_info().unwrap();
            let mut pixels = vec![0; read.output_buffer_size().unwrap()];
            let info = read.next_frame(&mut pixels).unwrap();
            assert_eq!((info.width, info.height), (300, 200));
            assert_eq!(info.color_type, png::ColorType::Rgba);
            pixels
        };
        let pixels = look(&mut drawer);
        assert_eq!(pixels[..4], [0; 4]);
        let middle = (100 * 300 + 150) * 4;
        assert_eq!(pixels[middle..middle + 4], [200, 30, 40, 255]);
        // Once more, without any question.
        act(&mut drawer, Action::Undo);
        act(&mut drawer, Action::ExportAgain);
        assert_eq!((question(&drawer), drawer.crew.studio.wish()), (None, None));
        assert!(look(&mut drawer).iter().all(|&byte| byte == 0));
        // It is no save.
        drawer.line(&[[100.0, 100.0], [200.0, 100.0]], [5000.0; 2]);
        drawer.document().unwrap();
        assert!(drawer.crew.studio.is_unsaved());

        // As a small one, and then that is repeated.
        act(&mut drawer, Action::Export);
        act(&mut drawer, Action::Answer(Answer::Export(ExportAs::Small)));
        let (name, how) = ("Drawing".to_owned(), ExportAs::Small);
        assert_eq!(drawer.crew.studio.wish(), Some(Wish::AskWhereToExport { name, how }));
        drawer.crew.studio.hear(Message::ExportTo(Some(folder.0.join("cat"))));
        for line in [true, false] {
            let done = drawer.wait_for(|m| matches!(m, Message::Exported { .. })).unwrap();
            assert!(matches!(done, Message::Exported { result: Ok(()), .. }));
            drawer.crew.studio.hear(done);
            let small = project::open_picture(&folder.0.join("cat.jpg")).unwrap();
            let [r, g, b] = on_paper(&small, [150.0, 100.0]);
            assert!(if line { r > 190 && g < 40 && b < 50 } else { [r, g, b] == [255; 3] });
            act(&mut drawer, Action::Undo);
            act(&mut drawer, Action::ExportAgain);
        }
        drawer.crew.stop();
    }

    /// How wide the line is in this column of the drawing.
    fn width_at(document: &Document, x: usize) -> usize {
        let tiles = &document.layers[0].tiles;
        (0..document.height() as usize).filter(|&y| pixel_parts(tiles.pixel(x, y))[3] > 127).count()
    }

    /// A line with a pen, from the left to the right. `pressure` gets the part of the way.
    fn pen_line(drawer: &mut Headless, y: f64, eraser: bool, pressure: impl Fn(f64) -> f32) {
        let place = |t: f64| {
            let show = lock(&drawer.crew.shared().show);
            show.motion.view().to_window([200.0 + 1200.0 * t, y], show.window())
        };
        let places: Vec<_> =
            (0..=100).map(|i| f64::from(i) / 100.0).map(|t| (t, place(t))).collect();
        let studio = &mut drawer.crew.studio;
        let near = |pressure| Pen { pressure, tilt: [0.0; 2], eraser };
        assert_eq!(studio.pen(places[0].1, near(0.0), false, Instant::now()), None);
        for (i, &(t, place)) in places.iter().enumerate() {
            let changed = studio.pen(place, near(pressure(t)), true, Instant::now());
            assert_eq!(changed, (i == 0).then_some(true));
            // What Windows makes of the pen for the mouse must not disturb it.
            studio.mouse(Some([5.0, 5.0]), Instant::now());
            studio.mouse(None, Instant::now());
        }
        let end = places[places.len() - 1].1;
        assert_eq!(studio.pen(end, near(0.0), false, Instant::now()), Some(false));
        assert!(!studio.pen_gone(Instant::now()));
    }

    #[test]
    fn a_pen_draws_with_pressure() {
        let mut drawer = start([1700, 1600]);
        lock(&drawer.crew.shared().settings).brush = brush::Brush::ink(100.0, [0; 3]);
        // For the mouse. The pen knows better.
        lock(&drawer.crew.shared().settings).speed_pressure = true;
        pen_line(&mut drawer, 800.0, false, |t| t as f32);
        let (document, _) = drawer.document().unwrap();
        let widths = [300, 800, 1300].map(|x| width_at(&document, x));
        for (width, wanted) in widths.into_iter().zip([13, 52, 92]) {
            assert!(width.abs_diff(wanted) <= 3, "{widths:?}");
        }

        // A light hand gets wider lines with the same pressure.
        act(&mut drawer, Action::Undo);
        lock(&drawer.crew.shared().settings).firmness = -1.0;
        pen_line(&mut drawer, 800.0, false, |_| 0.25);
        let (document, _) = drawer.document().unwrap();
        assert!(width_at(&document, 800) > 55);

        // The other end of the pen erases, and afterwards everything is as it was.
        let before = lock(&drawer.crew.shared().settings).brush;
        lock(&drawer.crew.shared().settings).firmness = 0.0;
        pen_line(&mut drawer, 800.0, true, |_| 1.0);
        assert_eq!(lock(&drawer.crew.shared().settings).brush, before);
        let (document, _) = drawer.document().unwrap();
        assert!((30..45).contains(&(60usize.saturating_sub(width_at(&document, 800)))));
        drawer.crew.stop();
    }

    #[test]
    fn a_pen_that_goes_away_ends_its_line() {
        let mut drawer = start([1700, 1600]);
        let pen = Pen { pressure: 1.0, tilt: [0.0; 2], eraser: false };
        let studio = &mut drawer.crew.studio;
        studio.pen([500.0, 300.0], pen, true, Instant::now());
        studio.pen([600.0, 400.0], pen, true, Instant::now());
        assert!(studio.is_busy());
        assert!(studio.pen_gone(Instant::now()));
        assert!(!studio.is_busy());
        let (document, state) = drawer.document().unwrap();
        assert!(state > 0 && document.layers[0].tiles.filled().count() > 0);
        drawer.crew.stop();
    }

    #[test]
    fn colors_can_be_picked() {
        let mut drawer = start([1700, 1600]);
        let color = |drawer: &Headless| lock(&drawer.crew.shared().settings).brush.color;
        let place = |drawer: &Headless, place| {
            let show = lock(&drawer.crew.shared().show);
            show.motion.view().to_window(place, show.window())
        };
        lock(&drawer.crew.shared().settings).brush = brush::Brush::ink(80.0, [200, 30, 90]);
        drawer.line(&[[300.0, 500.0], [1200.0, 500.0]], [3000.0; 2]);
        lock(&drawer.crew.shared().settings).brush.color = [0; 3];
        let (before, state) = drawer.document().unwrap();

        // Once, with the key. It draws nothing, and the eraser is over.
        act(&mut drawer, Action::Eraser);
        act(&mut drawer, Action::Pick);
        let on_line = place(&drawer, [700.0, 500.0]);
        drawer.hand(Hand::Move(on_line));
        drawer.hand(Hand::Down);
        drawer.hand(Hand::Up);
        assert!(same(&before, &drawer.document().unwrap().0));
        assert_eq!(color(&drawer), [200, 30, 90]);
        let settings = *lock(&drawer.crew.shared().settings);
        assert!(!settings.picking && !settings.brush.erases);

        // With Alt, also while moving. Beside the drawing nothing changes.
        drawer.crew.studio.held.alt = true;
        drawer.hand(Hand::Down);
        let on_paper = place(&drawer, [700.0, 900.0]);
        drawer.hand(Hand::Move(on_paper));
        let beside = place(&drawer, [-20.0, 900.0]);
        drawer.hand(Hand::Move(beside));
        drawer.hand(Hand::Up);
        assert_eq!(drawer.document().unwrap().1, state);
        assert_eq!(color(&drawer), [255; 3]);
        drawer.crew.stop();
    }

    #[test]
    fn filling_the_selection_counts_for_the_last_colors() {
        let mut drawer = start(SIZE);
        lock(&drawer.crew.shared().settings).brush.color = BLUE;
        act(&mut drawer, Action::FillSelection);
        let recent = lock(&drawer.crew.shared().settings).recent;
        assert_eq!(recent[..2], [Some(BLUE), None]);
        drawer.crew.stop();
    }

    #[test]
    fn settings_stay_for_the_next_start() {
        let folder = Folder::new("remember");
        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        {
            let mut settings = lock(&drawer.crew.shared().settings);
            settings.frame_rate = render::FrameRate::Fixed(180);
            settings.firmness = 0.5;
        }
        // The colors that were painted with, but not the one of an eraser.
        paint(&mut drawer, RED);
        drawer.line(&[[300.0, 300.0], [600.0, 300.0]], [5000.0; 2]);
        lock(&drawer.crew.shared().settings).brush.color = BLUE;
        act(&mut drawer, Action::Eraser);
        drawer.line(&[[300.0, 300.0], [600.0, 300.0]], [5000.0; 2]);
        let recent = |drawer: &Headless| lock(&drawer.crew.shared().settings).recent;
        assert_eq!(recent(&drawer)[..2], [Some(RED), None]);
        act(&mut drawer, Action::Use(Tool::Fill));
        drag(&mut drawer, &[[900.0, 900.0]]);
        assert_eq!(recent(&drawer)[..3], [Some(BLUE), Some(RED), None]);
        act(&mut drawer, Action::ColorBefore);
        assert_eq!(lock(&drawer.crew.shared().settings).brush.color, RED);
        drawer.crew.stop();
        let drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        let settings = *lock(&drawer.crew.shared().settings);
        assert_eq!(settings.frame_rate, render::FrameRate::Fixed(180));
        assert_eq!(settings.firmness, 0.5);
        assert_eq!(settings.recent[..3], [Some(BLUE), Some(RED), None]);
        drawer.crew.stop();
    }

    #[test]
    fn any_picture_becomes_a_brush() {
        let folder = Folder::new("stamp");
        let file = folder.0.join("Big leaf.png");
        // An L, in a corner of a white picture: only its foot goes to the right.
        let shape = |x: usize, y: usize| {
            (40..80).contains(&x) && (40..240).contains(&y)
                || (40..240).contains(&x) && (200..240).contains(&y)
        };
        let color = |i: usize| [if shape(i % 600, i / 600) { 10 } else { 255 }; 3];
        let colors: Vec<u8> = (0..600 * 400).flat_map(color).collect();
        write_png(&file, [600, 400], &colors).unwrap();
        let plain = folder.0.join("plain.png");
        write_png(&plain, [600, 400], &vec![77; 600 * 400 * 3]).unwrap();

        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        lock(&drawer.crew.shared().settings).brush.color = BLUE;
        let ask = |drawer: &mut Headless, file: Option<PathBuf>| {
            act(drawer, Action::BrushFromPicture);
            assert_eq!(drawer.crew.studio.wish(), Some(Wish::AskForTip));
            let some = file.is_some();
            drawer.crew.studio.hear(Message::TipFrom(file));
            if some {
                let read = drawer.wait_for(|m| matches!(m, Message::TipRead { .. })).unwrap();
                drawer.crew.studio.hear(read);
            }
        };
        let names = |drawer: &Headless| {
            let shelf = lock(&drawer.crew.shared().shelf);
            shelf.iter().map(|brush| brush.name.clone()).collect::<Vec<_>>()
        };
        // Whoever doesn't want to any more, or has a picture without a shape, gets no brush.
        ask(&mut drawer, None);
        assert_eq!(question(&drawer), None);
        for wrong in [plain, folder.0.join("nothing.png")] {
            ask(&mut drawer, Some(wrong));
            assert!(matches!(question(&drawer), Some(Question::Problem(_))));
            act(&mut drawer, Action::Answer(Answer::Cancel));
        }
        assert_eq!(names(&drawer), [""; 0]);

        ask(&mut drawer, Some(file.clone()));
        assert_eq!(names(&drawer), ["Big leaf"]);
        let settings = *lock(&drawer.crew.shared().settings);
        assert!(settings.maker && settings.brush.kind == brush::Kind::Own);
        assert_eq!(settings.brush.color, BLUE);
        // One click is one picture, the right way round and in the color of the brush.
        lock(&drawer.crew.shared().settings).brush.size = 200.0;
        let start = to_window(&drawer, [1000.0, 1000.0]);
        drawer.hand(Hand::Move(start));
        drawer.hand(Hand::Down);
        drawer.hand(Hand::Up);
        let (document, _) = drawer.document().unwrap();
        let there = |x: i32, y: i32| {
            let tiles = &document.layers[0].tiles;
            pixel_parts(tiles.pixel((1000 + x) as usize, (1000 + y) as usize))
        };
        let [r, g, b] = BLUE;
        for (x, y) in [(-80, -80), (-80, 0), (-80, 80), (0, 80), (80, 80)] {
            assert_eq!(there(x, y), [r, g, b, 255], "{x} {y}");
        }
        for (x, y) in [(80, -80), (0, 0), (80, 0), (120, 80), (-80, 110)] {
            assert_eq!(there(x, y)[3], 0, "{x} {y}");
        }
        drawer.crew.stop();
        // It needs the picture no more.
        std::fs::remove_file(file).unwrap();
        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        act(&mut drawer, Action::Choose(brush::Kind::Own));
        let again = lock(&drawer.crew.shared().settings).brush.recipe;
        assert_eq!(again, settings.brush.recipe);
        drawer.crew.stop();
    }

    #[test]
    fn keys_that_were_changed_stay_for_the_next_start() {
        use winit::keyboard::{Key, ModifiersState, NamedKey};
        let folder = Folder::new("keys");
        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        let none = ModifiersState::empty();
        let letter = |letter: &str| Key::Character(letter.into());
        let lock_layer = crate::shortcuts::all()
            .position(|shortcut| shortcut.action == Action::LockLayer)
            .unwrap();
        // Usually every key is for the drawing.
        assert!(!drawer.crew.studio.takes_key(&letter("q"), none, false));
        act(&mut drawer, Action::Shortcuts);
        assert_eq!(question(&drawer), Some(Question::Shortcuts));
        assert!(!drawer.crew.studio.takes_key(&letter("q"), none, false));
        act(&mut drawer, Action::WaitForKey(Some(lock_layer)));
        assert!(drawer.crew.studio.takes_key(&letter("q"), none, false));
        // It is still held, and that is not meant for anything else.
        assert!(drawer.crew.studio.takes_key(&letter("q"), none, true));
        assert!(!drawer.crew.studio.takes_key(&Key::Named(NamedKey::Escape), none, false));
        act(&mut drawer, Action::WaitForKey(Some(0)));
        act(&mut drawer, Action::Answer(Answer::Cancel));
        assert_eq!(question(&drawer), None);
        assert!(!drawer.crew.studio.takes_key(&letter("w"), none, false));
        drawer.crew.stop();

        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        let press = |drawer: &mut Headless| {
            let action = lock(&drawer.crew.shared().keys).action(&letter("q"), None, none);
            assert_eq!(action, Some(Action::LockLayer));
            act(drawer, Action::LockLayer);
            drawer.document().unwrap().0.layers[0].info.locked
        };
        assert_eq!([press(&mut drawer), press(&mut drawer)], [true, false]);
        drawer.crew.stop();
    }

    #[test]
    fn own_brushes_stay_for_the_next_start() {
        let folder = Folder::new("own-brushes");
        let settings = |drawer: &Headless| *lock(&drawer.crew.shared().settings);
        let names = |drawer: &Headless| {
            let shelf = lock(&drawer.crew.shared().shelf);
            shelf.iter().map(|brush| brush.name.clone()).collect::<Vec<_>>()
        };
        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        // Nothing to choose yet: the panel opens, and the brush stays.
        act(&mut drawer, Action::Choose(brush::Kind::Own));
        assert!(settings(&drawer).maker && settings(&drawer).brush.kind == brush::Kind::Ink);
        act(&mut drawer, Action::NewBrush);
        let first = settings(&drawer).own;
        act(&mut drawer, Action::NameBrush(first, "Flat".into()));
        {
            let mut settings = lock(&drawer.crew.shared().settings);
            settings.brush.recipe.height = 0.25;
            settings.brush.recipe.hardness = 1.0;
            settings.brush.recipe.thinner = 0.0;
            settings.brush.size = 80.0;
        }
        act(&mut drawer, Action::CopyBrush);
        let second = settings(&drawer).own;
        lock(&drawer.crew.shared().settings).brush.recipe.height = 1.0;
        act(&mut drawer, Action::ChooseOwn(first));
        assert_eq!(settings(&drawer).brush.recipe.height, 0.25);
        // A copy lies beside its brush.
        act(&mut drawer, Action::PutBrush(first, "Pens".into()));
        act(&mut drawer, Action::CopyBrush);
        let third = settings(&drawer).own;
        act(&mut drawer, Action::ChooseOwn(first));
        act(&mut drawer, Action::PutBrush(second, "Wide".into()));
        act(&mut drawer, Action::RenameFolder("Pens".into(), "wide".into()));
        assert_eq!(note(&drawer).unwrap(), "There is a folder with this name already");
        act(&mut drawer, Action::RenameFolder("Pens".into(), "Nibs".into()));

        // It draws as flat as it says, and the file knows which brush it was.
        let line = [[300.0, 500.0], [1200.0, 500.0]];
        drawer.line(&line, [3000.0; 2]);
        assert!(width_at(&drawer.document().unwrap().0, 700).abs_diff(20) <= 1);
        let path = folder.0.join("flat.drawer");
        drawer.save(&path).unwrap();
        act(&mut drawer, Action::Choose(brush::Kind::Ink));
        drawer.crew.stop();

        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        let folder_of = |drawer: &Headless, id| {
            let shelf = lock(&drawer.crew.shared().shelf);
            shelf.iter().find(|brush| brush.id == id).unwrap().folder.clone()
        };
        let folders = [first, second, third].map(|id| folder_of(&drawer, id));
        assert_eq!(folders, ["Nibs", "Wide", "Nibs"]);
        act(&mut drawer, Action::DeleteBrush(third));
        assert_eq!(names(&drawer), ["Flat", "Flat copy"]);
        act(&mut drawer, Action::Choose(brush::Kind::Own));
        let brush = settings(&drawer).brush;
        assert_eq!((brush.recipe.height, brush.size), (0.25, 80.0));
        act(&mut drawer, Action::ChooseOwn(second));
        assert_eq!(settings(&drawer).brush.recipe.height, 1.0);
        drawer.crew.studio.open_this(path.clone());
        let opened = drawer.wait_for(|message| matches!(message, Message::Opened { .. })).unwrap();
        drawer.crew.studio.hear(opened);
        assert_eq!((settings(&drawer).own, settings(&drawer).brush.recipe.height), (first, 0.25));

        act(&mut drawer, Action::DeleteBrush(first));
        assert_eq!(settings(&drawer).brush.kind, brush::Kind::Ink);
        drawer.crew.stop();
        // Without the brush the drawing opens all the same.
        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        assert_eq!(names(&drawer), ["Flat copy"]);
        drawer.crew.studio.open_this(path);
        let opened = drawer.wait_for(|message| matches!(message, Message::Opened { .. })).unwrap();
        drawer.crew.studio.hear(opened);
        assert_eq!(settings(&drawer).brush.kind, brush::Kind::Ink);
        drawer.crew.stop();
    }

    #[test]
    fn it_rests_when_nothing_happens() {
        let mut drawer = start([1700, 1600]);
        scribble(&mut drawer, 1);
        act(&mut drawer, Action::ZoomIn);
        drawer.settle().unwrap();
        // The panels show the number of frames until the last one.
        std::thread::sleep(Duration::from_millis(1500));
        let picture = Arc::clone(&lock(&drawer.crew.shared().panels).picture);
        std::thread::sleep(Duration::from_millis(500));
        // Nobody made new panels, so nothing woke the display either.
        assert!(Arc::ptr_eq(&picture, &lock(&drawer.crew.shared().panels).picture));
        assert!(lock(&drawer.crew.shared().status).stats.is_none());
        drawer.crew.stop();
    }

    /// White from the paper must not shine through at the edges of a full drawing.
    #[test]
    fn edges_are_clean() {
        for (steps, turn) in [(0.0, 0.0), (-2.0, 0.0), (0.0, 1.0), (-7.0, 0.5), (4.0, 0.3)] {
            let mut drawer = start([1101, 803]);
            lock(&drawer.crew.shared().settings).brush = brush::Brush::ink(1000.0, [250, 200, 20]);
            drawer.line(&[[0.0, 400.0], [1101.0, 400.0]], [20_000.0; 2]);
            drawer.hand(Hand::Move([430.0, 330.0]));
            drawer.crew.studio.held.shift = true;
            drawer.crew.studio.wheel(turn, Instant::now());
            drawer.crew.studio.held.shift = false;
            drawer.crew.studio.wheel(steps, Instant::now());
            after_panels(&mut drawer);
            drawer.settle().unwrap();
            let [left, top, right, bottom] =
                lock(&drawer.crew.shared().show).region.map(|side| side as usize);
            drawer.crew.studio.mouse(None, drawer.time); // And with it the ring.
            let colors = drawer.crew.stop().unwrap().look().unwrap();
            let rows = colors.as_chunks::<3>().0.as_chunks::<{ SIZE[0] as usize }>().0;
            for (y, row) in rows.iter().enumerate().skip(top + 1).take(bottom - top - 2) {
                for (x, pixel) in row.iter().enumerate().take(right).skip(left) {
                    assert!(pixel[2] <= 45, "{pixel:?} at {x}, {y}, {steps} steps, turned {turn}");
                }
            }
        }
    }

    #[test]
    fn the_picture_shows_the_whole_drawing() {
        let mut drawer = start([1700, 1600]);
        lock(&drawer.crew.shared().settings).brush = brush::Brush::ink(1000.0, [250, 200, 20]);
        // Every tile, much more than one frame takes.
        for y in [200.0, 800.0, 1400.0] {
            drawer.line(&[[0.0, y], [1700.0, y]], [30_000.0; 2]);
        }
        drawer.hand(Hand::Move([1.0, 1.0]));
        after_panels(&mut drawer);
        drawer.settle().unwrap();
        let show = |drawer: &Headless| {
            let show = lock(&drawer.crew.shared().show);
            let view = show.motion.view();
            [[20.0, 20.0], [1680.0, 20.0], [850.0, 800.0], [20.0, 1580.0], [1680.0, 1580.0]]
                .map(|place| view.to_window(place, show.window()))
        };
        let places = show(&drawer);
        let screen = drawer.crew.stop().unwrap();
        let colors = screen.look().unwrap();
        for [x, y] in places {
            let at = (y as usize * SIZE[0] as usize + x as usize) * 3;
            assert_eq!(colors[at..at + 3], [250, 200, 20], "{x}, {y}");
        }
    }

    // Two fingers on the trackpad of a Mac.

    fn view(drawer: &Headless) -> View {
        lock(&drawer.crew.shared().show).motion.view()
    }

    fn fitted(drawer: &Headless) -> bool {
        lock(&drawer.crew.shared().show).fitted
    }

    /// Whether the whole drawing fills the space between the panels, as at the start.
    fn shows_all(drawer: &Headless) -> bool {
        let show = lock(&drawer.crew.shared().show);
        show.motion.view() == crate::motion::fit(show.size, show.region, show.window(), false)
    }

    /// Waits until the panels have seen all that was done. Their size can change with it, and
    /// then a drawing that fills the window moves to fit between them.
    fn after_panels(drawer: &mut Headless) {
        drawer.document().unwrap();
        // The first answer could be from a look that had begun before.
        for _ in 0..2 {
            drawer.crew.shared().refresh_panels();
            let news = drawer.wait_for(|message| matches!(message, Message::Panels { .. }));
            drawer.crew.studio.hear(news.unwrap());
        }
    }

    #[test]
    fn without_the_bars_the_drawing_has_the_whole_window() {
        let mut drawer = start([1700, 1600]);
        after_panels(&mut drawer);
        let shared = Arc::clone(drawer.crew.shared());
        let seen = || {
            let show = lock(&shared.show);
            (show.region, show.motion.view())
        };
        let before = seen();
        // Under the bar at the top nobody can draw.
        let place = [600.0, 12.0];
        assert!(!lock(&shared.show).over_canvas(place));
        act(&mut drawer, Action::Alone);
        after_panels(&mut drawer);
        assert_eq!(seen().0, [0.0, 0.0, f64::from(SIZE[0]), f64::from(SIZE[1])]);
        assert!(seen().1.zoom > before.1.zoom && fitted(&drawer) && shows_all(&drawer));
        let note = lock(&shared.status).note.clone().unwrap().text;
        assert!(note.contains("Tab"), "{note}");
        // What was near is seen as before, only more of it.
        act(&mut drawer, Action::FullSize);
        drawer.settle().unwrap();
        after_panels(&mut drawer);
        let near = seen().1;
        for alone in [false, true] {
            act(&mut drawer, Action::Alone);
            after_panels(&mut drawer);
            assert_eq!((seen().1, lock(&shared.settings).alone), (near, alone));
        }
        assert!(lock(&shared.show).over_canvas(place));
        paint(&mut drawer, RED);
        drawer.hand(Hand::Move(place));
        drawer.hand(Hand::Down);
        // Not while a line is drawn.
        act(&mut drawer, Action::Alone);
        assert!(lock(&shared.settings).alone);
        drawer.hand(Hand::Up);
        let window = lock(&shared.show).window();
        let there = near.to_canvas(place, window);
        assert_eq!(on_paper(&drawer.document().unwrap().0, there), RED);
        act(&mut drawer, Action::Fit);
        act(&mut drawer, Action::Alone);
        drawer.settle().unwrap();
        after_panels(&mut drawer);
        assert_eq!(seen(), before);
        drawer.crew.stop();
    }

    #[test]
    fn the_brush_maker_is_seen_although_the_bars_were_gone() {
        let mut drawer = start([1700, 1600]);
        act(&mut drawer, Action::Alone);
        act(&mut drawer, Action::Choose(brush::Kind::Own));
        let settings = *lock(&drawer.crew.shared().settings);
        assert!(settings.maker && !settings.alone);
        drawer.crew.stop();
    }

    /// A drawing with the pointer at this place, and the panels at their sizes.
    fn pointing(window: [f64; 2]) -> Headless {
        let mut drawer = start([1700, 1600]);
        drawer.hand(Hand::Move(window));
        after_panels(&mut drawer);
        drawer
    }

    /// The place of the drawing that is at this place of the window.
    fn under(drawer: &Headless, window: [f64; 2]) -> [f64; 2] {
        view(drawer).to_canvas(window, SIZE.map(f64::from))
    }

    /// Where the window shows this place of the drawing.
    fn seen(drawer: &Headless, place: [f64; 2]) -> [f64; 2] {
        view(drawer).to_window(place, SIZE.map(f64::from))
    }

    fn swipe(drawer: &mut Headless, by: [f64; 2], phase: TouchPhase) {
        drawer.crew.studio.swipe(by, phase, false, false, drawer.time);
    }

    /// What the system goes on with after the fingers are gone.
    fn going_on(drawer: &mut Headless, by: [f64; 2], phase: TouchPhase) {
        drawer.crew.studio.swipe(by, phase, true, false, drawer.time);
    }

    /// Fingers that turn by these degrees, one report after the other, and lift.
    fn turn(drawer: &mut Headless, degrees: &[f64]) {
        for (i, &degrees) in degrees.iter().enumerate() {
            let phase = if i == 0 { TouchPhase::Started } else { TouchPhase::Moved };
            drawer.crew.studio.rotate(degrees, phase, drawer.time);
        }
        drawer.crew.studio.rotate(0.0, TouchPhase::Ended, drawer.time);
        drawer.settle().unwrap();
    }

    /// Everything that fingers can do with a trackpad.
    fn all_gestures(drawer: &mut Headless) {
        for (command, shift) in [(false, false), (true, false), (false, true)] {
            drawer.crew.studio.held.shift = shift;
            for phase in [TouchPhase::Started, TouchPhase::Moved, TouchPhase::Ended] {
                drawer.crew.studio.swipe([9.0, 30.0], phase, false, command, drawer.time);
            }
            drawer.crew.studio.held.shift = false;
            going_on(drawer, [9.0, 30.0], TouchPhase::Started);
            going_on(drawer, [9.0, 30.0], TouchPhase::Ended);
        }
        for phase in [TouchPhase::Started, TouchPhase::Moved, TouchPhase::Ended] {
            drawer.crew.studio.pinch(0.25, phase);
            drawer.crew.studio.rotate(20.0, phase, drawer.time);
        }
        drawer.crew.studio.double_tap(drawer.time);
    }

    #[test]
    fn two_fingers_move_the_drawing_exactly_as_far_as_they_go() {
        let window = [600.0, 400.0];
        let mut drawer = pointing(window);
        let (before, place) = (view(&drawer), under(&drawer, window));
        // Fingers that only rest change nothing.
        swipe(&mut drawer, [0.0; 2], TouchPhase::Started);
        assert!(fitted(&drawer));
        swipe(&mut drawer, [40.0, -25.0], TouchPhase::Moved);
        swipe(&mut drawer, [10.0, 5.0], TouchPhase::Ended);
        assert!(distance(seen(&drawer, place), [650.0, 380.0]) < 1e-6);
        // At once, without gliding on by itself.
        assert!(!lock(&drawer.crew.shared().show).motion.is_moving());
        going_on(&mut drawer, [7.0, 3.0], TouchPhase::Started);
        going_on(&mut drawer, [1.0, 1.0], TouchPhase::Moved);
        going_on(&mut drawer, [0.0; 2], TouchPhase::Ended);
        assert!(distance(seen(&drawer, place), [658.0, 384.0]) < 1e-6);
        assert_eq!((view(&drawer).zoom, view(&drawer).angle), (before.zoom, 0.0));
        assert!(!fitted(&drawer));
        assert_eq!(drawer.document().unwrap().1, 0);
        drawer.crew.stop();
    }

    #[test]
    fn two_fingers_with_cmd_zoom_and_with_shift_turn_at_the_pointer() {
        let window = [700.0, 300.0];
        let mut drawer = pointing(window);
        let (before, place) = (view(&drawer), under(&drawer, window));
        // As far as one step of the wheel away from the user: bigger.
        drawer.crew.studio.swipe([0.0, 50.0], TouchPhase::Started, false, true, drawer.time);
        assert!((view(&drawer).zoom / before.zoom - 1.2).abs() < 1e-9);
        drawer.crew.studio.swipe([0.0; 2], TouchPhase::Ended, false, true, drawer.time);
        // The system goes on with zooming, even after `Cmd` is let go.
        going_on(&mut drawer, [0.0, 50.0], TouchPhase::Started);
        assert!((view(&drawer).zoom / before.zoom - 1.44).abs() < 1e-9);
        assert_eq!(view(&drawer).angle, 0.0);
        assert!(distance(seen(&drawer, place), window) < 1e-6);
        // With `Shift` they turn, as the wheel does, also if the system says "sideways".
        drawer.crew.studio.held.shift = true;
        for by in [[0.0, 50.0], [50.0, 0.0]] {
            let angle = view(&drawer).angle;
            swipe(&mut drawer, by, TouchPhase::Started);
            swipe(&mut drawer, [0.0; 2], TouchPhase::Ended);
            assert!((view(&drawer).angle - angle + std::f64::consts::PI / 12.0).abs() < 1e-9);
        }
        assert!(distance(seen(&drawer, place), window) < 1e-6);
        assert!((view(&drawer).zoom / before.zoom - 1.44).abs() < 1e-9);
        let angle = view(&drawer).angle;
        drawer.crew.studio.wheel(1.0, Instant::now());
        drawer.settle().unwrap();
        assert!(view(&drawer).angle < angle);
        drawer.crew.stop();
    }

    #[test]
    fn the_drawing_follows_pinching_and_turning_fingers() {
        let window = [500.0, 450.0];
        let mut drawer = pointing(window);
        let place = under(&drawer, window);
        // A place of the drawing to the right of the pointer.
        let right = under(&drawer, [600.0, 450.0]);
        // Fingers apart: bigger, and that place goes farther out.
        drawer.crew.studio.pinch(0.5, TouchPhase::Started);
        assert!(distance(seen(&drawer, right), [650.0, 450.0]) < 1e-6);
        for by in [f64::NAN, -1.0, -3.0] {
            drawer.crew.studio.pinch(by, TouchPhase::Moved);
        }
        drawer.crew.studio.pinch(-0.2, TouchPhase::Ended);
        assert!(distance(seen(&drawer, right), [620.0, 450.0]) < 1e-6);
        // Counterclockwise: the place to the right goes up.
        drawer.crew.studio.rotate(30.0, TouchPhase::Started, drawer.time);
        let (sin, cos) = 30.0_f64.to_radians().sin_cos();
        let up = [window[0] + 120.0 * cos, window[1] - 120.0 * sin];
        assert!(distance(seen(&drawer, right), up) < 1e-6);
        drawer.crew.studio.rotate(f64::NAN, TouchPhase::Moved, drawer.time);
        drawer.crew.studio.rotate(0.0, TouchPhase::Ended, drawer.time);
        assert!(distance(seen(&drawer, place), window) < 1e-6);
        assert!(distance(seen(&drawer, right), up) < 1e-6);
        assert!(!fitted(&drawer));
        assert_eq!(drawer.document().unwrap().1, 0);
        drawer.crew.stop();
    }

    #[test]
    fn a_turn_that_ends_nearly_straight_becomes_exactly_straight() {
        let window = [500.0, 450.0];
        let mut drawer = pointing(window);
        let place = under(&drawer, window);
        turn(&mut drawer, &[1.0, 1.5]);
        assert_eq!(view(&drawer).angle, 0.0);
        assert!(distance(seen(&drawer, place), window) < 1e-6);
        // Farther than that, it stays turned, as wanted.
        turn(&mut drawer, &[-6.0, -4.0]);
        assert!((view(&drawer).angle.to_degrees() - 10.0).abs() < 1e-9);
        turn(&mut drawer, &[9.0]);
        assert_eq!(view(&drawer).angle, 0.0);
        // Two fingers with `Shift`, and what the system goes on with.
        drawer.crew.studio.held.shift = true;
        swipe(&mut drawer, [0.0, -5.0], TouchPhase::Started);
        assert!(view(&drawer).angle > 0.01);
        swipe(&mut drawer, [0.0; 2], TouchPhase::Ended);
        drawer.settle().unwrap();
        assert_eq!(view(&drawer).angle, 0.0);
        going_on(&mut drawer, [0.0, -5.0], TouchPhase::Started);
        assert!(view(&drawer).angle > 0.01);
        going_on(&mut drawer, [0.0; 2], TouchPhase::Ended);
        drawer.settle().unwrap();
        assert_eq!(view(&drawer).angle, 0.0);
        drawer.crew.studio.held.shift = false;
        // Resting fingers, moving and pinching straighten nothing.
        lock(&drawer.crew.shared().show).motion.twist(0.02, window, SIZE.map(f64::from));
        turn(&mut drawer, &[0.0]);
        swipe(&mut drawer, [30.0, 0.0], TouchPhase::Started);
        swipe(&mut drawer, [0.0; 2], TouchPhase::Ended);
        drawer.crew.studio.pinch(0.1, TouchPhase::Started);
        drawer.crew.studio.pinch(0.0, TouchPhase::Ended);
        drawer.settle().unwrap();
        assert_eq!(view(&drawer).angle, 0.02);
        drawer.crew.stop();
    }

    #[test]
    fn gestures_over_the_panels_or_a_question_move_nothing() {
        let canvas = [600.0, 400.0];
        let mut drawer = pointing(canvas);
        for panel in [[300.0, 5.0], [300.0, 795.0]] {
            drawer.hand(Hand::Move(panel));
            all_gestures(&mut drawer);
            // It began beside the drawing, so also what comes of it over the drawing is not for it.
            drawer.hand(Hand::Move(canvas));
            going_on(&mut drawer, [9.0, 30.0], TouchPhase::Moved);
        }
        act(&mut drawer, Action::New);
        after_panels(&mut drawer);
        all_gestures(&mut drawer);
        act(&mut drawer, Action::Answer(Answer::Cancel));
        after_panels(&mut drawer);
        assert!(shows_all(&drawer) && fitted(&drawer));
        // And the other way: what began on the drawing waits while the pointer is over a panel.
        swipe(&mut drawer, [0.0; 2], TouchPhase::Started);
        swipe(&mut drawer, [0.0; 2], TouchPhase::Ended);
        going_on(&mut drawer, [0.0; 2], TouchPhase::Started);
        drawer.hand(Hand::Move([300.0, 5.0]));
        going_on(&mut drawer, [20.0, 0.0], TouchPhase::Moved);
        assert!(shows_all(&drawer) && fitted(&drawer));
        drawer.hand(Hand::Move(canvas));
        going_on(&mut drawer, [20.0, 0.0], TouchPhase::Moved);
        assert!(!fitted(&drawer));
        drawer.crew.stop();
    }

    #[test]
    fn no_gesture_moves_the_drawing_while_the_hand_draws_or_just_after() {
        let mut drawer = start([1700, 1600]);
        drawer.hand(Hand::Move([600.0, 400.0]));
        // A scroll that the system still goes on with when a stroke begins.
        swipe(&mut drawer, [0.0; 2], TouchPhase::Started);
        swipe(&mut drawer, [5.0, 0.0], TouchPhase::Ended);
        going_on(&mut drawer, [5.0, 0.0], TouchPhase::Started);
        let still = view(&drawer);
        drawer.hand(Hand::Down);
        going_on(&mut drawer, [5.0, 0.0], TouchPhase::Moved);
        drawer.hand(Hand::Up);
        going_on(&mut drawer, [5.0, 0.0], TouchPhase::Moved);
        going_on(&mut drawer, [5.0, 0.0], TouchPhase::Ended);
        assert_eq!(view(&drawer), still);
        // Fingers that were down before the stroke move nothing after it either.
        swipe(&mut drawer, [0.0; 2], TouchPhase::Started);
        drawer.crew.studio.pinch(0.0, TouchPhase::Started);
        drawer.crew.studio.rotate(0.0, TouchPhase::Started, drawer.time);
        drawer.hand(Hand::Down);
        drawer.hand(Hand::Up);
        swipe(&mut drawer, [5.0, 0.0], TouchPhase::Moved);
        drawer.crew.studio.pinch(0.5, TouchPhase::Moved);
        drawer.crew.studio.rotate(10.0, TouchPhase::Moved, drawer.time);
        assert_eq!(view(&drawer), still);
        // Nothing that begins while the button is down, not even after it is up.
        drawer.hand(Hand::Down);
        all_gestures(&mut drawer);
        swipe(&mut drawer, [0.0; 2], TouchPhase::Started);
        drawer.hand(Hand::Up);
        swipe(&mut drawer, [5.0, 0.0], TouchPhase::Moved);
        swipe(&mut drawer, [5.0, 0.0], TouchPhase::Ended);
        going_on(&mut drawer, [5.0, 0.0], TouchPhase::Started);
        assert_eq!(view(&drawer), still);
        // The next one works again.
        swipe(&mut drawer, [5.0, 0.0], TouchPhase::Started);
        assert_ne!(view(&drawer), still);
        drawer.crew.stop();
    }

    #[test]
    fn a_double_tap_shows_all_and_then_100_percent_at_the_pointer() {
        let window = [700.0, 300.0];
        let mut drawer = pointing(window);
        drawer.crew.studio.pinch(1.0, TouchPhase::Started);
        drawer.crew.studio.rotate(30.0, TouchPhase::Started, drawer.time);
        drawer.crew.studio.double_tap(Instant::now());
        drawer.settle().unwrap();
        assert!(shows_all(&drawer) && fitted(&drawer));
        after_panels(&mut drawer);
        let place = under(&drawer, window);
        drawer.crew.studio.double_tap(Instant::now());
        drawer.settle().unwrap();
        assert_eq!((view(&drawer).zoom, view(&drawer).angle), (1.0, 0.0));
        // Within a pixel: at 100% the drawing lies on whole pixels of the screen.
        assert!(distance(seen(&drawer, place), window) < 1.0);
        assert!(!fitted(&drawer));
        drawer.crew.stop();
    }

    #[test]
    fn a_notch_of_a_mac_wheel_is_one_step_however_fast_it_spins() {
        for (lines, step) in [
            (0.1, 1.0),
            (1.0, 1.0),
            (12.5, 1.0),
            (-0.1, -1.0),
            (-30.0, -1.0),
            (0.0, 0.0),
            (f64::NAN, 0.0),
        ] {
            assert_eq!(crate::studio::notch(lines), step, "{lines}");
        }
    }
}
