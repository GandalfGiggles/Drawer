//! The window. Its thread only passes on what the user does, so it is never late.

use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, Instant};

use project::EXTENSION;
use render::Screen;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{Fullscreen, Theme, Window, WindowId};

use crate::crew::Crew;
use crate::keys;
use crate::options::Options;
use crate::panel_thread::{self, PanelEvent};
use crate::platform::{self, FinePlace};
use crate::shared::{Rung, lock};
use crate::studio::{Action, Button, Held, Message, Tell, Wish};

/// The window appears with its first picture, so it doesn't flash white. If that never comes,
/// it appears anyway.
const APPEAR: Duration = Duration::from_millis(700);
/// Trackpads count pixels instead of steps.
const PIXELS_PER_STEP: f64 = 50.0;

type Problem = Box<dyn Error>;

pub fn run(mut options: Options) -> Result<(), Problem> {
    if options.speed_test.is_none() && options.recovery.is_none() {
        options.recovery = crate::recovery::usual_folder();
    }
    let (event_loop, fine) = platform::event_loop()?;
    let proxy = event_loop.create_proxy();
    let mut drawer = Drawer { options, proxy, fine, open: None, result: Ok(()) };
    event_loop.run_app(&mut drawer)?;
    if let Some(mut open) = drawer.open {
        if drawer.result.is_err() {
            open.crew.studio.rescue();
        }
        open.crew.stop();
    }
    drawer.result
}

struct Drawer {
    options: Options,
    proxy: EventLoopProxy<Message>,
    fine: FinePlace,
    open: Option<Open>,
    result: Result<(), Problem>,
}

/// Everything that exists while the window is open.
struct Open {
    window: Arc<Window>,
    crew: Crew,
    input: egui_winit::State,
    fine: FinePlace,
    proxy: EventLoopProxy<Message>,
    modifiers: ModifiersState,
    held: Held,
    title: String,
    /// The window is still invisible, and appears then.
    appear: Option<Instant>,
    /// A window of the system asks for a file.
    asking: bool,
    /// Real mice and keys don't count during a speed test.
    testing: bool,
    closing: bool,
}

