// The drawing in the window, with everything around it.

struct Settings {
    // From a place in the window to a place in the drawing. Both in pixels.
    turn: mat2x2f,
    middle: vec2f,
    window_middle: vec2f,
    // Of the drawing. The picture that holds it is a little bigger.
    size: vec2f,
    // With `piece_turn`: from a place in the drawing to one in the picture of what is moved.
    piece_start: vec2f,
    paper: vec3f,
    zoom: f32,
    around: vec3f,
    // How wide the line of the brush ring is. 0 is no ring.
    ring_line: f32,
    ring_middle: vec2f,
    ring_radius: f32,
    // How big one pixel of the selection is. 0 is no selection.
    selection_step: f32,
    piece_turn: mat2x2f,
    piece_bounds: vec4f,
    piece_zoom: f32,
    piece_opacity: f32,
    // 0 is no piece, then normal, multiply and screen.
    piece_blend: u32,
    // 1: the piece gets other colors, as `canvas::Recolor` says.
    recolor: u32,
    // What stays bright: left, top, right, bottom. All 0: everything.
    crop: vec4f,
    recolor_gains: vec3f,
    recolor_power: f32,
    recolor_mix: mat3x3f,
    recolor_contrast: f32,
}
@group(0) @binding(0) var<uniform> settings: Settings;
@group(0) @binding(1) var smoothly: sampler;
@group(0) @binding(2) var picture: texture_2d<f32>;
@group(0) @binding(3) var piece: texture_2d<f32>;
// What the layers above the piece do: they take a part away, and add something.
@group(0) @binding(4) var above_add: texture_2d<f32>;
@group(0) @binding(5) var above_gone: texture_2d<f32>;
@group(0) @binding(6) var selection: texture_2d<f32>;

@vertex
fn everywhere(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1), 0.0, 1.0);
}

// `size` is of the part of the picture that is used.
fn color_at(source: texture_2d<f32>, place: vec2f, size: vec2f, zoom: f32) -> vec4f {
    let whole_size = vec2f(textureDimensions(source));
    if zoom < 1.0 {
        // The size that fits best, and a little of the next one. Half a size towards the bigger
        // one keeps lines crisp.
        let level = max(-log2(zoom) - 0.5, 0.0);
        // Not beyond the last whole pixel of these sizes: there is no ink outside the drawing.
        let step = exp2(floor(level) + 1.0);
        let last = max(floor(size / step) - 0.5, vec2f(0.5)) * step;
        let at = clamp(place, vec2f(0.5 * step), last);
        return textureSampleLevel(source, smoothly, at / whole_size, level);
    }
    let at = clamp(place, vec2f(0.5), size - 0.5);
    // Pixels are squares with an edge as soft as one pixel of the screen.
    let start = at - 0.5;
    let whole = floor(start);
    let edge = clamp((start - whole - 0.5) * zoom + 0.5, vec2f(0.0), vec2f(1.0));
    return textureSampleLevel(source, smoothly, (whole + 0.5 + edge) / whole_size, 0.0);
}

// The same as in `adjust.rs`. The color is multiplied with alpha.
fn recolored(old: vec4f) -> vec4f {
    if old.a <= 0.0 {
        return old;
    }
    let power = vec3f(settings.recolor_power);
    let bright = clamp(old.rgb / old.a * settings.recolor_gains, vec3f(1e-6), vec3f(1.0));
    let value = pow(bright, power);
    var color = 0.5 + (value - 0.5) * settings.recolor_contrast;
    if settings.recolor_contrast >= 1.0 {
        let contrast = vec3f(settings.recolor_contrast);
        let dark = 0.5 * pow(max(2.0 * value, vec3f(1e-6)), contrast);
        let light = 1.0 - 0.5 * pow(max(2.0 - 2.0 * value, vec3f(1e-6)), contrast);
        color = select(light, dark, value < vec3f(0.5));
    }
    return vec4f(clamp(color * settings.recolor_mix, vec3f(0.0), vec3f(1.0)) * old.a, old.a);
}

// Puts what is moved, and everything above it, over the color of the drawing.
fn with_piece(below: vec3f, at: vec2f) -> vec3f {
    let place = settings.piece_turn * at + settings.piece_start;
    let bounds = settings.piece_bounds;
    let to_edge = min(place - bounds.xy, bounds.zw - place) * settings.piece_zoom;
    let inside = clamp(min(to_edge.x, to_edge.y) + 0.5, 0.0, 1.0);
    let whole_size = vec2f(textureDimensions(piece));
    var found = color_at(piece, place, whole_size, settings.piece_zoom);
    if settings.recolor != 0u {
        found = recolored(found);
    }
    let over = found * (inside * settings.piece_opacity);
    var color = over.rgb + below * (1.0 - over.a);
    if settings.piece_blend == 2u {
        color = below * (over.rgb + 1.0 - over.a);
    } else if settings.piece_blend == 3u {
        color = over.rgb + below - over.rgb * below;
    }
    if textureDimensions(above_add).x == 1u {
        return color;
    }
    let add = color_at(above_add, at, settings.size, settings.zoom).rgb;
    let gone = color_at(above_gone, at, settings.size, settings.zoom).rgb;
    return add + color * (1.0 - gone);
}

fn is_selected(at: vec2f) -> bool {
    if any(at < vec2f(0.0)) || any(at >= settings.size) {
        return false;
    }
    return textureLoad(selection, vec2i(at / settings.selection_step), 0).r >= 0.5;
}

@fragment
fn sheet(@builtin(position) place: vec4f) -> @location(0) vec4f {
    let at = settings.turn * (place.xy - settings.window_middle) + settings.middle;
    let to_edge = min(at, settings.size - at) * settings.zoom;
    let inside = clamp(min(to_edge.x, to_edge.y) + 0.5, 0.0, 1.0);
    let ink = color_at(picture, at, settings.size, settings.zoom);
    var drawn = ink.rgb + settings.paper * (1.0 - ink.a);
    if settings.piece_blend != 0u {
        drawn = with_piece(drawn, at);
    }
    if settings.crop.z > 0.0 && (any(at < settings.crop.xy) || any(at >= settings.crop.zw)) {
        drawn *= 0.35;
    }
    var color = mix(settings.around, drawn, inside);

    if settings.selection_step > 0.0 {
        // A line where the selection begins, dark and light in turn.
        let right = settings.turn * vec2f(1.0, 0.0);
        let down = settings.turn * vec2f(0.0, 1.0);
        let here = is_selected(at);
        if here != is_selected(at + right) || here != is_selected(at + down)
            || here != is_selected(at - right) || here != is_selected(at - down) {
            color = vec3f(f32(i32(floor((place.x + place.y) / 5.0)) & 1));
        }
    }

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
