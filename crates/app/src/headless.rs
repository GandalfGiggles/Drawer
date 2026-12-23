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
use crate::options::Options;
use crate::panel_thread;
use crate::shared::lock;
use crate::studio::{Hand, Message, Tell};

const PICTURE: [u32; 2] = [1920, 1200];
const PATIENCE: Duration = Duration::from_secs(20);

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
    let result = drawer.wait_for(|message| matches!(message, Message::Stop(_)))?;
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
        loop {
            let message = self.news.recv_timeout(PATIENCE)?;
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
                if fresh.patches.is_empty() && !fresh.more && !show.motion.is_moving() {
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
        match self.wait_for(|message| matches!(message, Message::Saved { .. }))? {
            Message::Saved { result: Err(problem), .. } => Err(problem.into()),
            saved => {
                self.crew.studio.hear(saved);
                Ok(())
            }
        }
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
    use std::path::PathBuf;

    use canvas::pixel_parts;
    use input::Pen;

    use super::*;
    use crate::shared::Question;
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
                (a.id, &a.name) == (b.id, &b.name)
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
        std::fs::read_dir(folder.0.join("recovery")).unwrap().count()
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

    #[test]
    fn recovery_files_go_when_everything_is_safe() {
        let folder = Folder::new("tidy");
        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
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

    /// `DRAWER_OWN=file.png cargo test --release -p app -- --ignored own_brush_samples`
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
    fn settings_stay_for_the_next_start() {
        let folder = Folder::new("remember");
        let drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        {
            let mut settings = lock(&drawer.crew.shared().settings);
            settings.frame_rate = render::FrameRate::Fixed(180);
            settings.firmness = 0.5;
        }
        drawer.crew.stop();
        let drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
        let settings = *lock(&drawer.crew.shared().settings);
        assert_eq!(settings.frame_rate, render::FrameRate::Fixed(180));
        assert_eq!(settings.firmness, 0.5);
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

        // It draws as flat as it says, and the file knows which brush it was.
        let line = [[300.0, 500.0], [1200.0, 500.0]];
        drawer.line(&line, [3000.0; 2]);
        assert!(width_at(&drawer.document().unwrap().0, 700).abs_diff(20) <= 1);
        let path = folder.0.join("flat.drawer");
        drawer.save(&path).unwrap();
        act(&mut drawer, Action::Choose(brush::Kind::Ink));
        drawer.crew.stop();

        let mut drawer = Headless::start(SIZE, 1.0, &with_recovery(&folder)).unwrap();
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
}
