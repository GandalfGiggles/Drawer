//! Lines over the drawing that belong to no layer, such as the box around something that is moved.

use egui::epaint::{Mesh, Shape, Stroke, TessellationOptions, Tessellator};
use egui::{Color32, Pos2, Rect, vec2};
use wgpu::util::DeviceExt;

/// In pixels of the window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lines {
    /// Through these places, and back to the first one.
    pub loops: Vec<Vec<[f32; 2]>>,
    /// Through these, and not back.
    pub open: Vec<Vec<[f32; 2]>>,
    pub handles: Vec<[f32; 2]>,
    /// How wide a line is.
    pub width: f32,
}

impl Lines {
    /// Dark and light together, so they can be seen on every color.
    fn mesh(&self) -> Mesh {
        let mut mesh = Mesh::default();
        let options = TessellationOptions::default();
        let mut tessellator = Tessellator::new(1.0, options, [1, 1], Vec::new());
        let (dark, light) = (Color32::from_black_alpha(170), Color32::from_white_alpha(230));
        for (width, color) in [(3.0 * self.width, dark), (self.width, light)] {
            for places in &self.open {
                let places = places.iter().map(|&place| Pos2::from(place)).collect();
                let line = Shape::line(places, Stroke::new(width, color));
                tessellator.tessellate_shape(line, &mut mesh);
            }
            for places in &self.loops {
                let places: Vec<_> = places.iter().map(|&place| Pos2::from(place)).collect();
                let line = match places[..] {
                    // There and back again along the same line is more than egui can do.
                    [from, to] => Shape::line_segment([from, to], Stroke::new(width, color)),
                    _ => Shape::closed_line(places, Stroke::new(width, color)),
                };
                tessellator.tessellate_shape(line, &mut mesh);
            }
        }
        for &place in &self.handles {
            for (side, color) in [(9.0, Color32::from_black_alpha(200)), (7.0, Color32::WHITE)] {
                let square = Rect::from_center_size(place.into(), vec2(side, side) * self.width);
                tessellator.tessellate_shape(Shape::rect_filled(square, 0.0, color), &mut mesh);
            }
        }
        mesh
    }
}

pub(crate) struct LinePainter {
    pipeline: wgpu::RenderPipeline,
}

const SHADER: &str = "
struct Corner { @builtin(position) place: vec4f, @location(0) color: vec4f }

@vertex
fn corner(@location(0) place: vec2f, @location(1) color: vec4f) -> Corner {
    return Corner(vec4f(place, 0.0, 1.0), color);
}

@fragment
fn paint(corner: Corner) -> @location(0) vec4f {
    return corner.color;
}
";

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Corner {
    place: [f32; 2],
    /// Multiplied with alpha.
    color: [u8; 4],
}

impl LinePainter {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("lines"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("lines"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: None,
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Corner>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Unorm8x4],
                })],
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
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self { pipeline }
    }

    pub fn draw(
        &self,
        device: &wgpu::Device,
        pass: &mut wgpu::RenderPass<'_>,
        lines: &Lines,
        window: [u32; 2],
    ) {
        let mesh = lines.mesh();
        if mesh.indices.is_empty() {
            return;
        }
        let corners: Vec<_> = mesh
            .vertices
            .iter()
            .map(|corner| Corner {
                place: [
                    corner.pos.x / window[0] as f32 * 2.0 - 1.0,
                    1.0 - corner.pos.y / window[1] as f32 * 2.0,
                ],
                color: corner.color.to_array(),
            })
            .collect();
        let buffer = |contents, usage| {
            let label = Some("lines");
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label, contents, usage })
        };
        let corners = buffer(bytemuck::cast_slice(&corners), wgpu::BufferUsages::VERTEX);
        let order = buffer(bytemuck::cast_slice(&mesh.indices), wgpu::BufferUsages::INDEX);
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, corners.slice(..));
        pass.set_index_buffer(order.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..mesh.indices.len() as u32, 0, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_places_make_a_line_too() {
        let two = vec![[10.0, 10.0], [110.0, 60.0]];
        let mesh = Lines { loops: vec![two], width: 2.0, ..Lines::default() }.mesh();
        assert!(!mesh.indices.is_empty() && mesh.vertices.iter().all(|v| !v.pos.any_nan()));
        let bounds = mesh.calc_bounds();
        assert!(bounds.contains(Pos2::new(60.0, 35.0)) && bounds.width() < 110.0, "{bounds:?}");
    }
}
