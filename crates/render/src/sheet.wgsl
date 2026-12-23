// The drawing in the window, with everything around it.

struct Settings {
    // From a place in the window to a place in the drawing. Both in pixels.
    turn: mat2x2f,
    middle: vec2f,
    window_middle: vec2f,
    // Of the drawing, and of the picture that holds it, which is a little bigger.
    size: vec2f,
    picture_size: vec2f,
    paper: vec3f,
    zoom: f32,
    around: vec3f,
    // How wide the line of the brush ring is. 0 is no ring.
    ring_line: f32,
    ring_middle: vec2f,
    ring_radius: f32,
}
@group(0) @binding(0) var<uniform> settings: Settings;
@group(0) @binding(1) var picture: texture_2d<f32>;
@group(0) @binding(2) var smoothly: sampler;

@vertex
fn everywhere(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1), 0.0, 1.0);
}

fn color_at(place: vec2f) -> vec4f {
    if settings.zoom < 1.0 {
        // The size that fits best, and a little of the next one. Half a size towards the bigger
        // one keeps lines crisp.
        let level = max(-log2(settings.zoom) - 0.5, 0.0);
        // Not beyond the last whole pixel of these sizes: there is no ink outside the drawing.
        let step = exp2(floor(level) + 1.0);
        let last = max(floor(settings.size / step) - 0.5, vec2f(0.5)) * step;
        let at = clamp(place, vec2f(0.5 * step), last);
        return textureSampleLevel(picture, smoothly, at / settings.picture_size, level);
    }
    let at = clamp(place, vec2f(0.5), settings.size - 0.5);
    // Pixels are squares with an edge as soft as one pixel of the screen.
    let start = at - 0.5;
    let whole = floor(start);
    let edge = clamp((start - whole - 0.5) * settings.zoom + 0.5, vec2f(0.0), vec2f(1.0));
    return textureSampleLevel(picture, smoothly, (whole + 0.5 + edge) / settings.picture_size, 0.0);
}

@fragment
fn sheet(@builtin(position) place: vec4f) -> @location(0) vec4f {
    let at = settings.turn * (place.xy - settings.window_middle) + settings.middle;
    let to_edge = min(at, settings.size - at) * settings.zoom;
    let inside = clamp(min(to_edge.x, to_edge.y) + 0.5, 0.0, 1.0);
    let ink = color_at(at);
    var color = mix(settings.around, ink.rgb + settings.paper * (1.0 - ink.a), inside);

    if settings.ring_line > 0.0 {
        // Dark outside, light inside, so it can be seen on every colour.
        let out = distance(place.xy, settings.ring_middle) - settings.ring_radius;
        let half_line = settings.ring_line * 0.5;
        let dark = clamp(half_line + 0.5 - abs(out - half_line), 0.0, 1.0);
        let light = clamp(half_line + 0.5 - abs(out + half_line), 0.0, 1.0);
        color = mix(mix(color, vec3f(0.0), dark * 0.7), vec3f(1.0), light * 0.7);
    }
    return vec4f(color, 1.0);
}
