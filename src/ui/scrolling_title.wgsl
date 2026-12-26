// A name that scrolls sideways, and fades where it's cut off. The same as
// scrolling_title.hlsl, for wgpu.

struct Params {
    color: vec4<f32>,  // sRGB
    view: vec2<f32>,   // where the line starts and ends, in pixels of the window
    fades: vec2<f32>,  // how wide the fades are there. Zero for none
    shift: f32,        // how far it has scrolled, in pixels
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
    @location(0) origin: vec2<f32>,  // on the window, before it has scrolled
    @location(1) size: vec2<f32>,
    @location(2) tile: vec2<i32>,    // in the texture
    @location(3) kind: u32,
}

struct Corner {
    @builtin(position) at: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) size: vec2<f32>,
    @location(2) @interpolate(flat) tile: vec2<i32>,
    @location(3) @interpolate(flat) kind: u32,
}

@vertex
fn vertex(@builtin(vertex_index) id: u32, glyph: Glyph) -> Corner {
    // With a column to spare on both sides, for letters between two pixels.
    let side = vec2<f32>(f32(id & 1u), f32(id >> 1u));
    let local = side * (glyph.size + vec2<f32>(2.0, 0.0)) - vec2<f32>(1.0, 0.0);
    let at = glyph.origin + local - vec2<f32>(params.shift, 0.0);
    let place = at / placement.window_size * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    return Corner(vec4<f32>(place, 0.0, 1.0), local, glyph.size, glyph.tile, glyph.kind);
}

fn texel(corner: Corner, column: i32, row: i32) -> vec4<f32> {
    let at = vec2<i32>(column, row);
    if any(at < vec2<i32>(0)) || any(at >= vec2<i32>(corner.size)) {
        return vec4<f32>(0.0);
    }
    return textureLoad(tiles, corner.tile + at, 0);
}

// From 0 to 1 over the width of a fade.
fn fade(inside: f32, width: f32) -> f32 {
    if width <= 0.0 {
        return 1.0;
    }
    return smoothstep(0.0, width, inside);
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
    // What's between two pixels of the glyph.
    let column = corner.local.x - 0.5;
    let left = i32(floor(column));
    let row = i32(floor(corner.local.y));
    let there = mix(
        texel(corner, left, row),
        texel(corner, left + 1, row),
        column - floor(column),
    );
    let seen = placement.opacity
        * fade(corner.at.x - params.view.x, params.fades.x)
        * fade(params.view.y - corner.at.x, params.fades.y);
    if corner.kind == EMOJI {
        return vec4<f32>(there.rgb, there.a * seen);
    }
    // A color for each subpixel would need another way to blend.
    let level = select(there.r, dot(there.rgb, vec3<f32>(1.0 / 3.0)), corner.kind == SUBPIXEL);
    return vec4<f32>(params.color.rgb, coverage(level) * params.color.a * seen);
}
