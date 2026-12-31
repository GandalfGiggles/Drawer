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
    // 1: only how bright everything is.
    gray: u32,
    // What is drawn at the pointer, as `MarkShape` says. 0 is nothing.
    mark: u32,
    mark_size: f32,
    mark_middle: vec2f,
    mark_line: f32,
    // 1: the piece is bent. The rest is as in `bend.rs`, always two places together.
    bent: u32,
    bend_bounds: vec4f,
    bend_points: array<vec4f, 8>,
    bend_guesses: array<vec4f, 128>,
}
@group(0) @binding(0) var<uniform> settings: Settings;
@group(0) @binding(1) var smoothly: sampler;
@group(0) @binding(2) var picture: texture_2d<f32>;
@group(0) @binding(3) var piece: texture_2d<f32>;
// What the layers above the piece do: they take a part away, and add something.
@group(0) @binding(4) var above_add: texture_2d<f32>;
@group(0) @binding(5) var above_gone: texture_2d<f32>;
@group(0) @binding(6) var selection: texture_2d<f32>;
// The same for the layers that are clipped to the piece. They only change its colors.
@group(0) @binding(7) var clip_add: texture_2d<f32>;
@group(0) @binding(8) var clip_gone: texture_2d<f32>;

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

fn guess(i: u32) -> vec2f {
    let two = settings.bend_guesses[i / 2u];
    return select(two.xy, two.zw, i % 2u == 1u);
}

// The points of one row.
fn bend_row(row: u32) -> mat4x2f {
    let first = settings.bend_points[row * 2u];
    let second = settings.bend_points[row * 2u + 1u];
    return mat4x2f(first.xy, first.zw, second.xy, second.zw);
}

// As `counts` in `bend.rs`: first how much each point counts, then how that changes.
fn counts(t: f32) -> mat2x4f {
    let cell = clamp(floor(t * 3.0), 0.0, 2.0);
    let f = t * 3.0 - cell;
    let near = mat2x4f(
        vec4f(
            f * (-0.5 + f * (1.0 - 0.5 * f)),
            1.0 + f * f * (-2.5 + 1.5 * f),
            f * (0.5 + f * (2.0 - 1.5 * f)),
            f * f * (-0.5 + 0.5 * f),
        ),
        3.0 * vec4f(
            -0.5 + f * (2.0 - 1.5 * f),
            f * (-5.0 + 4.5 * f),
            0.5 + f * (4.0 - 4.5 * f),
            f * (-1.0 + 1.5 * f),
        ),
    );
    if cell == 1.0 {
        return near;
    }
    return mat2x4f(at_end(near[0], cell), at_end(near[1], cell));
}

fn at_end(near: vec4f, cell: f32) -> vec4f {
    if cell == 0.0 {
        return vec4f(near.y + 2.0 * near.x, near.z - near.x, near.w, 0.0);
    }
    return vec4f(0.0, near.x, near.y - near.w, near.z + 2.0 * near.w);
}

// The same as `Unbend::at` in `bend.rs`: which place of the piece is seen here, and how much bigger
// its surroundings are than they were. That is 0 if nothing of it is here.
fn unbent(place: vec2f) -> vec3f {
    let along = (place - settings.bend_bounds.xy) / settings.bend_bounds.zw * 15.0;
    if any(along < vec2f(0.0)) || any(along > vec2f(15.0)) {
        return vec3f(0.0);
    }
    let cell = min(floor(along), vec2f(14.0));
    let part = along - cell;
    let first = u32(cell.y) * 16u + u32(cell.x);
    let upper = mix(guess(first), guess(first + 1u), part.x);
    let lower = mix(guess(first + 16u), guess(first + 17u), part.x);
    var at = mix(upper, lower, part.y);
    let points = array<mat4x2f, 4>(bend_row(0u), bend_row(1u), bend_row(2u), bend_row(3u));
    for (var step = 0; step <= 6; step++) {
        let u = counts(at.x);
        let v = counts(at.y);
        let rows = mat4x2f(points[0] * u[0], points[1] * u[0], points[2] * u[0], points[3] * u[0]);
        let to_right = mat4x2f(points[0] * u[1], points[1] * u[1], points[2] * u[1], points[3] * u[1]);
        let off = rows * v[0] - place;
        let right = to_right * v[0];
        let down = rows * v[1];
        let bigger = right.x * down.y - right.y * down.x;
        if abs(off.x) + abs(off.y) < 2e-5 {
            return vec3f(at, abs(bigger));
        }
        let safe = select(bigger, select(-1e-4, 1e-4, bigger >= 0.0), abs(bigger) < 1e-4);
        let way = vec2f(off.x * down.y - off.y * down.x, off.y * right.x - off.x * right.y) / safe;
        at = clamp(at - way, vec2f(-0.25), vec2f(1.25));
    }
    return vec3f(0.0);
}

