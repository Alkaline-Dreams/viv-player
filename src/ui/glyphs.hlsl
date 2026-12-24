// What the shaders that draw text have in common. Goes in front of theirs.

// What GPUI says about the window.
cbuffer Placement : register(b1) {
    float2 window_size;
    float opacity;
    uint first_glyph;
    float4 clip;     // left, top, right, bottom
    float4 gamma_ratios;
    float grayscale_enhanced_contrast;
    float subpixel_enhanced_contrast;
    uint is_bgr;
};

// The kinds of glyphs.
static const uint GRAYSCALE = 0;
static const uint EMOJI = 1;
static const uint SUBPIXEL = 2; // has a level for each, from left to right

Texture2D<float4> tiles : register(t0);

float4 texel(int2 tile, float2 size, int2 at) {
    bool inside = all(at >= 0) && all(at < (int2)size);
    return inside ? tiles.Load(int3(tile + at, 0)) : 0;
}

// Where something on the window is in clip space.
float4 on_window(float2 at) {
    return float4(at / window_size * float2(2, -2) + float2(-1, 1), 0, 1);
}

// What there is of a corner at `at` inside of the clip.
float4 clipped_at(float2 at) {
    return float4(at - clip.xy, clip.zw - at);
}

// The three functions below make glyphs look as the rest of GPUI's text does.
// Adapted from https://github.com/microsoft/terminal/blob/1283c0f5b99a2961673249fa77c6b986efb5086c/src/renderer/atlas/dwrite.hlsl
// Copyright (c) Microsoft Corporation.
// Licensed under the MIT license.
float light_on_dark_contrast(float3 color, float contrast) {
    float brightness = dot(color, float3(0.30, 0.59, 0.11));
    return contrast * saturate(4 * (0.75 - brightness));
}

float3 enhance_contrast(float3 alpha, float k) {
    return alpha * (k + 1) / (alpha * k + 1);
}

float3 correct_gamma(float3 a, float3 b) {
    float3 adjustment = gamma_ratios.x * b + gamma_ratios.y;
    return a + a * (1 - a) * (adjustment * a + gamma_ratios.z * b + gamma_ratios.w);
}

// How opaque each channel of a pixel is, given what the tile of its glyph has
// there. Not for emojis.
float3 coverage(uint kind, float3 there, float3 color) {
    bool gray = kind == GRAYSCALE;
    float3 cover = gray ? there.rrr : (is_bgr ? there.bgr : there.rgb);
    float contrast = gray ? grayscale_enhanced_contrast : subpixel_enhanced_contrast;
    cover = enhance_contrast(cover, light_on_dark_contrast(color, contrast));
    float3 brightness = gray ? dot(color, float3(0.30, 0.59, 0.11)) : color;
    return correct_gamma(cover, brightness);
}

struct Pixel {
    float4 color : SV_Target0;
    float4 alpha : SV_Target1;
};
