//! The graphics chip and the picture in the window.

use std::fmt;
use std::sync::Arc;

use canvas::Patch;
use egui_wgpu::{Renderer, RendererOptions, ScreenDescriptor};
use wgpu::CurrentSurfaceTexture as Next;
use winit::event_loop::OwnedDisplayHandle;
use winit::window::Window;

use crate::lines::{LinePainter, Lines};
use crate::pace::FrameRate;
use crate::sheet::{Look, Part, SelectionPicture, Sheet};

/// Frames that may wait for the screen. More of them would only add lag.
const WAITING_FRAMES: u32 = 1;
/// The usual format of a picture without a window.
const PICTURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

#[derive(Debug)]
pub struct ScreenError(String);

impl fmt::Display for ScreenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ScreenError {}

/// Where the pictures go.
enum Target {
    Window {
        window: Arc<Window>,
        surface: wgpu::Surface<'static>,
    },
    /// Nowhere, for tests: the last picture can be looked at.
    Picture(wgpu::Texture),
}

pub struct Screen {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    target: Target,
    config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    sheet: Sheet,
    lines: LinePainter,
    panels: Renderer,
    needs_configure: bool,
}

/// A picture that can be drawn on now.
pub struct Frame {
    view: wgpu::TextureView,
    surface: Option<wgpu::SurfaceTexture>,
}

/// The finished panels.
#[derive(Default)]
pub struct PanelPicture {
    pub shapes: Vec<egui::ClippedPrimitive>,
    pub pixels_per_point: f32,
}

/// The whole drawing once more, small, in a part of the window. The panels leave a hole there.
#[derive(Clone, Debug, PartialEq)]
pub struct Thumbnail {
    /// Its places are in pixels of the whole window too.
    pub look: Look,
    pub lines: Lines,
    /// Left, top, width and height in pixels, all inside of the window.
    pub part: [u32; 4],
}

/// What is new since the last frame.
#[derive(Default)]
pub struct News {
    /// Another drawing has this size.
    pub started: Option<[u32; 2]>,
    /// Space is needed for something that is lifted: its size, and whether layers are above it or clipped to it.
    /// Nothing inside: not any more.
    pub lift: Option<Option<([u32; 2], [bool; 2])>>,
    /// The new selection, as `Mask::picture` makes it. Nothing inside: there is none now.
    pub selection: Option<Option<SelectionPicture>>,
    /// Which picture, column, row and pixels of changed tiles.
    pub patches: Vec<(Part, [u32; 2], Patch)>,
    /// Pictures that the panels need, such as letters.
    pub textures: Vec<egui::TexturesDelta>,
}

type Problem = Box<dyn std::error::Error>;

impl Screen {
    pub fn new(window: Arc<Window>, display: &OwnedDisplayHandle) -> Result<Self, ScreenError> {
        let size = window.inner_size();
        let size = [size.width.max(1), size.height.max(1)];
        first_that_works(|backends| {
            let mut settings =
                wgpu::InstanceDescriptor::new_with_display_handle(Box::new(display.clone()));
            settings.backends = backends;
            let instance = wgpu::Instance::new(settings);
            let surface = instance.create_surface(Arc::clone(&window))?;
            Self::with_target(instance, Some((Arc::clone(&window), surface)), size)
        })
    }

    /// Draws as always, but opens no window.
    pub fn without_window(size: [u32; 2]) -> Result<Self, ScreenError> {
        first_that_works(|backends| {
            let mut settings = wgpu::InstanceDescriptor::new_without_display_handle();
            settings.backends = backends;
            Self::with_target(wgpu::Instance::new(settings), None, size)
        })
    }

