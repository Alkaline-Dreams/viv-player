// The lyric being sung: bright behind the edge of the wipe, dim ahead of it, and
// each letter up in the air for a moment as the edge goes past.

cbuffer Params : register(b0) {
    float4 color;    // sRGB; how opaque it is depends on the edge
    float unlit;     // ahead of the edge
    float lit;       // and behind it
    float lift;      // how high letters go, in pixels of the window
    float seconds;   // since the line started
    float2 soft;     // where the soft edge starts and ends, along the text
    float scale;     // pixels of the window for each that the text is laid out in
    float rise;      // how long a letter goes up for, in seconds
    float sink;      // and down again
};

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

struct Glyph {
    float2 origin;   // on the window
    float2 size;
    int2 tile;       // in the texture
    uint kind;       // 0 is grayscale, 1 an emoji, 2 has a level for each subpixel
    uint unused;
    // The part of the text it takes up. All its rows are laid end to end there.
    float start;
    float end;
    float row_shift; // from there to where the row is, across the window
    float seen;      // how opaque its row is
    float passed;    // when the edge goes past it, in seconds
    float tempo;     // how many times as long as usual it takes to move
    float2 unused2;
};

Texture2D<float4> tiles : register(t0);
StructuredBuffer<Glyph> glyphs : register(t1);

struct Corner {
    float4 at : SV_Position;
    float2 local : LOCAL;
    nointerpolation uint glyph : GLYPH;
    float4 clipped : SV_ClipDistance;
};

// How high a letter is, from 0 to 1.
float height(Glyph glyph) {
    float since = (seconds - glyph.passed) / glyph.tempo;
    float t = saturate(since < rise ? since / rise : 1 - (since - rise) / sink);
    return t * t * (3 - 2 * t);
}

Corner vertex(uint id : SV_VertexID, uint instance : SV_InstanceID) {
    uint n = first_glyph + instance;
    Glyph glyph = glyphs[n];
    // With a row to spare above and below, for letters between two pixels.
    float2 local = float2(id & 1, id >> 1) * (glyph.size + float2(0, 2)) - float2(0, 1);
    float2 at = glyph.origin + local - float2(0, lift * height(glyph));

    Corner corner;
    corner.at = float4(at / window_size * float2(2, -2) + float2(-1, 1), 0, 1);
    corner.local = local;
    corner.glyph = n;
    corner.clipped = float4(at - clip.xy, clip.zw - at);
    return corner;
}

float4 texel(Glyph glyph, int2 at) {
    bool inside = all(at >= 0) && all(at < (int2)glyph.size);
    return inside ? tiles.Load(int3(glyph.tile + at, 0)) : 0;
}

// The three functions below make glyphs look as the rest of GPUI's text does.
// Adapted from https://github.com/microsoft/terminal/blob/1283c0f5b99a2961673249fa77c6b986efb5086c/src/renderer/atlas/dwrite.hlsl
// Copyright (c) Microsoft Corporation.
// Licensed under the MIT license.
float light_on_dark_contrast(float contrast) {
    float brightness = dot(color.rgb, float3(0.30, 0.59, 0.11));
    return contrast * saturate(4 * (0.75 - brightness));
}

float3 enhance_contrast(float3 alpha, float k) {
    return alpha * (k + 1) / (alpha * k + 1);
}

float3 correct_gamma(float3 a, float3 b) {
    float3 adjustment = gamma_ratios.x * b + gamma_ratios.y;
    return a + a * (1 - a) * (adjustment * a + gamma_ratios.z * b + gamma_ratios.w);
}

struct Pixel {
    float4 color : SV_Target0;
    float4 alpha : SV_Target1;
};

Pixel pixel(Corner corner) {
    Glyph glyph = glyphs[corner.glyph];
    // Blend the two rows that this pixel is between.
    float row = corner.local.y - 0.5;
    int2 at = int2(floor(corner.local.x), floor(row));
    float4 there = lerp(texel(glyph, at), texel(glyph, at + int2(0, 1)), row - floor(row));

    Pixel result;
    if (glyph.kind == 1) {
        result.color = float4(there.rgb, 1);
        result.alpha = there.a * glyph.seen * opacity;
        return result;
    }

    // Letters that lean out of their space are lit along with it.
    float along = clamp(corner.at.x / scale + glyph.row_shift, glyph.start, glyph.end);
    float strength = saturate((soft.y - along) / max(soft.y - soft.x, 1e-3));

    bool gray = glyph.kind == 0;
    float3 cover = gray ? there.rrr : (is_bgr ? there.bgr : there.rgb);
    float contrast = gray ? grayscale_enhanced_contrast : subpixel_enhanced_contrast;
    cover = enhance_contrast(cover, light_on_dark_contrast(contrast));
    float3 brightness = gray ? dot(color.rgb, float3(0.30, 0.59, 0.11)) : color.rgb;
    cover = correct_gamma(cover, brightness);

    result.color = float4(color.rgb, 1);
    result.alpha = float4(cover * lerp(unlit, lit, strength) * glyph.seen * opacity, 1);
    return result;
}
