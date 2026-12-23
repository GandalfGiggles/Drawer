//! The drawing as the graphics chip has it: one big picture in several sizes.

use std::num::NonZeroU64;

use bytemuck::Zeroable;
use canvas::{Blend, LEVELS, Patch, Placement, Recolor, TILE, View, level_place};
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
    piece_start: [f32; 2],
    paper: [f32; 3],
    zoom: f32,
    around: [f32; 3],
    ring_line: f32,
    ring_middle: [f32; 2],
    ring_radius: f32,
    /// How big one pixel of the picture of the selection is. 0 is no selection.
    selection_step: f32,
    piece_turn: [f32; 4],
    piece_bounds: [f32; 4],
    piece_zoom: f32,
    piece_opacity: f32,
    /// 0 is no piece, then normal, multiply and screen.
    piece_blend: u32,
    recolor: u32,
    crop: [f32; 4],
    recolor_gains: [f32; 3],
    recolor_power: f32,
    recolor_mix: [[f32; 4]; 3],
    recolor_contrast: f32,
    unused: [f32; 3],
}

/// A circle as big as the brush, in pixels of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    pub middle: [f32; 2],
    pub radius: f32,
    /// How wide its line is.
    pub line: f32,
}

/// Something that was lifted from the drawing and is moved now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lifted {
    /// Where it was, in pixels of the drawing.
    pub bounds: [usize; 4],
    /// Which column and row of tiles its picture begins with.
    pub first_tile: [usize; 2],
    pub placement: Placement,
    pub opacity: f32,
    pub blend: Blend,
}

/// How the drawing is shown in one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub view: View,
    pub paper: [u8; 3],
    pub ring: Option<Ring>,
    pub lifted: Option<Lifted>,
    /// Other colors for what was lifted.
    pub recolor: Option<Recolor>,
    /// Left, top, right and bottom of what stays bright.
    pub crop: Option<[usize; 4]>,
}

/// Width, height, how often it was halved, and a byte for each pixel. `Mask::picture` makes it.
pub type SelectionPicture = (u32, u32, u32, Vec<u8>);

/// The pictures that a tile can belong to. The first ones are brought over first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    /// What was lifted.
    Piece,
    /// What the layers above it add, and what they take away.
    Add,
    Gone,
    Drawing,
}