impl ApplicationHandler<Message> for Drawer {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.open.is_some() {
            return;
        }
        match Open::new(event_loop, &self.options, &self.proxy, &self.fine) {
            Ok(open) => self.open = Some(open),
            Err(problem) => {
                self.result = Err(problem);
                event_loop.exit();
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
        let Some(open) = &mut self.open else { return };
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
        if open.appear.is_some_and(|at| at <= Instant::now()) {
            open.appear();
        }
        event_loop.set_control_flow(open.appear.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

impl Open {
    fn new(
        event_loop: &ActiveEventLoop,
        options: &Options,
        proxy: &EventLoopProxy<Message>,
        fine: &FinePlace,
    ) -> Result<Self, Problem> {
        let testing = options.speed_test.is_some();
        let window = Window::default_attributes()
            .with_title("Drawer")
            .with_theme(Some(Theme::Dark))
            .with_inner_size(LogicalSize::new(1280.0, 800.0))
            .with_min_inner_size(LogicalSize::new(640.0, 400.0))
            .with_fullscreen(options.fullscreen.then_some(Fullscreen::Borderless(None)))
            // A test must not take the keyboard away from what the user is doing.
            .with_active(!testing)
            .with_visible(false);
        let window = Arc::new(event_loop.create_window(window)?);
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
            fine: fine.clone(),
            proxy: proxy.clone(),
            modifiers: ModifiersState::empty(),
            held: Held::default(),
            title: String::new(),
            appear: Some(Instant::now() + APPEAR),
            asking: false,
            testing,
            closing: false,
        };
        open.on_screen();
        Ok(open)
    }

    fn appear(&mut self) {
        if self.appear.take().is_some() {
            self.window.set_visible(true);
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
            _ if self.testing => return,
            WindowEvent::CursorMoved { position, .. } => {
                let place = self.fine.refine(&self.window, [position.x, position.y]);
                self.crew.studio.pointer(Some(place), at);
                if self.crew.studio.is_busy() {
                    // The panels have nothing to do with it.
                    return;
                }
            }
            WindowEvent::CursorLeft { .. } => self.crew.studio.pointer(None, at),
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    MouseButton::Left => Button::Left,
                    MouseButton::Middle => Button::Middle,
                    _ => return,
                };
                match state {
                    ElementState::Pressed => {
                        self.crew.studio.button_down(button, at);
                    }
                    ElementState::Released => self.crew.studio.button_up(button, at),
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let [x, y] = match delta {
                    MouseScrollDelta::LineDelta(x, y) => [*x, *y].map(f64::from),
                    MouseScrollDelta::PixelDelta(by) => [by.x, by.y].map(|v| v / PIXELS_PER_STEP),
                };
                // With Shift, some systems say that the wheel turned sideways.
                self.crew.studio.wheel(if y == 0.0 { x } else { y }, at);
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
                self.held.shift = self.modifiers.shift_key();
                self.crew.studio.held = self.held;
            }
            WindowEvent::Focused(false) => {
                // Whatever is let go now, nobody will tell.
                self.held = Held::default();
                self.crew.studio.held = self.held;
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
            let input = self.input.take_egui_input(&self.window);
            self.crew.shared().to_panels(PanelEvent::Input(Box::new(input)));
        }
    }

    /// Returns whether the key was for the drawing.
    fn on_key(&mut self, event: &KeyEvent) -> bool {
        let key = event.key_without_modifiers();
        let down = event.state == ElementState::Pressed;
        let (typing, covered) = {
            let show = lock(&self.crew.shared().show);
            (show.typing, show.covered)
        };
        let command = keys::command(self.modifiers);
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
        let action = keys::action(&key, code, self.modifiers).filter(|_| down);
        if let Some(action) = action {
            use Action::{Bigger, Redo, Smaller, Undo, ZoomIn, ZoomOut};
            let repeats = matches!(action, Undo | Redo | Bigger | Smaller | ZoomIn | ZoomOut);
            let for_field = typing && (!command || matches!(action, Undo | Redo));
            if !for_field {
                if repeats || !event.repeat {
                    self.crew.studio.act(action);
                }
                used = true;
            }
        }
        used
    }

    fn on_message(&mut self, message: Message) {
        match message {
            Message::FirstPicture => self.appear(),
            Message::Panels { output, actions } => {
                self.input.handle_platform_output(&self.window, *output);
                for action in actions {
                    self.crew.studio.act(action);
                }
            }
            message => {
                if matches!(message, Message::SaveTo(_) | Message::OpenFrom(_)) {
                    self.asking = false;
                }
                self.crew.studio.hear(message);
            }
        }
    }

    /// After anything happened.
    fn after(&mut self, event_loop: &ActiveEventLoop) {
        while let Some(wish) = self.crew.studio.wish() {
            match wish {
                Wish::Close => self.closing = true,
                Wish::AskWhereToSave { name } => self.ask_where_to_save(name),
                Wish::AskWhatToOpen => self.ask_what_to_open(),
            }
        }
        if self.closing {
            self.window.set_visible(false);
            event_loop.exit();
        }
        let title = self.crew.studio.title();
        if title != self.title {
            self.window.set_title(&title);
            self.title = title;
        }
    }

    fn dialog(&self) -> rfd::AsyncFileDialog {
        rfd::AsyncFileDialog::new()
            .add_filter("Drawer drawing", &[EXTENSION])
            .set_parent(&*self.window)
    }

    fn ask_where_to_save(&mut self, name: String) {
        if std::mem::replace(&mut self.asking, true) {
            return;
        }
        let answer = self.dialog().set_file_name(format!("{name}.{EXTENSION}")).save_file();
        self.wait_for(answer, Message::SaveTo);
    }

    fn ask_what_to_open(&mut self) {
        if std::mem::replace(&mut self.asking, true) {
            return;
        }
        let answer = self.dialog().pick_file();
        self.wait_for(answer, Message::OpenFrom);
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
