//! The drawing as the graphics chip has it: one big picture in several sizes.

use std::num::NonZeroU64;

use bytemuck::Zeroable;
use canvas::{Blend, GUESSES, LEVELS, Patch, Placement, Recolor, TILE, Unbend, View};
use wgpu::util::StagingBelt;

/// The space around the drawing. Drawer blends in plain sRGB, as Photoshop does, so these are
/// the same numbers that a colour picker shows.
const AROUND: [f32; 3] = [0.16, 0.16, 0.17];

/// How many bytes are handed over in one piece: about 40 tiles.
const PIECE: u64 = 4 << 20;
/// So many tiles beside each other go together at most.
const TOGETHER: usize = 8;
/// Graphics chips like pictures that start every so many bytes, and want their lines to start
/// every 256.
const START: u64 = 512;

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
    /// 1: only how bright everything is.
    gray: u32,
    mark: u32,
    mark_size: f32,
    mark_middle: [f32; 2],
    mark_line: f32,
    /// 1: the piece is bent, and what follows says how. See `canvas::Unbend`.
    bent: u32,
    /// Where all of it is: the start and the size.
    bend_bounds: [f32; 4],
    /// Always two places together.
    bend_points: [[f32; 4]; 8],
    bend_guesses: [[f32; 4]; GUESSES * GUESSES / 2],
}

/// A circle as big as the brush, in pixels of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    pub middle: [f32; 2],
    pub radius: f32,
    /// How wide its line is.
    pub line: f32,
}

/// What is drawn at the pointer, in pixels of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointerMark {
    pub shape: MarkShape,
    pub middle: [f32; 2],
    /// From one side to the other.
    pub size: f32,
    /// How wide its lines are.
    pub line: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkShape {
    Dot = 1,
    /// Four lines that leave the middle open.
    OpenCross = 2,
    /// The same with a dot in the middle.
    DottedCross = 3,
    /// Two thin lines through the middle.
    ThinCross = 4,
    /// The same, slanted.
    Slanted = 5,
    Circle = 6,
    Square = 7,
    /// Its tip is where the hand is.
    Arrow = 8,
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
    pub mark: Option<PointerMark>,
    pub lifted: Option<Lifted>,
    /// Other colors for what was lifted.
    pub recolor: Option<Recolor>,
    /// Left, top, right and bottom of what stays bright.
    pub crop: Option<[usize; 4]>,
    /// The drawing in black and white. It belongs to this look alone: another view of the same
    /// drawing can have its colors at the same time.
    pub gray: bool,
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
    /// The same for those that are clipped to it. They only change its colors.
    ClipAdd,
    ClipGone,
    Drawing,
}

struct Picture {
    size: [u32; 2],
    texture: wgpu::Texture,
    /// The piece, and what the layers above it add and take away, and those that are clipped to it.
    /// Tiny if there is none.
    lifted: [wgpu::Texture; 5],
    selection: wgpu::Texture,
    selection_step: u32,
    /// For the window, and for the thumbnail.
    inputs: [wgpu::BindGroup; 2],
}

pub(crate) struct Sheet {
    /// For the window, and for the thumbnail.
    settings: [wgpu::Buffer; 2],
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
        let settings = ["sheet", "thumbnail"].map(|name| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(name),
                size: size_of::<Settings>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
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
        let lifted = [(); 5].map(|()| nothing(device, wgpu::TextureFormat::Rgba8Unorm));
        let selection = nothing(device, wgpu::TextureFormat::R8Unorm);
        let inputs = self.inputs(device, &texture, &lifted, &selection);
        self.picture =
            Some(Picture { size, texture, lifted, selection, selection_step: 0, inputs });
    }

