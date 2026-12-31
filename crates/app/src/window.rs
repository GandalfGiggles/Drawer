//! The window. Its thread only passes on what the user does, so it is never late.

#[cfg(target_os = "macos")]
use std::cell::Cell;
use std::error::Error;
#[cfg(target_os = "macos")]
use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use project::{EXTENSION, ExportAs, PICTURES};
use render::Screen;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey, PhysicalKey};
#[cfg(target_os = "macos")]
use winit::platform::macos::WindowExtMacOS;
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{Fullscreen, Theme, Window, WindowId};

use crate::crew::Crew;
use crate::keys;
use crate::options::Options;
use crate::panel_thread::{self, PanelEvent};
#[cfg(target_os = "macos")]
use crate::platform::Scrolling;
use crate::platform::{self, PenNews, Tablet};
use crate::shared::{Rung, Tool, lock};
use crate::studio::{Action, Button, Held, Message, Tell, Wish};

/// The window appears with its first picture, so it doesn't flash white. If that never comes,
/// it appears anyway.
const APPEAR: Duration = Duration::from_millis(700);
/// Trackpads count pixels instead of steps.
const PIXELS_PER_STEP: f64 = 50.0;
/// Some programs make the wheel of a Mac count in points too, about so many for a notch.
#[cfg(target_os = "macos")]
const POINTS_PER_NOTCH: f64 = 120.0;

type Problem = Box<dyn Error>;

pub fn run(mut options: Options) -> Result<(), Problem> {
    if options.speed_test.is_none() && options.recovery.is_none() {
        options.recovery = crate::home::recovery_folder();
    }
    let (event_loop, tablet) = platform::event_loop()?;
    let proxy = event_loop.create_proxy();
    #[cfg(target_os = "macos")]
    let at_risk = platform::listen_to_system(&proxy);
    let mut drawer = Drawer {
        options,
        proxy,
        tablet,
        open: None,
        result: Ok(()),
        #[cfg(target_os = "macos")]
        at_risk,
        #[cfg(target_os = "macos")]
        early: None,
    };
    event_loop.run_app(&mut drawer)?;
    let failed = drawer.result.is_err();
    drawer.shut_down(failed);
    drawer.result
}

struct Drawer {
    options: Options,
    proxy: EventLoopProxy<Message>,
    tablet: Tablet,
    open: Option<Open>,
    result: Result<(), Problem>,
    /// Whether unsaved work would be lost if the Mac ended the program now.
    #[cfg(target_os = "macos")]
    at_risk: Rc<Cell<bool>>,
    /// A file that the Mac asked to open before there was a window.
    #[cfg(target_os = "macos")]
    early: Option<PathBuf>,
}

impl Drawer {
    /// Ends every thread, but not before a save is finished. With `rescue`, unsaved work is kept
    /// for the next start.
    fn shut_down(&mut self, rescue: bool) {
        let Some(mut open) = self.open.take() else { return };
        if rescue {
            open.crew.studio.rescue();
        }
        open.crew.stop();
    }
}

/// Everything that exists while the window is open.
struct Open {
    window: Arc<Window>,
    crew: Crew,
    input: egui_winit::State,
    tablet: Tablet,
    proxy: EventLoopProxy<Message>,
    modifiers: ModifiersState,
    held: Held,
    title: String,
    /// The window is still invisible, and appears then.
    appear: Option<Instant>,
    /// Real mice and keys don't count during a speed test.
    testing: bool,
    closing: bool,
    /// See `Drawer::at_risk`.
    #[cfg(target_os = "macos")]
    at_risk: Rc<Cell<bool>>,
    #[cfg(target_os = "macos")]
    scrolling: Scrolling,
}

