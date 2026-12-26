// The lyric being sung: bright behind the edge of the wipe, dim ahead of it, and
// each letter up in the air for a moment as the edge goes past. The same as
// wipe.hlsl, for wgpu.

struct Params {
    color: vec4<f32>,  // sRGB; how opaque it is depends on the edge
    unlit: f32,        // ahead of the edge
    lit: f32,          // and behind it
    lift: f32,         // how high letters go, in pixels of the window
    seconds: f32,      // since the line started
    edge: vec2<f32>,   // where the soft edge starts and ends, along the text
    scale: f32,        // pixels of the window for each that the text is laid out in
    rise: f32,         // how long a letter goes up for, in seconds
    sink: f32,         // and down again
}

// What GPUI says about the window.
struct Placement {
    window_size: vec2<f32>,
    opacity: f32,
    first_glyph: u32,
    clip: vec4<f32>,
    gamma_ratios: vec4<f32>,
    grayscale_enhanced_contrast: f32,
    subpixel_enhanced_contrast: f32,
    is_bgr: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<uniform> placement: Placement;
@group(0) @binding(2) var tiles: texture_2d<f32>;

const EMOJI: u32 = 1u;
const SUBPIXEL: u32 = 2u;

struct Glyph {
    @location(0) origin: vec2<f32>,  // on the window
    @location(1) size: vec2<f32>,
    @location(2) tile: vec2<i32>,    // in the texture
    @location(3) kind: u32,
    // The part of the text it takes up, from x to y. All its rows are laid end to
    // end there. z is from there to where the row is, across the window, and w how
    // opaque its row is.
    @location(5) part: vec4<f32>,
    // When the edge goes past it, in seconds, and how many times as long as usual
    // it takes to move.
    @location(6) times: vec4<f32>,
}

struct Corner {
    @builtin(position) at: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) size: vec2<f32>,
    @location(2) @interpolate(flat) tile: vec2<i32>,
    @location(3) @interpolate(flat) kind: u32,
    @location(4) @interpolate(flat) part: vec4<f32>,
}

// How high a letter is, from 0 to 1.
fn height(passed: f32, tempo: f32) -> f32 {
    let since = (params.seconds - passed) / tempo;
    let down = 1.0 - (since - params.rise) / params.sink;
    let t = saturate(select(down, since / params.rise, since < params.rise));
    return t * t * (3.0 - 2.0 * t);
}

@vertex
fn vertex(@builtin(vertex_index) id: u32, glyph: Glyph) -> Corner {
    // With a row to spare above and below, for letters between two pixels.
    let side = vec2<f32>(f32(id & 1u), f32(id >> 1u));
    let local = side * (glyph.size + vec2<f32>(0.0, 2.0)) - vec2<f32>(0.0, 1.0);
    let up = params.lift * height(glyph.times.x, glyph.times.y);
    let at = glyph.origin + local - vec2<f32>(0.0, up);
    let place = at / placement.window_size * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    return Corner(
        vec4<f32>(place, 0.0, 1.0),
        local,
        glyph.size,
        glyph.tile,
        glyph.kind,
        glyph.part,
    );
}

fn texel(corner: Corner, column: i32, row: i32) -> vec4<f32> {
    let at = vec2<i32>(column, row);
    if any(at < vec2<i32>(0)) || any(at >= vec2<i32>(corner.size)) {
        return vec4<f32>(0.0);
    }
    return textureLoad(tiles, corner.tile + at, 0);
}

// How opaque a pixel is, to look as the rest of GPUI's text does. Adapted from
// https://github.com/microsoft/terminal/blob/1283c0f5b99a2961673249fa77c6b986efb5086c/src/renderer/atlas/dwrite.hlsl
// Copyright (c) Microsoft Corporation.
// Licensed under the MIT license.
fn coverage(level: f32) -> f32 {
    let brightness = dot(params.color.rgb, vec3<f32>(0.30, 0.59, 0.11));
    let contrast = placement.grayscale_enhanced_contrast * saturate(4.0 * (0.75 - brightness));
    let a = level * (contrast + 1.0) / (level * contrast + 1.0);
    let g = placement.gamma_ratios;
    let adjustment = g.x * brightness + g.y;
    return a + a * (1.0 - a) * (adjustment * a + g.z * brightness + g.w);
}

@fragment
fn pixel(corner: Corner) -> @location(0) vec4<f32> {
    // Blend the two rows that this pixel is between.
    let row = corner.local.y - 0.5;
    let above = i32(floor(row));
    let column = i32(floor(corner.local.x));
    let there = mix(
        texel(corner, column, above),
        texel(corner, column, above + 1),
        row - floor(row),
    );
    let seen = corner.part.w * placement.opacity;
    if corner.kind == EMOJI {
        return vec4<f32>(there.rgb, there.a * seen);
    }

    // Letters that lean out of their space are lit along with it.
    let along = clamp(corner.at.x / params.scale + corner.part.z, corner.part.x, corner.part.y);
    let width = max(params.edge.y - params.edge.x, 1e-3);
    let strength = saturate((params.edge.y - along) / width);

    // A color for each subpixel would need another way to blend.
    let level = select(there.r, dot(there.rgb, vec3<f32>(1.0 / 3.0)), corner.kind == SUBPIXEL);
    let light = mix(params.unlit, params.lit, strength);
    return vec4<f32>(params.color.rgb, coverage(level) * light * seen);
}
