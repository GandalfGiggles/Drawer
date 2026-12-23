//! The window: gets events, decides when to draw, and draws.

use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, Instant};

use render::{FrameMeter, Screen};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::window::{Fullscreen, Theme, Window, WindowId};

use crate::options::Options;
use crate::panels::{self, Choices, Facts};
use crate::speed_test::SpeedTest;

/// How soon to look again whether a hidden window can be seen.
const LOOK_AGAIN: Duration = Duration::from_millis(100);

type Problem = Box<dyn Error>;

pub struct Drawer {
    options: Options,
    open: Option<Open>,
    problem: Option<Problem>,
}

impl Drawer {
    pub fn new(options: Options) -> Self {
        Self { options, open: None, problem: None }
    }

    /// How it went, after the window is closed.
    pub fn result(self) -> Result<(), Problem> {
        self.problem.map_or(Ok(()), Err)
    }

    fn check(&mut self, event_loop: &ActiveEventLoop, result: Result<bool, Problem>) {
        match result {
            Ok(false) => {}
            Ok(true) => event_loop.exit(),
            Err(problem) => {
                self.problem = Some(problem);
                event_loop.exit();
            }
        }
    }
}

impl ApplicationHandler for Drawer {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.open.is_none() {
            let result = Open::new(event_loop, &self.options).map(|open| {
                self.open = Some(open);
                false
            });
            self.check(event_loop, result);
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(open) = &mut self.open else { return };
        let result = match event {
            WindowEvent::CloseRequested => Ok(true),
            WindowEvent::RedrawRequested => open.draw(),
            event => {
                open.on_event(&event);
                Ok(false)
            }
        };
        self.check(event_loop, result);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(open) = &mut self.open else { return };
        event_loop.set_control_flow(match open.next_draw {
            Some(at) if at > Instant::now() => ControlFlow::WaitUntil(at),
            Some(_) => {
                open.next_draw = None;
                open.window.request_redraw();
                ControlFlow::Wait
            }
            None => ControlFlow::Wait,
        });
    }
}

/// Everything that exists while the window is open.
struct Open {
    window: Arc<Window>,
    screen: Screen,
    input: egui_winit::State,
    choices: Choices,
    meter: FrameMeter,
    screen_hz: Option<f64>,
    next_draw: Option<Instant>,
    speed_test: Option<SpeedTest>,
}

impl Open {
    fn new(event_loop: &ActiveEventLoop, options: &Options) -> Result<Self, Problem> {
        let window = Window::default_attributes()
            .with_title("Drawer")
            .with_theme(Some(Theme::Dark))
            .with_inner_size(LogicalSize::new(1280.0, 800.0))
            .with_min_inner_size(LogicalSize::new(640.0, 400.0))
            .with_fullscreen(options.fullscreen.then_some(Fullscreen::Borderless(None)))
            // A test must not take the keyboard away from what the user is doing.
            .with_active(options.speed_test.is_none())
            // Until the first picture is ready, so it doesn't flash white.
            .with_visible(false);
        let window = Arc::new(event_loop.create_window(window)?);
        let mut screen = Screen::new(Arc::clone(&window), &event_loop.owned_display_handle())?;
        screen.set_frame_rate(options.frame_rate);

        let context = egui::Context::default();
        context.set_theme(egui::Theme::Dark);
        let input = egui_winit::State::new(
            context,
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            Some(Theme::Dark),
            Some(screen.max_texture_side()),
        );
        let mut open = Self {
            screen_hz: screen_hz(&window),
            window,
            screen,
            input,
            choices: Choices { frame_rate: options.frame_rate, keep_drawing: true },
            meter: FrameMeter::default(),
            next_draw: None,
            speed_test: options.speed_test.clone().map(|(file, time)| SpeedTest::new(file, time)),
        };
        open.draw()?;
        open.window.set_visible(true);
        open.next_draw = Some(Instant::now());
        Ok(open)
    }

    fn on_event(&mut self, event: &WindowEvent) {
        match event {
            WindowEvent::Resized(size) => self.screen.resize(size.width, size.height),
            WindowEvent::Moved(_) => self.screen_hz = screen_hz(&self.window),
            _ => {}
        }
        let shown_again = matches!(event, WindowEvent::Resized(_) | WindowEvent::Occluded(false));
        if self.input.on_window_event(&self.window, event).repaint || shown_again {
            self.next_draw = Some(Instant::now());
        }
    }

    /// Draws one frame. Returns whether Drawer should close.
    fn draw(&mut self) -> Result<bool, Problem> {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            self.meter.pause(); // Minimised. The next size wakes it up.
            return Ok(false);
        }
        let Some(frame) = self.screen.begin() else {
            self.meter.pause();
            self.next_draw = Some(Instant::now() + LOOK_AGAIN);
            return Ok(false);
        };

        // From here on it is work. Before, it was waiting for the screen.
        let begun = Instant::now();
        let facts = Facts {
            stats: self.meter.stats(),
            screen_hz: self.screen_hz,
            graphics: self.screen.describe(),
        };
        let input = self.input.take_egui_input(&self.window);
        let context = self.input.egui_ctx().clone();
        let output = context.run_ui(input, |ui| panels::show(ui, &mut self.choices, &facts));
        self.input.handle_platform_output(&self.window, output.platform_output);
        let shapes = context.tessellate(output.shapes, output.pixels_per_point);
        self.screen.finish(frame, &shapes, &output.textures_delta, output.pixels_per_point);
        self.screen.set_frame_rate(self.choices.frame_rate);
        let now = Instant::now();
        let work = now - begun;

        if self.choices.keep_drawing {
            let gap = self.meter.frame(now, work);
            self.next_draw = Some(now);
            let over = self.speed_test.as_mut().is_some_and(|test| test.frame(now, gap, work));
            if let Some(test) = self.speed_test.as_ref().filter(|_| over) {
                test.write(&self.about())?;
                return Ok(true);
            }
        } else {
            self.meter.pause();
            let wanted = output.viewport_output.get(&egui::ViewportId::ROOT);
            // The numbers of the meter were still there in this frame.
            let wait = if facts.stats.is_some() {
                Some(Duration::ZERO)
            } else {
                wanted.map(|view| view.repaint_delay)
            };
            self.next_draw = wait.and_then(|wait| now.checked_add(wait));
        }
        Ok(false)
    }

    fn about(&self) -> String {
        let [width, height] = self.screen.size();
        let hz = self.screen_hz.map_or("unknown".to_owned(), |hz| format!("{hz:.1} Hz"));
        format!("graphics: {}\nwindow: {width}x{height}\nscreen: {hz}", self.screen.describe())
    }
}

fn screen_hz(window: &Window) -> Option<f64> {
    let millihertz = window.current_monitor()?.refresh_rate_millihertz()?;
    Some(f64::from(millihertz) / 1000.0)
}
