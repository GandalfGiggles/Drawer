//! Marks drawn on the graphics chip, and the 4K picture that both ways end with.

use std::time::Instant;

use crate::Times;
use crate::cpu::{self, LEVELS, Patch, TILE, level_place, patch_size};
use crate::path::{CANVAS, GRAIN, Kind, Mark, TIP, grain, tip};

const WINDOW: [u32; 2] = [3840, 2160];
const MOST_MARKS: usize = 4096;
const MOST_PATCHES: usize = 256;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Settings {
    turn: [f32; 4],
    middle: [f32; 2],
    canvas: f32,
    kind: u32,
}

struct Clock {
    set: wgpu::QuerySet,
    inside: wgpu::Buffer,
    outside: wgpu::Buffer,
}

pub struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    clock: Option<Clock>,
    kind: Kind,
    settings: wgpu::BindGroup,
    pairs: wgpu::BindGroupLayout,
    marks: wgpu::Buffer,
    staging: wgpu::Buffer,
    before: wgpu::Texture,
    stroke: wgpu::Texture,
    result: wgpu::Texture,
    window: wgpu::Texture,
    ink: wgpu::RenderPipeline,
    soft: wgpu::RenderPipeline,
    textured: wgpu::RenderPipeline,
    combine: wgpu::RenderPipeline,
    halve: wgpu::RenderPipeline,
    show: wgpu::RenderPipeline,
}