    fn inputs(
        &self,
        device: &wgpu::Device,
        drawing: &wgpu::Texture,
        lifted: &[wgpu::Texture; 5],
        selection: &wgpu::Texture,
    ) -> [wgpu::BindGroup; 2] {
        let [piece, add, gone, clip_add, clip_gone] = lifted;
        let textures = [drawing, piece, add, gone, selection, clip_add, clip_gone];
        let views = textures.map(|texture| texture.create_view(&Default::default()));
        self.settings.each_ref().map(|settings| self.input(device, settings, &views))
    }

    fn input(
        &self,
        device: &wgpu::Device,
        settings: &wgpu::Buffer,
        views: &[wgpu::TextureView],
    ) -> wgpu::BindGroup {
        let mut entries = vec![
            wgpu::BindGroupEntry { binding: 0, resource: settings.as_entire_binding() },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&self.sampler),
            },
        ];
        entries.extend((2..).zip(views).map(|(binding, view)| wgpu::BindGroupEntry {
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
        let inputs = self.inputs(device, &picture.texture, &picture.lifted, &picture.selection);
        if let Some(picture) = &mut self.picture {
            picture.inputs = inputs;
        }
    }

    /// Makes space for a piece of this many pixels, for the layers above it if there are any, and
    /// for those that are clipped to it.
    /// `None`: nobody needs that any more.
    pub fn lift(&mut self, device: &wgpu::Device, piece: Option<([u32; 2], [bool; 2])>) {
        let Some(picture) = &mut self.picture else { return };
        let empty = || nothing(device, wgpu::TextureFormat::Rgba8Unorm);
        let size = picture.size;
        let side = |there: bool, name| {
            if there { tiles_texture(device, name, size) } else { empty() }
        };
        let [above, clip] = piece.map_or([false; 2], |(_, there)| there);
        let lifted = piece.map_or_else(empty, |(size, _)| tiles_texture(device, "piece", size));
        picture.lifted = [
            lifted,
            side(above, "add"),
            side(above, "gone"),
            side(clip, "clip add"),
            side(clip, "clip gone"),
        ];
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
        patches: &[(Part, [u32; 2], Patch)],
    ) {
        let Some(picture) = &self.picture else { return };
        // Those beside each other go together. For the graphics chip and its driver, one big
        // picture is much less work than many small ones.
        let rows = patches.chunk_by(|a, b| a.0 == b.0 && [a.1[0] + 1, a.1[1]] == b.1);
        for tiles in rows.flat_map(|row| row.chunks(TOGETHER)) {
            let (part, [column, row], _) = tiles[0];
            let texture = match part {
                Part::Drawing => &picture.texture,
                Part::Piece => &picture.lifted[0],
                Part::Add => &picture.lifted[1],
                Part::Gone => &picture.lifted[2],
                Part::ClipAdd => &picture.lifted[3],
                Part::ClipGone => &picture.lifted[4],
            };
            let [wide, high] = [texture.width(), texture.height()].map(|side| side / TILE as u32);
            // The others are meant for a piece that is not there any more.
            let space = if row < high { wide.saturating_sub(column) as usize } else { 0 };
            let tiles = &tiles[..tiles.len().min(space)];
            if tiles.is_empty() {
                continue;
            }
            let (places, length) = places(tiles.len());
            let length = NonZeroU64::new(length as u64).expect("there are tiles");
            let space = self.belt.allocate(length, NonZeroU64::new(START).expect("not 0"));
            match space.get_mapped_range_mut() {
                Ok(mut space) => {
                    for (i, (_, _, patch)) in tiles.iter().enumerate() {
                        for (level, (start, line)) in places.iter().enumerate() {
                            let side = TILE >> level;
                            for y in 0..side {
                                let at = start + y * line + i * side * 4;
                                let pixels = bytemuck::cast_slice(patch.row(level, y));
                                space.slice(at..at + side * 4).copy_from_slice(pixels);
                            }
                        }
                    }
                }
                Err(problem) => {
                    eprintln!("Some tiles did not reach the graphics chip: {problem}");
                    continue;
                }
            }
            for (level, (start, line)) in places.into_iter().enumerate() {
                let side = (TILE >> level) as u32;
                encoder.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: space.buffer(),
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: space.offset() + start as u64,
                            bytes_per_row: Some(line as u32),
                            rows_per_image: None,
                        },
                    },
                    wgpu::TexelCopyTextureInfo {
                        texture,
                        mip_level: level as u32,
                        origin: wgpu::Origin3d { x: column * side, y: row * side, z: 0 },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::Extent3d {
                        width: tiles.len() as u32 * side,
                        height: side,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        self.belt.finish_and_recall_on_submit(encoder);
    }

    #[cfg(test)]
    pub fn drawing_texture(&self) -> wgpu::Texture {
        self.picture.as_ref().expect("a drawing").texture.clone()
    }

    /// Fills the whole window, or only this part of it with a thumbnail: left, top, width and
    /// height.
    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        pass: &mut wgpu::RenderPass<'_>,
        look: &Look,
        window: [u32; 2],
        part: Option<[u32; 4]>,
    ) {
        let Some(picture) = &self.picture else { return };
        let (sin, cos) = look.view.angle.sin_cos();
        let [sin, cos] = [sin / look.view.zoom, cos / look.view.zoom].map(|v| v as f32);
        let side = look.view.side() as f32;
        let ring = look.ring.unwrap_or(Ring { middle: [0.0; 2], radius: 0.0, line: 0.0 });
        let settings = Settings {
            turn: [side * cos, -sin, side * sin, cos],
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
            // And in a thumbnail its line would only hide something.
            selection_step: if look.lifted.is_some() || part.is_some() {
                0.0
            } else {
                picture.selection_step as f32
            },
            crop: look.crop.unwrap_or_default().map(|side| side as f32),
            gray: u32::from(look.gray),
            mark: look.mark.map_or(0, |mark| mark.shape as u32),
            mark_size: look.mark.map_or(0.0, |mark| mark.size),
            mark_middle: look.mark.map_or([0.0; 2], |mark| mark.middle),
            mark_line: look.mark.map_or(0.0, |mark| mark.line),
            ..piece_settings(look)
        };
        let which = usize::from(part.is_some());
        queue.write_buffer(&self.settings[which], 0, bytemuck::bytes_of(&settings));
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &picture.inputs[which], &[]);
        let [left, top, wide, high] = part.unwrap_or([0, 0, window[0], window[1]]);
        pass.set_scissor_rect(left, top, wide, high);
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
    let nothing = if placement.bend.is_none() {
        nothing
    } else {
        let Unbend { points, start, size, guesses } = placement.bend.back();
        Settings {
            bent: 1,
            bend_bounds: [start[0], start[1], size[0], size[1]],
            bend_points: bytemuck::cast(points),
            bend_guesses: bytemuck::cast(guesses),
            ..nothing
        }
    };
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

/// How a row of tiles lies in memory: where each size starts, how far apart its lines are, and how
/// long all of it is. All in bytes.
fn places(tiles: usize) -> ([(usize, usize); LEVELS], usize) {
    let mut end = 0;
    let places = std::array::from_fn(|level| {
        let side = TILE >> level;
        let (start, line) = (end, (tiles * side * 4).next_multiple_of(256));
        end += (line * side).next_multiple_of(START as usize);
        (start, line)
    });
    (places, end)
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
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | if cfg!(test) { wgpu::TextureUsages::COPY_SRC } else { wgpu::TextureUsages::empty() },
        view_formats: &[],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{News, Screen};

    /// All pixels of one size of the drawing, as the graphics chip has them.
    fn look(screen: &Screen, texture: &wgpu::Texture, level: usize) -> Vec<u32> {
        let [wide, high] = [texture.width(), texture.height()].map(|side| side >> level);
        let line = (wide * 4).next_multiple_of(256);
        let (device, queue) = screen.device_and_queue();
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(line * high),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { mip_level: level as u32, ..texture.as_image_copy() },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(line),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d { width: wide, height: high, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |_| {});
        screen.wait();
        let bytes = buffer.get_mapped_range(..).unwrap();
        let lines = bytes.chunks_exact(line as usize);
        lines.flat_map(|line| bytemuck::cast_slice(&line[..wide as usize * 4]).to_vec()).collect()
    }

    /// Another picture for each number.
    fn patch(number: u32) -> Patch {
        let mut value = number | 1;
        let mut pixels = Box::new([0; TILE * TILE]);
        for pixel in pixels.iter_mut() {
            value ^= value << 13;
            value ^= value >> 17;
            value ^= value << 5;
            *pixel = value | 255 << 24;
        }
        Patch::new(&pixels)
    }

    #[test]
    fn tiles_arrive_where_they_belong_alone_and_together() {
        let mut screen = Screen::without_window([64, 64]).unwrap();
        // 21 tiles wide and 3 high.
        let size = [2650, 300];
        screen.bring(News { started: Some(size), ..News::default() });
        // A whole row, a row with gaps, and one that ends where the next begins.
        let there = |column: u32, row: u32| match row {
            0 => true,
            1 => ![0, 5, 7, 8, 19].contains(&column),
            _ => column < 4 || column == 20,
        };
        let places: Vec<_> =
            (0..3).flat_map(|row| (0..21).map(move |column| [column, row])).collect();
        let places: Vec<_> = places.into_iter().filter(|&[c, r]| there(c, r)).collect();
        let number = |[column, row]: [u32; 2]| 1000 * row + column * 8 + 3;
        let patches: Vec<_> =
            places.iter().map(|&place| (Part::Drawing, place, patch(number(place)))).collect();
        // Nobody needs these any more: there is no piece, and the drawing ends before them.
        let late = [(Part::Piece, [0, 0]), (Part::Piece, [1, 0]), (Part::Gone, [3, 2])];
        let late = late.map(|(part, place)| (part, place, patch(1)));
        let beyond =
            [[20, 0], [21, 0], [0, 3]].map(|place| (Part::Drawing, place, patch(number(place))));
        let mut patches: Vec<_> = late.into_iter().chain(patches).chain(beyond).collect();
        // Another part, or another row, may begin at the column after the last one. Each starts
        // a picture of its own.
        let extra = [[10, 2], [6, 2], [7, 1]];
        patches.push((Part::Gone, [9, 2], patch(1)));
        patches.extend(extra.map(|place| (Part::Drawing, place, patch(number(place)))));
        screen.bring(News { patches, ..News::default() });
        let there = |column, row| there(column, row) || extra.contains(&[column, row]);
        let texture = screen.drawing_texture();
        for level in 0..LEVELS {
            let side = TILE >> level;
            let pixels = look(&screen, &texture, level);
            for (row, column) in (0..3).flat_map(|row| (0..21).map(move |column| (row, column))) {
                let wanted = there(column, row).then(|| patch(number([column, row])));
                for y in 0..side {
                    let start = (row as usize * side + y) * 21 * side + column as usize * side;
                    let line = &pixels[start..start + side];
                    let right =
                        wanted.as_ref().map_or(line.iter().all(|&pixel| pixel == 0), |patch| {
                            line == patch.row(level, y)
                        });
                    assert!(right, "size {level}, column {column}, row {row}, line {y}");
                }
            }
        }
    }

    #[test]
    fn rows_of_tiles_fit_the_graphics_chip() {
        for tiles in 1..=TOGETHER {
            let (places, length) = places(tiles);
            let mut end = 0;
            for (level, (start, line)) in places.into_iter().enumerate() {
                assert!(start >= end && start.is_multiple_of(512) && line.is_multiple_of(256));
                assert!(line >= tiles * (TILE >> level) * 4);
                end = start + line * (TILE >> level);
            }
            assert!(end <= length && length as u64 <= PIECE);
        }
    }
}