// Puts what is moved, and everything above it, over the color of the drawing.
fn with_piece(below: vec3f, at: vec2f) -> vec3f {
    var place = settings.piece_turn * at + settings.piece_start;
    let bounds = settings.piece_bounds;
    var zoom = settings.piece_zoom;
    var there = 1.0;
    if settings.bent != 0u {
        let size = bounds.zw - bounds.xy;
        let found = unbent((place - bounds.xy) / size);
        place = bounds.xy + found.xy * size;
        there = select(0.0, 1.0, found.z > 0.0);
        zoom *= sqrt(max(found.z, 1e-4));
    }
    let to_edge = min(place - bounds.xy, bounds.zw - place) * zoom;
    let inside = clamp(min(to_edge.x, to_edge.y) + 0.5, 0.0, 1.0) * there;
    let whole_size = vec2f(textureDimensions(piece));
    var found = color_at(piece, place, whole_size, zoom);
    if settings.recolor != 0u {
        found = recolored(found);
    }
    if textureDimensions(clip_add).x > 1u {
        let add = color_at(clip_add, at, settings.size, settings.zoom).rgb;
        let gone = color_at(clip_gone, at, settings.size, settings.zoom).rgb;
        found = vec4f(add * found.a + found.rgb * (1.0 - gone), found.a);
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

// A gray that is as bright on the screen as the color.
fn without_color(color: vec3f) -> vec3f {
    let low = color / 12.92;
    let high = pow((color + 0.055) / 1.055, vec3f(2.4));
    let light = dot(select(high, low, color <= vec3f(0.04045)), vec3f(0.2126, 0.7152, 0.0722));
    let gray = select(1.055 * pow(light, 1.0 / 2.4) - 0.055, light * 12.92, light <= 0.0031308);
    return vec3f(gray);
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
    if settings.gray != 0u {
        drawn = without_color(drawn);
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

    if settings.mark != 0u {
        let from_middle = place.xy - settings.mark_middle;
        // How far outside of the shape it is. Below 0 is inside.
        var out = length(from_middle) - settings.mark_size * 0.5;
        let half_line = settings.mark_line * 0.5;
        var along = abs(from_middle);
        if settings.mark == 5u {
            along = abs(vec2f(from_middle.x + from_middle.y, from_middle.x - from_middle.y)) * 0.70711;
        }
        // How far it is along the nearest arm, and to its side.
        let far = max(along.x, along.y);
        let aside = min(along.x, along.y);
        let arms = max(aside - half_line, far - settings.mark_size * 0.5);
        switch settings.mark {
            case 2u: { out = max(arms, settings.mark_size * 0.18 - far); }
            case 3u: {
                let dot = length(from_middle) - settings.mark_line;
                out = min(max(arms, settings.mark_size * 0.25 - far), dot);
            }
            case 4u, 5u: { out = arms; }
            case 6u: { out = abs(out) - half_line; }
            case 7u: { out = abs(far - settings.mark_size * 0.5) - half_line; }
            case 8u: {
                let slanted = (from_middle.x - from_middle.y) * 0.70711;
                let base = dot(from_middle, vec2f(0.38268, 0.92388)) - settings.mark_size * 0.92388;
                out = max(max(-from_middle.x, slanted), base);
            }
            default: {}
        }
        // Light with a dark edge, so it can be seen on every color.
        let dark = clamp(settings.mark_line + 0.5 - out, 0.0, 1.0);
        let light = clamp(0.5 - out, 0.0, 1.0);
        color = mix(mix(color, vec3f(0.0), dark * 0.7), vec3f(1.0), light);
    }
    return vec4f(color, 1.0);
}