impl ApplicationHandler<Message> for Drawer {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.open.is_some() {
            return;
        }
        match Open::new(event_loop, &self.options, &self.proxy, &self.tablet) {
            Ok(open) => self.open = Some(open),
            Err(problem) => {
                self.result = Err(problem);
                event_loop.exit();
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(open) = &mut self.open {
            open.at_risk = Rc::clone(&self.at_risk);
            if let Some(file) = self.early.take() {
                open.on_message(Message::OpenThis(file));
                open.after(event_loop);
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let at = Instant::now();
        let Some(open) = &mut self.open else { return };
        open.on_event(&event, at);
        open.after(event_loop);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, message: Message) {
        let Some(open) = &mut self.open else {
            // It is handed over when the window is there.
            #[cfg(target_os = "macos")]
            if let Message::OpenThis(file) = message {
                self.early = Some(file);
            }
            return;
        };
        if let Message::Stop(result) = message {
            self.result = result.map_err(Into::into);
            event_loop.exit();
            return;
        }
        open.on_message(message);
        open.after(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(open) = &mut self.open else { return };
        let news = self.tablet.take_pen();
        if !news.is_empty() && !open.testing {
            let at = Instant::now();
            open.on_pen(news, at);
            open.after(event_loop);
        }
        if open.appear.is_some_and(|at| at <= Instant::now()) {
            open.appear();
        }
        event_loop.set_control_flow(open.appear.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    /// `run_app` never returns when a Mac ends the program itself, such as when logging out.
    #[cfg(target_os = "macos")]
    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        if !event_loop.exiting() {
            self.shut_down(true);
        }
    }
}

impl Open {
    fn new(
        event_loop: &ActiveEventLoop,
        options: &Options,
        proxy: &EventLoopProxy<Message>,
        tablet: &Tablet,
    ) -> Result<Self, Problem> {
        let testing = options.speed_test.is_some();
        let window = platform::with_icon(Window::default_attributes())
            .with_title("Drawer")
            .with_theme(Some(Theme::Dark))
            .with_inner_size(LogicalSize::new(1280.0, 800.0))
            .with_min_inner_size(LogicalSize::new(640.0, 400.0))
            .with_fullscreen(options.fullscreen.then_some(Fullscreen::Borderless(None)))
            // A test must not take the keyboard away from what the user is doing.
            .with_active(!testing)
            .with_visible(false);
        let window = Arc::new(event_loop.create_window(window)?);
        platform::prepare(&window);
        // Tests are always as big.
        #[cfg(target_os = "macos")]
        if !testing && !options.fullscreen {
            platform::remember_place(&window);
        }
        platform::appear_unseen(&window);
        let screen = Screen::new(Arc::clone(&window), &event_loop.owned_display_handle())?;

        let context = panel_thread::context();
        let mut input = egui_winit::State::new(
            context.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            Some(Theme::Dark),
            Some(screen.max_side() as usize),
        );
        let first = input.take_egui_input(&window);
        let teller = proxy.clone();
        // An error means that the window is gone. Then nobody needs news any more.
        let tell: Tell = Arc::new(move |message| drop(teller.send_event(message)));
        let crew = Crew::start(screen, options, &tell, context, first, true);
        let mut open = Self {
            window,
            crew,
            input,
            tablet: tablet.clone(),
            proxy: proxy.clone(),
            modifiers: ModifiersState::empty(),
            held: Held::default(),
            title: String::new(),
            appear: Some(Instant::now() + APPEAR),
            testing,
            closing: false,
            #[cfg(target_os = "macos")]
            at_risk: Rc::default(),
            #[cfg(target_os = "macos")]
            scrolling: Scrolling::default(),
        };
        open.on_screen();
        #[cfg(target_os = "macos")]
        open.add_menus();
        Ok(open)
    }

    #[cfg(target_os = "macos")]
    fn add_menus(&self) {
        let (shared, proxy) = (Arc::clone(self.crew.shared()), self.proxy.clone());
        platform::add_menus(
            move || {
                let edge = lock(&shared.settings).edge;
                let keys = lock(&shared.keys).clone();
                (lock(&shared.status).for_menus(edge), keys)
            },
            move |action| drop(proxy.send_event(Message::Chosen(action))),
        );
    }

    fn appear(&mut self) {
        if self.appear.take().is_some() {
            platform::appear(&self.window);
        }
    }

    /// The window could be on another screen now.
    fn on_screen(&mut self) {
        let hz = self.window.current_monitor().and_then(|screen| screen.refresh_rate_millihertz());
        let hz = hz.map(|millihertz| f64::from(millihertz) / 1000.0);
        let mut show = lock(&self.crew.shared().show);
        if show.screen_hz != hz {
            show.screen_hz = hz;
            drop(show);
            self.crew.shared().refresh_panels();
        }
    }

    fn on_event(&mut self, event: &WindowEvent, at: Instant) {
        match event {
            WindowEvent::CloseRequested => return self.crew.studio.close(),
            WindowEvent::Resized(size) => {
                let mut show = lock(&self.crew.shared().show);
                show.window = [size.width, size.height];
                if size.width > 0 && size.height > 0 {
                    show.refit();
                }
                drop(show);
                self.crew.shared().bell.ring(Rung::Once);
            }
            WindowEvent::Moved(_) => self.on_screen(),
            WindowEvent::Occluded(false) | WindowEvent::RedrawRequested => {
                self.crew.shared().bell.ring(Rung::Once);
            }
            // The screen of a Mac can get another rate while the window stays where it is.
            #[cfg(target_os = "macos")]
            WindowEvent::Focused(true) => self.on_screen(),
            _ if self.testing => return,
            WindowEvent::CursorMoved { position, .. } => {
                let place = self.tablet.refine(&self.window, [position.x, position.y]);
                if self.point_at(place, at) {
                    // The panels have nothing to do with it.
                    return;
                }
            }
            // A pen above the tablet is gone with it, which nothing else says on a Mac.
            #[cfg(target_os = "macos")]
            WindowEvent::CursorLeft { .. } => {
                if !self.crew.studio.pointer_left(at) {
                    return;
                }
            }
            #[cfg(not(target_os = "macos"))]
            WindowEvent::CursorLeft { .. } => self.crew.studio.mouse(None, at),
            // The panels show the brushes then, but not in the middle of a line.
            WindowEvent::MouseInput { button: MouseButton::Right, .. }
                if !self.crew.studio.is_busy() => {}
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    MouseButton::Left => Button::Left,
                    MouseButton::Middle => Button::Middle,
                    _ => return,
                };
                match state {
                    // The tip of a pen was handled where the pen was. Lifted outside the window,
                    // it comes without a place.
                    #[cfg(target_os = "macos")]
                    _ if button == Button::Left && self.tablet.pen_now().is_some() => {
                        if *state == ElementState::Released {
                            self.crew.studio.pen_lifted(at);
                        }
                    }
                    ElementState::Pressed => {
                        self.crew.studio.button_down(button, at);
                    }
                    ElementState::Released => self.crew.studio.button_up(button, at),
                }
            }
            // The panels don't hear of files. They would remember one for ever, and never rest.
            WindowEvent::HoveredFile(_) | WindowEvent::HoveredFileCancelled => return,
            WindowEvent::DroppedFile(path) => return self.crew.studio.dropped(path.clone()),
            WindowEvent::MouseWheel { delta, phase, .. } => {
                let [x, y] = match delta {
                    MouseScrollDelta::LineDelta(x, y) => {
                        let lines = [*x, *y].map(f64::from);
                        if cfg!(target_os = "macos") {
                            lines.map(crate::studio::notch)
                        } else {
                            lines
                        }
                    }
                    #[cfg(target_os = "macos")]
                    MouseScrollDelta::PixelDelta(by) if self.scrolling.is_wheel() => {
                        let notch = POINTS_PER_NOTCH * self.window.scale_factor();
                        [by.x, by.y].map(|v| (v / notch).clamp(-1.0, 1.0))
                    }
                    // Two fingers on a trackpad of a Mac. On Windows winit never says this.
                    MouseScrollDelta::PixelDelta(by) if cfg!(target_os = "macos") => {
                        // egui gets it first: it watches the Mac, and so it knows whether the
                        // system goes on by itself, which winit does not say.
                        let repaint = self.input.on_window_event(&self.window, event).repaint;
                        let momentum = matches!(
                            self.input.egui_input().events.last(),
                            Some(egui::Event::MouseWheel {
                                source: egui::MouseWheelSource::Momentum,
                                ..
                            })
                        );
                        let command = keys::command(self.modifiers);
                        self.crew.studio.swipe([by.x, by.y], *phase, momentum, command, at);
                        if repaint {
                            self.tell_panels();
                        }
                        return;
                    }
                    MouseScrollDelta::PixelDelta(by) => [by.x, by.y].map(|v| v / PIXELS_PER_STEP),
                };
                // With Shift, some systems say that the wheel turned sideways.
                self.crew.studio.wheel(if y == 0.0 { x } else { y }, at);
            }
            // Only a Mac says these.
            WindowEvent::PinchGesture { delta, phase, .. } => {
                self.crew.studio.pinch(*delta, *phase);
            }
            WindowEvent::RotationGesture { delta, phase, .. } => {
                self.crew.studio.rotate(f64::from(*delta), *phase, at);
            }
            WindowEvent::DoubleTapGesture { .. } => self.crew.studio.double_tap(at),
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = keys::really_held(modifiers.state());
                self.held.shift = self.modifiers.shift_key();
                self.held.alt = self.modifiers.alt_key();
                self.show_picking();
                self.crew.studio.held = self.held;
            }
            WindowEvent::Focused(false) => {
                // Whatever is let go now, nobody will tell.
                self.held = Held::default();
                self.show_picking();
                self.crew.studio.held = self.held;
                // A pen that touches may not say that it came up: its stroke ends now.
                #[cfg(target_os = "macos")]
                if self.tablet.lose_stroke() {
                    self.crew.studio.pen_gone(at);
                }
                self.crew.studio.let_go(at);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let for_drawing = self.on_key(event);
                if for_drawing {
                    return;
                }
            }
            _ => {}
        }
        if self.input.on_window_event(&self.window, event).repaint {
            self.tell_panels();
        }
    }

    /// The mouse or the pen is there. Returns whether the panels don't have to know.
    fn point_at(&mut self, place: [f64; 2], at: Instant) -> bool {
        // A pen is a mouse to a Mac: the tablet knows which events are its own.
        #[cfg(target_os = "macos")]
        if let Some((pen, touches)) = self.tablet.pen_now() {
            // As on Windows, the panels hear where the pen is when it goes down or up.
            let changed = self.crew.studio.pen(place, pen, touches, at);
            return changed.is_none() && self.crew.studio.is_busy();
        }
        self.crew.studio.mouse(Some(place), at);
        self.crew.studio.is_busy()
    }

    fn tell_panels(&mut self) {
        let input = self.input.take_egui_input(&self.window);
        self.crew.shared().to_panels(PanelEvent::Input(Box::new(input)));
    }

    fn show_picking(&self) {
        let tool = lock(&self.crew.shared().settings).tool;
        let picking = self.held.alt && matches!(tool, Tool::Draw | Tool::Fill);
        let mut show = lock(&self.crew.shared().show);
        if show.picking != picking {
            show.picking = picking;
            drop(show);
            self.crew.shared().bell.ring(Rung::Once);
            self.crew.shared().refresh_panels();
        }
    }

    fn on_pen(&mut self, news: Vec<PenNews>, at: Instant) {
        let corner = self
            .window
            .inner_position()
            .map_or([0.0; 2], |corner| [corner.x, corner.y].map(f64::from));
        let scale = lock(&self.crew.shared().show).scale;
        let mut events = Vec::new();
        for news in news {
            let studio = &mut self.crew.studio;
            match news {
                PenNews::At { desktop, pen, touches } => {
                    let place = [desktop[0] - corner[0], desktop[1] - corner[1]];
                    let pos = egui::Pos2::from(place.map(|v| (v / scale) as f32));
                    let changed = studio.pen(place, pen, touches, at);
                    if changed.is_none() && studio.is_busy() {
                        // The panels have nothing to do with it.
                        continue;
                    }
                    events.push(egui::Event::PointerMoved(pos));
                    events.extend(changed.map(|pressed| click(pos, pressed)));
                }
                PenNews::Gone => {
                    studio.pen_gone(at);
                    events.push(egui::Event::PointerGone);
                }
            }
        }
        if !events.is_empty() {
            self.input.egui_input_mut().events.extend(events);
            self.tell_panels();
        }
    }

    /// Returns whether the key was for the drawing.
    fn on_key(&mut self, event: &KeyEvent) -> bool {
        // Space and `R` are held, so their letter counts the same when they are let go.
        let key = key_of(event, false);
        let down = event.state == ElementState::Pressed;
        let (typing, covered) = {
            let show = lock(&self.crew.shared().show);
            (show.typing, show.covered)
        };
        let command = keys::command(self.modifiers);
        if down && self.crew.studio.takes_key(&key_of(event, command), self.modifiers, event.repeat)
        {
            return true;
        }
        let mut used = false;
        // Letting go always counts.
        if !down || !(typing || covered || command) {
            if key == Key::Named(NamedKey::Space) {
                (self.held.space, used) = (down, down);
            } else if matches!(&key, Key::Character(letter) if letter.eq_ignore_ascii_case("r")) {
                (self.held.turn, used) = (down, down);
            }
            self.crew.studio.held = self.held;
        }
        let code = match event.physical_key {
            PhysicalKey::Code(code) => Some(code),
            PhysicalKey::Unidentified(_) => None,
        };
        let tool = lock(&self.crew.shared().settings).tool;
        // Otherwise these keys belong to questions and fields. A picture that was loading can
        // arrive under a question, and the question still comes first.
        let only_shows = self.crew.studio.only_shows();
        let fits = |action: &Action| match action {
            Action::PutBack if only_shows => !covered,
            Action::PutDown | Action::PutBack => {
                (tool.has_end() || self.crew.studio.has_corners()) && !covered
            }
            Action::Alone => !covered,
            Action::Nudge(_) => tool == Tool::Move && !covered,
            _ => true,
        };
        let action = lock(&self.crew.shared().keys)
            .action(&key_of(event, command), code, self.modifiers)
            .filter(|action| down && fits(action));
        if let Some(action) = action {
            use Action::{Bigger, Nudge, Redo, Smaller, Undo, ZoomIn, ZoomOut};
            let repeats =
                matches!(action, Undo | Redo | Bigger | Smaller | ZoomIn | ZoomOut | Nudge(_));
            // The text of a question can be copied too. An open menu is no question.
            let asked = lock(&self.crew.shared().status).question.is_some();
            let text = typing || asked && action == Action::Copy;
            if !(text && keys::for_field(&action, command)) {
                if repeats || !event.repeat {
                    self.crew.studio.act(action);
                }
                used = true;
            }
        }
        used
    }

    fn on_message(&mut self, message: Message) {
        #[cfg(target_os = "macos")]
        self.before_studio(&message);
        match message {
            Message::FirstPicture => self.appear(),
            // A window of the system that asks for a file is answered first.
            #[cfg(target_os = "macos")]
            Message::Quit | Message::Chosen(_) if self.crew.studio.is_choosing() => {}
            Message::Panels { output, actions } => {
                self.input.handle_platform_output(&self.window, *output);
                for action in actions {
                    self.crew.studio.act(action);
                }
            }
            message => self.crew.studio.hear(message),
        }
    }

    /// What the window of a Mac does about news, before the studio hears them.
    #[cfg(target_os = "macos")]
    fn before_studio(&self, message: &Message) {
        match message {
            // What comes now has to be seen, even if Drawer is hidden or minimized.
            Message::Quit | Message::OpenThis(_) => platform::bring_forward(&self.window),
            // For the list of recent files in the menu of the Dock.
            Message::Saved { path, result: Ok(_), .. }
            | Message::Opened { path, result: Ok(_) }
                if !self.testing =>
            {
                platform::note_recent(path);
            }
            _ => {}
        }
    }

    /// After anything happened.
    fn after(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(target_os = "macos")]
        self.crew.studio.open_waiting();
        while let Some(wish) = self.crew.studio.wish() {
            match wish {
                Wish::Close => self.closing = true,
                Wish::AskWhereToSave { name } => self.ask_where_to_save(name),
                Wish::AskWhereToExport { name, how } => self.ask_where_to_export(name, how),
                Wish::AskWhatToOpen => {
                    let endings = [&[EXTENSION], PICTURES].concat();
                    self.ask_for_file("Drawings and pictures", &endings, Message::OpenFrom);
                }
                Wish::AskWhatToPlace => {
                    self.ask_for_file("Pictures", PICTURES, Message::PlaceFrom);
                }
                Wish::AskForTip => self.ask_for_file("Pictures", PICTURES, Message::TipFrom),
            }
        }
        if self.closing {
            self.window.set_visible(false);
            event_loop.exit();
        }
        let title = self.crew.studio.title();
        if title != self.title {
            self.window.set_title(&title);
            // A dot in the red button.
            #[cfg(target_os = "macos")]
            self.window.set_document_edited(self.crew.studio.is_unsaved());
            self.title = title;
        }
        // Once the window closes, the question is answered.
        #[cfg(target_os = "macos")]
        self.at_risk.set(!self.closing && self.crew.studio.at_risk());
    }

    fn dialog(&self, kind: &str, endings: &[&str]) -> rfd::AsyncFileDialog {
        rfd::AsyncFileDialog::new().add_filter(kind, endings).set_parent(&*self.window)
    }

    fn ask_where_to_save(&mut self, name: String) {
        let dialog = self.dialog("Drawer drawing", &[EXTENSION]);
        let answer = dialog.set_file_name(format!("{name}.{EXTENSION}")).save_file();
        self.wait_for(answer, Message::SaveTo);
    }

    fn ask_where_to_export(&mut self, name: String, how: ExportAs) {
        let kind = if how == ExportAs::Small { "JPEG picture" } else { "PNG picture" };
        let endings = how.endings();
        let dialog = self.dialog(kind, endings);
        let answer = dialog.set_file_name(format!("{name}.{}", endings[0])).save_file();
        self.wait_for(answer, Message::ExportTo);
    }

    fn ask_for_file(
        &mut self,
        kind: &str,
        endings: &[&str],
        message: fn(Option<std::path::PathBuf>) -> Message,
    ) {
        let answer = self.dialog(kind, endings).pick_file();
        self.wait_for(answer, message);
    }

    /// Asks on another thread, so that this one goes on.
    fn wait_for(
        &self,
        answer: impl Future<Output = Option<rfd::FileHandle>> + Send + 'static,
        message: fn(Option<std::path::PathBuf>) -> Message,
    ) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let file = pollster::block_on(answer);
            let _ = proxy.send_event(message(file.map(|file| file.path().to_owned())));
        });
    }
}

/// The panels know only mice, so a pen is one for them.
fn click(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// The key as the shortcuts see it: the letter as if nothing else was pressed, and on a Mac the one
/// that its programs go by.
fn key_of(event: &KeyEvent, command: bool) -> Key {
    let key = event.key_without_modifiers();
    #[cfg(target_os = "macos")]
    let key = keys::of_a_mac(key, command, platform::with_command);
    #[cfg(not(target_os = "macos"))]
    let _ = command;
    key
}