struct Picture {
    size: [u32; 2],
    texture: wgpu::Texture,
    /// The piece, and what the layers above it add and take away. Tiny if there is none.
    lifted: [wgpu::Texture; 3],
    selection: wgpu::Texture,
    selection_step: u32,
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
        let texture = tiles_texture(device, "drawing", size);
        let lifted = [(); 3].map(|()| nothing(device, wgpu::TextureFormat::Rgba8Unorm));
        let selection = nothing(device, wgpu::TextureFormat::R8Unorm);
        let inputs =
            self.inputs(device, [&texture, &lifted[0], &lifted[1], &lifted[2], &selection]);
        self.picture =
            Some(Picture { size, texture, lifted, selection, selection_step: 0, inputs });
    }

    fn inputs(&self, device: &wgpu::Device, textures: [&wgpu::Texture; 5]) -> wgpu::BindGroup {
        let views = textures.map(|texture| texture.create_view(&Default::default()));
        let mut entries = vec![
            wgpu::BindGroupEntry { binding: 0, resource: self.settings.as_entire_binding() },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&self.sampler),
            },
        ];
        entries.extend((2..).zip(&views).map(|(binding, view)| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        }));
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sheet"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &entries,
        })
    }

    fn connect(&mut self, device: &wgpu::Device) {
        let Some(picture) = &self.picture else { return };
        let [piece, add, gone] = &picture.lifted;
        let inputs = self.inputs(device, [&picture.texture, piece, add, gone, &picture.selection]);
        if let Some(picture) = &mut self.picture {
            picture.inputs = inputs;
        }
    }

    /// Makes space for a piece of this many pixels, and for the layers above it if there are any.
    /// `None`: nobody needs that any more.
    pub fn lift(&mut self, device: &wgpu::Device, piece: Option<([u32; 2], bool)>) {
        let Some(picture) = &mut self.picture else { return };
        let empty = || nothing(device, wgpu::TextureFormat::Rgba8Unorm);
        let size = picture.size;
        let side = |there: bool, name| {
            if there { tiles_texture(device, name, size) } else { empty() }
        };
        let above = piece.is_some_and(|(_, above)| above);
        let lifted = piece.map_or_else(empty, |(size, _)| tiles_texture(device, "piece", size));
        picture.lifted = [lifted, side(above, "add"), side(above, "gone")];
        self.connect(device);
    }

    pub fn select(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        selection: Option<SelectionPicture>,
    ) {
        let Some(picture) = &mut self.picture else { return };
        let format = wgpu::TextureFormat::R8Unorm;
        if let Some((width, height, halved, bytes)) = selection {
            let texture = texture(device, "selection", [width, height], 1, format);
            let size = texture.size();
            let rows = wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width),
                rows_per_image: None,
            };
            queue.write_texture(texture.as_image_copy(), &bytes, rows, size);
            (picture.selection, picture.selection_step) = (texture, 1 << halved);
        } else {
            (picture.selection, picture.selection_step) = (nothing(device, format), 0);
        }
        self.connect(device);
    }

    /// Brings changed tiles over: to which picture, column, row and pixels.
    pub fn update(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        patches: impl IntoIterator<Item = (Part, [u32; 2], Patch)>,
    ) {
        let Some(picture) = &self.picture else { return };
        const SIZE: u64 = Patch::LENGTH as u64 * 4;
        const {
            assert!(SIZE <= PIECE && SIZE != 0);
        }
        for (part, [column, row], patch) in patches {
            let texture = match part {
                Part::Drawing => &picture.texture,
                Part::Piece => &picture.lifted[0],
                Part::Add => &picture.lifted[1],
                Part::Gone => &picture.lifted[2],
            };
            let [wide, high] = [texture.width(), texture.height()].map(|side| side / TILE as u32);
            if column >= wide || row >= high {
                // Meant for a piece that is not there any more.
                continue;
            }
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
                        texture,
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
        let ring = look.ring.unwrap_or(Ring { middle: [0.0; 2], radius: 0.0, line: 0.0 });
        let settings = Settings {
            turn: [cos, -sin, sin, cos],
            middle: look.view.middle.map(|v| v as f32),
            window_middle: window.map(|side| side as f32 / 2.0),
            size: picture.size.map(|side| side as f32),
            paper: look.paper.map(|v| f32::from(v) / 255.0),
            zoom: look.view.zoom as f32,
            around: AROUND,
            ring_line: ring.line,
            ring_middle: ring.middle,
            ring_radius: ring.radius,
            // It is not at its place any more while something is moved.
            selection_step: if look.lifted.is_some() { 0.0 } else { picture.selection_step as f32 },
            crop: look.crop.unwrap_or_default().map(|side| side as f32),
            ..piece_settings(look)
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

/// Only what is about the piece.
fn piece_settings(look: &Look) -> Settings {
    let nothing = Settings::zeroed();
    let Some(Lifted { bounds, first_tile, placement, opacity, blend }) = look.lifted else {
        return nothing;
    };
    let placement = placement.settled(bounds);
    if placement.scale.iter().any(|scale| scale.abs() < 1e-6) {
        return nothing;
    }
    // From a place in the drawing to one in the picture of the piece.
    let first = first_tile.map(|tile| (tile * TILE) as f64);
    let back = |place| placement.back(bounds, place);
    let (start, right, down) = (back([0.0; 2]), back([1.0, 0.0]), back([0.0, 1.0]));
    let turn = [right[0] - start[0], right[1] - start[1], down[0] - start[0], down[1] - start[1]];
    let bounds = [0, 1, 2, 3].map(|i| (bounds[i] as f64 - first[i % 2]) as f32);
    let nothing = look.recolor.map_or(nothing, |recolor| Settings {
        recolor: 1,
        recolor_gains: recolor.gains,
        recolor_power: recolor.power,
        recolor_mix: recolor.mix.map(|[r, g, b]| [r, g, b, 0.0]),
        recolor_contrast: recolor.contrast,
        ..nothing
    });
    let smaller = placement.scale[0].abs().min(placement.scale[1].abs());
    Settings {
        piece_turn: turn.map(|v| v as f32),
        piece_bounds: bounds,
        piece_start: [0, 1].map(|i| (start[i] - first[i]) as f32),
        piece_zoom: (look.view.zoom * smaller) as f32,
        piece_opacity: opacity,
        piece_blend: blend as u32 + 1,
        ..nothing
    }
}

/// For whole tiles in all sizes.
fn tiles_texture(device: &wgpu::Device, name: &str, size: [u32; 2]) -> wgpu::Texture {
    let size = size.map(|side| side.next_multiple_of(TILE as u32));
    texture(device, name, size, LEVELS as u32, wgpu::TextureFormat::Rgba8Unorm)
}

/// One empty pixel.
fn nothing(device: &wgpu::Device, format: wgpu::TextureFormat) -> wgpu::Texture {
    texture(device, "nothing", [1, 1], 1, format)
}

fn texture(
    device: &wgpu::Device,
    name: &str,
    [width, height]: [u32; 2],
    levels: u32,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(name),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: levels,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}
