//! The drawing as the graphics chip has it: one big picture in several sizes.

use std::num::NonZeroU64;

use canvas::{LEVELS, Patch, TILE, View, level_place};
use wgpu::util::StagingBelt;

/// The space around the drawing. Drawer blends in plain sRGB, as Photoshop does, so these are
/// the same numbers that a colour picker shows.
const AROUND: [f32; 3] = [0.16, 0.16, 0.17];

/// How many bytes are handed over in one piece: about 40 tiles.
const PIECE: u64 = 4 << 20;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Settings {
    turn: [f32; 4],
    middle: [f32; 2],
    window_middle: [f32; 2],
    size: [f32; 2],
    picture_size: [f32; 2],
    paper: [f32; 3],
    zoom: f32,
    around: [f32; 3],
    ring_line: f32,
    ring_middle: [f32; 2],
    ring_radius: f32,
    unused: f32,
}

/// A circle as big as the brush, in pixels of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    pub middle: [f32; 2],
    pub radius: f32,
    /// How wide its line is.
    pub line: f32,
}

/// How the drawing is shown in one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub view: View,
    pub paper: [u8; 3],
    pub ring: Option<Ring>,
}

struct Picture {
    size: [u32; 2],
    texture: wgpu::Texture,
    inputs: wgpu::BindGroup,
}

pub(crate) struct Sheet {
    settings: wgpu::Buffer,
    sampler: wgpu::Sampler,
    pipeline: wgpu::RenderPipeline,
    belt: StagingBelt,
    picture: Option<Picture>,
}

impl Sheet {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::include_wgsl!("sheet.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sheet"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: None,
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: None,
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let settings = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sheet"),
            size: size_of::<Settings>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("smoothly"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let belt = StagingBelt::new(device.clone(), PIECE);
        Self { settings, sampler, pipeline, belt, picture: None }
    }

    /// Another drawing, which is empty at first.
    pub fn start(&mut self, device: &wgpu::Device, size: [u32; 2]) {
        let [width, height] = size.map(|side| side.next_multiple_of(TILE as u32));
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("drawing"),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: LEVELS as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let inputs = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sheet"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                entry(0, self.settings.as_entire_binding()),
                entry(1, wgpu::BindingResource::TextureView(&view)),
                entry(2, wgpu::BindingResource::Sampler(&self.sampler)),
            ],
        });
        self.picture = Some(Picture { size, texture, inputs });
    }

    /// Brings changed tiles over: column, row and pixels.
    pub fn update(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        patches: impl IntoIterator<Item = ([u32; 2], Patch)>,
    ) {
        let Some(picture) = &self.picture else { return };
        const SIZE: u64 = Patch::LENGTH as u64 * 4;
        const {
            assert!(SIZE <= PIECE && SIZE != 0);
        }
        for ([column, row], patch) in patches {
            let size = NonZeroU64::new(SIZE).expect("checked above");
            let space = self.belt.allocate(size, NonZeroU64::new(512).expect("not 0"));
            match space.get_mapped_range_mut() {
                Ok(mut space) => space.slice(..).copy_from_slice(patch.bytes()),
                Err(problem) => {
                    eprintln!("A tile did not reach the graphics chip: {problem}");
                    continue;
                }
            }
            for level in 0..LEVELS {
                let (start, across) = level_place(level);
                let side = (TILE >> level) as u32;
                encoder.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: space.buffer(),
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: space.offset() + start as u64 * 4,
                            bytes_per_row: Some(across as u32 * 4),
                            rows_per_image: None,
                        },
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: &picture.texture,
                        mip_level: level as u32,
                        origin: wgpu::Origin3d { x: column * side, y: row * side, z: 0 },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
                );
            }
        }
        self.belt.finish_and_recall_on_submit(encoder);
    }

    /// Fills the whole window.
    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        pass: &mut wgpu::RenderPass<'_>,
        look: &Look,
        window: [u32; 2],
    ) {
        let Some(picture) = &self.picture else { return };
        let (sin, cos) = look.view.angle.sin_cos();
        let [sin, cos] = [sin / look.view.zoom, cos / look.view.zoom].map(|v| v as f32);
        let texture = &picture.texture;
        let ring = look.ring.unwrap_or(Ring { middle: [0.0; 2], radius: 0.0, line: 0.0 });
        let settings = Settings {
            turn: [cos, -sin, sin, cos],
            middle: look.view.middle.map(|v| v as f32),
            window_middle: window.map(|side| side as f32 / 2.0),
            size: picture.size.map(|side| side as f32),
            picture_size: [texture.width() as f32, texture.height() as f32],
            paper: look.paper.map(|v| f32::from(v) / 255.0),
            zoom: look.view.zoom as f32,
            around: AROUND,
            ring_line: ring.line,
            ring_middle: ring.middle,
            ring_radius: ring.radius,
            unused: 0.0,
        };
        queue.write_buffer(&self.settings, 0, bytemuck::bytes_of(&settings));
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &picture.inputs, &[]);
        pass.draw(0..3, 0..1);
    }

    /// The space around the drawing, for when there is none yet.
    pub fn around() -> wgpu::Color {
        let [r, g, b] = AROUND.map(f64::from);
        wgpu::Color { r, g, b, a: 1.0 }
    }
}
