//! The graphics chip and the picture in the window.

use std::fmt;
use std::sync::Arc;

use egui_wgpu::{Renderer, RendererOptions, ScreenDescriptor};
use wgpu::CurrentSurfaceTexture as Next;
use winit::event_loop::OwnedDisplayHandle;
use winit::window::Window;

/// The empty space around the canvas. Drawer blends in plain sRGB, as Photoshop does, so these
/// are the same numbers that a colour picker shows.
const BACKDROP: wgpu::Color = wgpu::Color { r: 0.16, g: 0.16, b: 0.17, a: 1.0 };

/// Frames that may wait for the screen. More of them would only add lag.
const WAITING_FRAMES: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameRate {
    /// One frame for every refresh of the screen that the window is on.
    MatchScreen,
    /// As many as possible. Only useful to see how much room is left.
    Unlimited,
}

#[derive(Debug)]
pub struct ScreenError(String);

impl fmt::Display for ScreenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ScreenError {}

pub struct Screen {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    panels: Renderer,
    window: Arc<Window>,
    needs_configure: bool,
}

/// A picture that can be drawn on now.
pub struct Frame(wgpu::SurfaceTexture);

impl Screen {
    pub fn new(window: Arc<Window>, display: &OwnedDisplayHandle) -> Result<Self, ScreenError> {
        // The usual one of each system first, then the other one.
        let tries: &[wgpu::Backends] = if cfg!(windows) {
            &[wgpu::Backends::DX12, wgpu::Backends::VULKAN]
        } else {
            &[wgpu::Backends::PRIMARY]
        };
        let chosen = wgpu::Backends::from_env();
        let tries = chosen.as_ref().map_or(tries, std::slice::from_ref);

        let mut problems = Vec::new();
        for &backends in tries {
            match Self::with_backends(&window, display, backends) {
                Ok(screen) => return Ok(screen),
                Err(problem) => problems.push(format!("{backends:?}: {problem}")),
            }
        }
        Err(ScreenError(format!("No graphics could be started. {}", problems.join("; "))))
    }

    fn with_backends(
        window: &Arc<Window>,
        display: &OwnedDisplayHandle,
        backends: wgpu::Backends,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let mut settings =
            wgpu::InstanceDescriptor::new_with_display_handle(Box::new(display.clone()));
        settings.backends = backends;
        let instance = wgpu::Instance::new(settings);
        let surface = instance.create_surface(Arc::clone(window))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("Drawer"),
                ..Default::default()
            }))?;

        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("the graphics chip can't draw in this window")?;
        let formats = surface.get_capabilities(&adapter).formats;
        config.format = egui_wgpu::preferred_framebuffer_format(&formats)?;
        config.present_mode = wgpu::PresentMode::Fifo;
        config.desired_maximum_frame_latency = WAITING_FRAMES;
        surface.configure(&device, &config);

        let panels = Renderer::new(&device, config.format, RendererOptions::default());
        Ok(Self {
            instance,
            adapter,
            surface,
            config,
            device,
            queue,
            panels,
            window: Arc::clone(window),
            needs_configure: false,
        })
    }

    /// What draws, for the user and for speed reports.
    pub fn describe(&self) -> String {
        let info = self.adapter.get_info();
        format!("{} ({}, {:?})", info.name, info.backend, self.config.present_mode)
    }

    pub fn size(&self) -> [u32; 2] {
        [self.config.width, self.config.height]
    }

    pub fn max_texture_side(&self) -> usize {
        self.device.limits().max_texture_dimension_2d as usize
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width > 0 && height > 0 && self.size() != [width, height] {
            self.config.width = width;
            self.config.height = height;
            self.needs_configure = true;
        }
    }

    pub fn set_frame_rate(&mut self, rate: FrameRate) {
        let modes = self.surface.get_capabilities(&self.adapter).present_modes;
        let wanted: &[wgpu::PresentMode] = match rate {
            FrameRate::MatchScreen => &[],
            FrameRate::Unlimited => &[wgpu::PresentMode::Immediate, wgpu::PresentMode::Mailbox],
        };
        // Fifo is there on every system.
        let mode = wanted.iter().copied().find(|mode| modes.contains(mode));
        let mode = mode.unwrap_or(wgpu::PresentMode::Fifo);
        if mode != self.config.present_mode {
            self.config.present_mode = mode;
            self.needs_configure = true;
        }
    }

    /// Waits until the screen can take another picture. `None` means that there is nothing to
    /// draw on now, such as when the window is hidden: try again later.
    pub fn begin(&mut self) -> Option<Frame> {
        if std::mem::take(&mut self.needs_configure) {
            self.surface.configure(&self.device, &self.config);
        }
        match self.surface.get_current_texture() {
            Next::Success(picture) => Some(Frame(picture)),
            Next::Suboptimal(picture) => {
                self.needs_configure = true;
                Some(Frame(picture))
            }
            Next::Timeout | Next::Occluded => None,
            Next::Outdated | Next::Validation => {
                self.needs_configure = true;
                None
            }
            Next::Lost => {
                match self.instance.create_surface(Arc::clone(&self.window)) {
                    Ok(surface) => self.surface = surface,
                    Err(problem) => eprintln!("The window can't be drawn on: {problem}"),
                }
                self.needs_configure = true;
                None
            }
        }
    }

    /// Draws the panels and hands the picture to the screen.
    pub fn finish(
        &mut self,
        frame: Frame,
        shapes: &[egui::ClippedPrimitive],
        textures: &egui::TexturesDelta,
        pixels_per_point: f32,
    ) {
        for (id, changes) in &textures.set {
            for change in changes {
                self.panels.update_texture(&self.device, &self.queue, *id, change);
            }
        }
        let area = ScreenDescriptor { size_in_pixels: self.size(), pixels_per_point };
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let mut commands =
            self.panels.update_buffers(&self.device, &self.queue, &mut encoder, shapes, &area);

        let view = frame.0.texture.create_view(&Default::default());
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("window"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(BACKDROP),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            })
            .forget_lifetime();
        self.panels.render(&mut pass, shapes, &area);
        drop(pass);

        commands.push(encoder.finish());
        self.queue.submit(commands);
        self.window.pre_present_notify();
        self.queue.present(frame.0);
        for id in &textures.free {
            self.panels.free_texture(id);
        }
    }
}