    fn with_target(
        instance: wgpu::Instance,
        window: Option<(Arc<Window>, wgpu::Surface<'static>)>,
        [width, height]: [u32; 2],
    ) -> Result<Self, Problem> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: window.as_ref().map(|(_, surface)| surface),
            ..Default::default()
        }))?;
        let mut limits = wgpu::Limits::default();
        limits.max_texture_dimension_2d = adapter.limits().max_texture_dimension_2d;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("Drawer"),
                required_limits: limits,
                ..Default::default()
            }))?;

        let (target, config) = match window {
            Some((window, surface)) => {
                let mut config = surface
                    .get_default_config(&adapter, width, height)
                    .ok_or("the graphics chip can't draw in this window")?;
                let formats = surface.get_capabilities(&adapter).formats;
                config.format = egui_wgpu::preferred_framebuffer_format(&formats)?;
                config.present_mode = wgpu::PresentMode::Fifo;
                config.desired_maximum_frame_latency = WAITING_FRAMES;
                surface.configure(&device, &config);
                (Target::Window { window, surface }, config)
            }
            None => {
                let config = wgpu::SurfaceConfiguration {
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    format: PICTURE_FORMAT,
                    width,
                    height,
                    present_mode: wgpu::PresentMode::Fifo,
                    desired_maximum_frame_latency: WAITING_FRAMES,
                    alpha_mode: wgpu::CompositeAlphaMode::Auto,
                    view_formats: Vec::new(),
                    color_space: Default::default(),
                };
                (Target::Picture(picture(&device, &config)), config)
            }
        };
        let panels = Renderer::new(&device, config.format, RendererOptions::default());
        let sheet = Sheet::new(&device, config.format);
        let lines = LinePainter::new(&device, config.format);
        Ok(Self {
            instance,
            adapter,
            target,
            config,
            device,
            queue,
            sheet,
            lines,
            panels,
            needs_configure: false,
        })
    }

    /// What draws, for the user and for speed reports.
    pub fn describe(&self) -> String {
        let info = self.adapter.get_info();
        let mode = match self.target {
            Target::Window { .. } => format!("{:?}", self.config.present_mode),
            Target::Picture(_) => "no window".to_owned(),
        };
        format!("{} ({}, {mode})", info.name, info.backend)
    }

    pub fn size(&self) -> [u32; 2] {
        [self.config.width, self.config.height]
    }

    /// The longest side that a drawing can have here.
    pub fn max_side(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d
    }

    pub fn resize(&mut self, [width, height]: [u32; 2]) {
        if width > 0 && height > 0 && self.size() != [width, height] {
            self.config.width = width;
            self.config.height = height;
            self.needs_configure = true;
        }
    }

    pub fn set_frame_rate(&mut self, rate: FrameRate, screen_hz: Option<f64>) {
        use wgpu::PresentMode::{Fifo, Immediate, Mailbox};
        let Target::Window { surface, .. } = &self.target else { return };
        let wanted: &[wgpu::PresentMode] = match rate {
            rate if rate.waits_for_screen(screen_hz) => &[],
            FrameRate::Unlimited => &[Immediate, Mailbox],
            _ => &[Mailbox, Immediate],
        };
        // Asking for what is there takes time, so only if something changes.
        if wanted.contains(&self.config.present_mode)
            || (wanted.is_empty() && self.config.present_mode == Fifo)
        {
            return;
        }
        let there = surface.get_capabilities(&self.adapter).present_modes;
        // Fifo is there on every system.
        let mode = wanted.iter().copied().find(|mode| there.contains(mode)).unwrap_or(Fifo);
        if mode != self.config.present_mode {
            self.config.present_mode = mode;
            self.needs_configure = true;
        }
    }

    /// Waits until the screen can take another picture. `None` means that there is nothing to
    /// draw on now, such as when the window is hidden: try again later.
    pub fn begin(&mut self) -> Option<Frame> {
        let changed = std::mem::take(&mut self.needs_configure);
        let (window, surface) = match &mut self.target {
            Target::Window { window, surface } => (window, surface),
            Target::Picture(texture) => {
                if changed {
                    *texture = picture(&self.device, &self.config);
                }
                return Some(Frame {
                    view: texture.create_view(&Default::default()),
                    surface: None,
                });
            }
        };
        if changed {
            surface.configure(&self.device, &self.config);
        }
        let texture = match surface.get_current_texture() {
            Next::Success(texture) => texture,
            Next::Suboptimal(texture) => {
                self.needs_configure = true;
                texture
            }
            Next::Timeout | Next::Occluded => return None,
            Next::Outdated | Next::Validation => {
                self.needs_configure = true;
                return None;
            }
            Next::Lost => {
                match self.instance.create_surface(Arc::clone(window)) {
                    Ok(new) => *surface = new,
                    Err(problem) => eprintln!("The window can't be drawn on: {problem}"),
                }
                self.needs_configure = true;
                return None;
            }
        };
        let view = texture.texture.create_view(&Default::default());
        Some(Frame { view, surface: Some(texture) })
    }

    /// Draws everything and hands the picture to the screen.
    pub fn finish(
        &mut self,
        frame: Frame,
        news: News,
        look: &Look,
        lines: &Lines,
        thumbnail: Option<&Thumbnail>,
        panels: &PanelPicture,
    ) {
        for delta in &news.textures {
            for (id, changes) in &delta.set {
                for change in changes {
                    self.panels.update_texture(&self.device, &self.queue, *id, change);
                }
            }
        }
        self.start_news(news.started, news.lift, news.selection);
        let size = self.size();
        let area =
            ScreenDescriptor { size_in_pixels: size, pixels_per_point: panels.pixels_per_point };
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.sheet.update(&mut encoder, &news.patches);
        let shapes = &panels.shapes;
        let mut commands =
            self.panels.update_buffers(&self.device, &self.queue, &mut encoder, shapes, &area);

        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("window"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &frame.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(Sheet::around()),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            })
            .forget_lifetime();
        self.sheet.draw(&self.queue, &mut pass, look, size, None);
        self.lines.draw(&self.device, &mut pass, lines, size);
        // The window can have become smaller in the meantime.
        let fits =
            |part: &[u32; 4]| (0..2).all(|i| part[i + 2] > 0 && part[i] + part[i + 2] <= size[i]);
        if let Some(Thumbnail { look, lines, part }) = thumbnail.filter(|there| fits(&there.part)) {
            self.sheet.draw(&self.queue, &mut pass, look, size, Some(*part));
            self.lines.draw(&self.device, &mut pass, lines, size);
            pass.set_scissor_rect(0, 0, size[0], size[1]);
        }
        self.panels.render(&mut pass, shapes, &area);
        drop(pass);

        commands.push(encoder.finish());
        self.queue.submit(commands);
        if let (Target::Window { window, .. }, Some(surface)) = (&self.target, frame.surface) {
            // On a Mac this does nothing but wait for the thread of the window. Each frame would
            // depend on it, and closing would never end: that thread waits for this one.
            if cfg!(not(target_os = "macos")) {
                window.pre_present_notify();
            }
            self.queue.present(surface);
        }
        for id in news.textures.iter().flat_map(|delta| &delta.free) {
            self.panels.free_texture(id);
        }
    }

    fn start_news(
        &mut self,
        started: Option<[u32; 2]>,
        lift: Option<Option<([u32; 2], [bool; 2])>>,
        selection: Option<Option<SelectionPicture>>,
    ) {
        if let Some(size) = started {
            self.sheet.start(&self.device, size);
        }
        if let Some(lift) = lift {
            self.sheet.lift(&self.device, lift);
        }
        if let Some(selection) = selection {
            self.sheet.select(&self.device, &self.queue, selection);
        }
    }

    /// Brings news about the drawing over, but shows no new picture. Waits until that is done, so
    /// that much of it needs little memory. News about the panels don't belong in here.
    pub fn bring(&mut self, news: News) {
        let News { started, lift, selection, patches, .. } = news;
        self.start_news(started, lift, selection);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.sheet.update(&mut encoder, &patches);
        self.queue.submit([encoder.finish()]);
        self.wait();
    }

    #[cfg(test)]
    pub(crate) fn device_and_queue(&self) -> (&wgpu::Device, &wgpu::Queue) {
        (&self.device, &self.queue)
    }

    #[cfg(test)]
    pub(crate) fn drawing_texture(&self) -> wgpu::Texture {
        self.sheet.drawing_texture()
    }

    /// Waits until the graphics chip is done.
    pub fn wait(&self) {
        if let Err(problem) = self.device.poll(wgpu::PollType::wait_indefinitely()) {
            eprintln!("The graphics chip does not answer: {problem}");
        }
    }

    /// The last picture as red, green, blue, only without a window.
    pub fn look(&self) -> Option<Vec<u8>> {
        let Target::Picture(texture) = &self.target else { return None };
        let [width, height] = self.size();
        let row = (width * 4).next_multiple_of(256);
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("look"),
            size: u64::from(row * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        self.queue.submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |_| {});
        self.wait();
        let bytes = buffer.get_mapped_range(..).ok()?;
        let mut colors = Vec::with_capacity((width * height * 3) as usize);
        for row in bytes.chunks_exact(row as usize) {
            for &[b, g, r, _] in row[..width as usize * 4].as_chunks::<4>().0 {
                colors.extend([r, g, b]);
            }
        }
        Some(colors)
    }
}

fn picture(device: &wgpu::Device, config: &wgpu::SurfaceConfiguration) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("picture"),
        size: wgpu::Extent3d {
            width: config.width,
            height: config.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: config.format,
        usage: config.usage,
        view_formats: &[],
    })
}

/// Tries the usual graphics of each system first, then the other ones.
fn first_that_works(
    mut start: impl FnMut(wgpu::Backends) -> Result<Screen, Problem>,
) -> Result<Screen, ScreenError> {
    let tries: &[wgpu::Backends] = if cfg!(windows) {
        &[wgpu::Backends::DX12, wgpu::Backends::VULKAN]
    } else {
        &[wgpu::Backends::PRIMARY]
    };
    let chosen = wgpu::Backends::from_env();
    let tries = chosen.as_ref().map_or(tries, std::slice::from_ref);

    let mut problems = Vec::new();
    for &backends in tries {
        match start(backends) {
            Ok(screen) => return Ok(screen),
            Err(problem) => problems.push(format!("{backends:?}: {problem}")),
        }
    }
    Err(ScreenError(format!("No graphics could be started. {}", problems.join("; "))))
}