impl Gpu {
    pub fn new(adapter: &wgpu::Adapter) -> Self {
        let needed =
            wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        let timing = adapter.features() & needed;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: timing,
            ..Default::default()
        }))
        .expect("no device");
        // The chip of a Mac has only one of them, which is not enough.
        let clock = (timing == needed).then(|| Clock {
            set: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: None,
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            inside: buffer(
                &device,
                256,
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            outside: buffer(
                &device,
                256,
                wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            ),
        });

        use wgpu::TextureFormat::{Bgra8Unorm, R8Unorm, R16Float, Rgba8Unorm};
        let side = CANVAS as u32;
        let before = texture(&device, [side, side], 1, Rgba8Unorm);
        let stroke = texture(&device, [side, side], 1, R16Float);
        let result = texture(&device, [side, side], LEVELS as u32, Rgba8Unorm);
        let window = texture(&device, WINDOW, 1, Bgra8Unorm);
        let tip_picture = texture(&device, [TIP as u32; 2], 1, R8Unorm);
        let grain_picture = texture(&device, [GRAIN as u32; 2], 1, R8Unorm);
        write(&queue, &tip_picture, &tip(), TIP as u32);
        write(&queue, &grain_picture, &grain(), GRAIN as u32);
        let old: Vec<[u8; 4]> =
            (0..CANVAS * CANVAS).map(|i| cpu::old_pixel(i % CANVAS, i / CANVAS)).collect();
        write(&queue, &before, bytemuck::cast_slice(&old), side * 4);

        // The whole canvas in the window, turned a little.
        let (sin, cos) = 0.26f32.sin_cos();
        let wide = WINDOW[0] as f32 / WINDOW[1] as f32 * 1.1;
        let values = Settings {
            turn: [cos * wide, sin * wide, -sin * 1.1, cos * 1.1],
            middle: [0.5, 0.5],
            canvas: CANVAS as f32,
            kind: 0,
        };
        let uniform =
            buffer(&device, 32, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
        queue.write_buffer(&uniform, 0, bytemuck::bytes_of(&values));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        let picture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let shared = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                picture(1),
                picture(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pairs = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[picture(0), picture(1)],
        });
        let settings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &shared,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                view_entry(1, &whole(&tip_picture)),
                view_entry(2, &whole(&grain_picture)),
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });

        let shader = device.create_shader_module(wgpu::include_wgsl!("marks.wgsl"));
        let layout = |groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let short = layout(&[Some(&shared)]);
        let long = layout(&[Some(&shared), Some(&pairs)]);
        let mark_parts =
            wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32, 2 => Float32, 3 => Float32x2];
        let mark_buffers = [Some(wgpu::VertexBufferLayout {
            array_stride: 24,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &mark_parts,
        })];
        let pipeline = |name: &str, format, blend: Option<wgpu::BlendComponent>| {
            let marks = blend.is_some();
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(name),
                layout: Some(if marks { &short } else { &long }),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(if marks { "mark_corner" } else { "everything" }),
                    compilation_options: Default::default(),
                    buffers: if marks { &mark_buffers } else { &[] },
                },
                primitive: wgpu::PrimitiveState {
                    topology: if marks {
                        wgpu::PrimitiveTopology::TriangleStrip
                    } else {
                        wgpu::PrimitiveTopology::TriangleList
                    },
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(name),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: blend.map(|b| wgpu::BlendState { color: b, alpha: b }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let blend = |operation, dst_factor| {
            let src_factor = wgpu::BlendFactor::One;
            Some(wgpu::BlendComponent { src_factor, dst_factor, operation })
        };
        let highest = blend(wgpu::BlendOperation::Max, wgpu::BlendFactor::One);
        let build_up = blend(wgpu::BlendOperation::Add, wgpu::BlendFactor::OneMinusSrc);
        Self {
            ink: pipeline("ink", R16Float, highest),
            soft: pipeline("soft", R16Float, build_up),
            textured: pipeline("textured", R16Float, build_up),
            combine: pipeline("combine", Rgba8Unorm, None),
            halve: pipeline("halve", Rgba8Unorm, None),
            show: pipeline("show", Bgra8Unorm, None),
            marks: buffer(
                &device,
                MOST_MARKS * 24,
                wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            ),
            staging: device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: (MOST_PATCHES * patch_size()) as u64,
                usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: true,
            }),
            kind: Kind::Ink,
            device,
            queue,
            clock,
            settings,
            pairs,
            before,
            stroke,
            result,
            window,
        }
    }

    /// An empty stroke over the old picture.
    pub fn clear(&mut self, kind: Kind) {
        self.kind = kind;
        let mut encoder = self.device.create_command_encoder(&Default::default());
        drop(pass(&mut encoder, &whole(&self.stroke), true));
        self.combine_part(&mut encoder, [0, 0, CANVAS as u32, CANVAS as u32]);
        self.queue.submit([encoder.finish()]);
        self.wait();
    }

    /// The processor way: copy the changed tiles over, then show.
    pub fn show_patches(&mut self, patches: Vec<Patch<'_>>, begun: Instant) -> Times {
        assert!(patches.len() <= MOST_PATCHES);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.start_clock(&mut encoder);
        let size = patch_size();
        if !patches.is_empty() {
            let mut space =
                self.staging.get_mapped_range_mut(..(patches.len() * size) as u64).unwrap();
            for (i, patch) in patches.iter().enumerate() {
                space.slice(i * size..(i + 1) * size).copy_from_slice(patch.bytes);
            }
        }
        self.staging.unmap();
        for (i, patch) in patches.iter().enumerate() {
            for level in 0..LEVELS {
                let (start, row) = level_place(level);
                let side = (TILE >> level) as u32;
                encoder.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: &self.staging,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: (i * size + start) as u64,
                            bytes_per_row: Some(row as u32),
                            rows_per_image: None,
                        },
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.result,
                        mip_level: level as u32,
                        origin: wgpu::Origin3d {
                            x: (patch.x >> level) as u32,
                            y: (patch.y >> level) as u32,
                            z: 0,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
                );
            }
        }
        self.show(&mut encoder);
        let times = self.finish(encoder, begun);
        self.staging.map_async(wgpu::MapMode::Write, .., |result| result.unwrap());
        self.wait();
        times
    }

    /// The graphics way.
    pub fn draw_marks(&mut self, marks: &[Mark]) -> Times {
        let begun = Instant::now();
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.start_clock(&mut encoder);
        if !marks.is_empty() {
            assert!(marks.len() <= MOST_MARKS);
            self.queue.write_buffer(&self.marks, 0, bytemuck::cast_slice(marks));
            let mut pass = pass(&mut encoder, &whole(&self.stroke), false);
            pass.set_pipeline(match self.kind {
                Kind::Ink => &self.ink,
                Kind::Soft => &self.soft,
                Kind::Textured => &self.textured,
            });
            pass.set_bind_group(0, &self.settings, &[]);
            pass.set_vertex_buffer(0, self.marks.slice(..));
            pass.draw(0..4, 0..marks.len() as u32);
            drop(pass);

            let end = |v: f32| (v.ceil().max(0.0) as u32).min(CANVAS as u32);
            let start = |v: f32| v.floor().max(0.0) as u32;
            let mut part = [CANVAS as u32, CANVAS as u32, 0, 0];
            for mark in marks {
                let reach = mark.radius + 1.0;
                part[0] = part[0].min(start(mark.x - reach));
                part[1] = part[1].min(start(mark.y - reach));
                part[2] = part[2].max(end(mark.x + reach));
                part[3] = part[3].max(end(mark.y + reach));
            }
            self.combine_part(&mut encoder, part);
        }
        self.show(&mut encoder);
        self.finish(encoder, begun)
    }

    fn combine_part(&self, encoder: &mut wgpu::CommandEncoder, part: [u32; 4]) {
        for level in 0..LEVELS as u32 {
            let (pipeline, inputs) = if level == 0 {
                (&self.combine, self.pair(&whole(&self.before), &whole(&self.stroke)))
            } else {
                let above = one_level(&self.result, level - 1);
                (&self.halve, self.pair(&above, &whole(&self.before)))
            };
            let mut pass = pass(encoder, &one_level(&self.result, level), false);
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &self.settings, &[]);
            pass.set_bind_group(1, &inputs, &[]);
            let [left, top] = [part[0] >> level, part[1] >> level];
            let round_up = |v: u32| (v + (1 << level) - 1) >> level;
            let [right, bottom] = [round_up(part[2]), round_up(part[3])];
            pass.set_scissor_rect(left, top, right - left, bottom - top);
            pass.draw(0..3, 0..1);
        }
    }

    fn show(&self, encoder: &mut wgpu::CommandEncoder) {
        let inputs = self.pair(&whole(&self.result), &whole(&self.before));
        let mut pass = pass(encoder, &whole(&self.window), true);
        pass.set_pipeline(&self.show);
        pass.set_bind_group(0, &self.settings, &[]);
        pass.set_bind_group(1, &inputs, &[]);
        pass.draw(0..3, 0..1);
    }

    fn pair(&self, first: &wgpu::TextureView, second: &wgpu::TextureView) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pairs,
            entries: &[view_entry(0, first), view_entry(1, second)],
        })
    }

    fn start_clock(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(clock) = &self.clock {
            encoder.write_timestamp(&clock.set, 0);
        }
    }

    fn finish(&self, mut encoder: wgpu::CommandEncoder, begun: Instant) -> Times {
        if let Some(clock) = &self.clock {
            encoder.write_timestamp(&clock.set, 1);
            encoder.resolve_query_set(&clock.set, 0..2, &clock.inside, 0);
            encoder.copy_buffer_to_buffer(&clock.inside, 0, &clock.outside, 0, 16);
        }
        self.queue.submit([encoder.finish()]);
        let processor = begun.elapsed().as_secs_f64() * 1000.0;
        self.wait();
        let finished = begun.elapsed().as_secs_f64() * 1000.0;
        let graphics = self.clock.as_ref().map(|clock| {
            let bytes = self.read(&clock.outside, 16);
            let ticks: &[u64] = bytemuck::cast_slice(&bytes);
            let ticks = ticks[1].saturating_sub(ticks[0]) as f64;
            ticks * f64::from(self.queue.get_timestamp_period()) / 1e6
        });
        Times { processor, finished, graphics }
    }

    fn wait(&self) {
        self.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    }

    fn read(&self, buffer: &wgpu::Buffer, size: u64) -> Vec<u8> {
        buffer.map_async(wgpu::MapMode::Read, ..size, |result| result.unwrap());
        self.wait();
        let bytes = buffer.get_mapped_range(..size).unwrap().to_vec();
        buffer.unmap();
        bytes
    }

    fn copy_out(&self, side: u32, rows: u32) -> Vec<u8> {
        let size = u64::from(side * 4 * rows);
        let out = buffer(
            &self.device,
            size as usize,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            self.result.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &out,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(side * 4),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d { width: side, height: rows, depth_or_array_layers: 1 },
        );
        self.queue.submit([encoder.finish()]);
        self.read(&out, size)
    }

    /// As many pixels as so many tiles have, back into ordinary memory. In milliseconds.
    pub fn read_back(&self, tiles: usize) -> f64 {
        let rows = (tiles * TILE * TILE).div_ceil(CANVAS) as u32;
        let _ = self.copy_out(CANVAS as u32, rows);
        let begun = Instant::now();
        let _ = self.copy_out(CANVAS as u32, rows);
        begun.elapsed().as_secs_f64() * 1000.0
    }

    /// The biggest difference between this canvas and the one from the processor.
    pub fn compare(&self, canvas: &cpu::Canvas) -> i32 {
        let bytes = self.copy_out(CANVAS as u32, CANVAS as u32);
        let pixels: &[[u8; 4]] = bytemuck::cast_slice(&bytes);
        let mut biggest = 0;
        for (i, there) in pixels.iter().enumerate() {
            let here = canvas.pixel(i % CANVAS, i / CANVAS);
            let alpha = f32::from(here[3]) / 255.0;
            let here = [0, 1, 2].map(|c| (f32::from(here[c]) * alpha).round() as i32);
            for c in 0..3 {
                biggest = biggest.max((here[c] - i32::from(there[c])).abs());
            }
        }
        biggest
    }
}

fn buffer(device: &wgpu::Device, size: usize, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    let size = size as u64;
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage,
        mapped_at_creation: false,
    })
}

fn texture(
    device: &wgpu::Device,
    size: [u32; 2],
    levels: u32,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    use wgpu::TextureUsages as Use;
    device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: Use::TEXTURE_BINDING | Use::RENDER_ATTACHMENT | Use::COPY_DST | Use::COPY_SRC,
        view_formats: &[],
    })
}

fn write(queue: &wgpu::Queue, texture: &wgpu::Texture, bytes: &[u8], row: u32) {
    let layout =
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None };
    queue.write_texture(texture.as_image_copy(), bytes, layout, texture.size());
}

fn whole(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&Default::default())
}

fn one_level(texture: &wgpu::Texture, level: u32) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        base_mip_level: level,
        mip_level_count: Some(1),
        ..Default::default()
    })
}

fn view_entry(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) }
}

fn pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    clear: bool,
) -> wgpu::RenderPass<'a> {
    let load =
        if clear { wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT) } else { wgpu::LoadOp::Load };
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load, store: wgpu::StoreOp::Store },
        })],
        ..Default::default()
    })
}
