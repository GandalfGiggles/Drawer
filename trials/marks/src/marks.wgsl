// Marks on the graphics chip: into the stroke, then over the old picture, then all sizes.

struct Settings {
    // From a place in the window (0 to 1) to a place in the canvas (0 to 1).
    turn: mat2x2f,
    middle: vec2f,
    canvas: f32,
    kind: u32,
}
@group(0) @binding(0) var<uniform> settings: Settings;
@group(0) @binding(1) var tip: texture_2d<f32>;
@group(0) @binding(2) var grain: texture_2d<f32>;
@group(0) @binding(3) var smooth_sampler: sampler;
@group(1) @binding(0) var first: texture_2d<f32>;
@group(1) @binding(1) var second: texture_2d<f32>;

struct Mark {
    @location(0) middle: vec2f,
    @location(1) radius: f32,
    @location(2) flow: f32,
    @location(3) turn: vec2f,
}
struct MarkCorner {
    @builtin(position) place: vec4f,
    @location(0) @interpolate(flat) middle: vec2f,
    @location(1) @interpolate(flat) radius: f32,
    @location(2) @interpolate(flat) flow: f32,
    @location(3) @interpolate(flat) turn: vec2f,
}

@vertex
fn mark_corner(@builtin(vertex_index) i: u32, mark: Mark) -> MarkCorner {
    let corner = vec2f(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
    let at = mark.middle + corner * (mark.radius + 1.0);
    let place = vec4f(at.x / settings.canvas * 2.0 - 1.0, 1.0 - at.y / settings.canvas * 2.0, 0.0, 1.0);
    return MarkCorner(place, mark.middle, mark.radius, mark.flow, mark.turn);
}

@fragment
fn ink(mark: MarkCorner) -> @location(0) vec4f {
    let edge = mark.radius + 0.5 - length(mark.place.xy - mark.middle);
    return vec4f(clamp(edge, 0.0, 1.0));
}

@fragment
fn soft(mark: MarkCorner) -> @location(0) vec4f {
    let d = mark.place.xy - mark.middle;
    let near = max(1.0 - dot(d, d) / (mark.radius * mark.radius), 0.0);
    return vec4f(near * near * mark.flow);
}

@fragment
fn textured(mark: MarkCorner) -> @location(0) vec4f {
    let d = mark.place.xy - mark.middle;
    let turned = vec2f(dot(d, mark.turn), dot(d, vec2f(-mark.turn.y, mark.turn.x)));
    let value = textureSampleLevel(tip, smooth_sampler, turned / mark.radius / 2.0 + 0.5, 0.0).r;
    let paper = textureLoad(grain, vec2u(mark.place.xy) % 256u, 0).r;
    return vec4f(value * paper * mark.flow);
}

struct Corner {
    @builtin(position) place: vec4f,
    @location(0) at: vec2f,
}

@vertex
fn everything(@builtin(vertex_index) i: u32) -> Corner {
    let at = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Corner(vec4f(at.x * 2.0 - 1.0, 1.0 - at.y * 2.0, 0.0, 1.0), at);
}

// first: the picture before the stroke, second: the stroke.
@fragment
fn combine(corner: Corner) -> @location(0) vec4f {
    let place = vec2u(corner.place.xy);
    let before = textureLoad(first, place, 0);
    let cover = textureLoad(second, place, 0).r;
    let color = vec3f(30.0, 60.0, 160.0) / 255.0;
    let alpha = cover + before.a * (1.0 - cover);
    return vec4f(color * cover + before.rgb * before.a * (1.0 - cover), alpha);
}

// first: the size above.
@fragment
fn halve(corner: Corner) -> @location(0) vec4f {
    let place = vec2u(corner.place.xy) * 2u;
    return (textureLoad(first, place, 0) + textureLoad(first, place + vec2u(1u, 0u), 0)
        + textureLoad(first, place + vec2u(0u, 1u), 0) + textureLoad(first, place + 1u, 0)) / 4.0;
}

// first: the finished canvas.
@fragment
fn show(corner: Corner) -> @location(0) vec4f {
    let at = settings.turn * (corner.at - 0.5) + settings.middle;
    let color = textureSample(first, smooth_sampler, at);
    let inside = all(at >= vec2f(0.0)) && all(at <= vec2f(1.0));
    let paper = color.rgb + (1.0 - color.a);
    return vec4f(select(vec3f(0.16, 0.16, 0.17), paper, inside), 1.0);
}
