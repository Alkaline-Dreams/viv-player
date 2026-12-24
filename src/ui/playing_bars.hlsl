// The bars that move beside the playing song. GPUI places them as if they were
// letters, but what those look like is never used: these draw a bar for each.

static const uint BARS = 6;

cbuffer Params : register(b0) {
    float4 color;                 // sRGB
    float4 heights[(BARS + 3) / 4]; // of each bar, in pixels of the window
};

struct Glyph {
    float2 letter_origin;
    float2 letter_size;
    int2 letter_tile;
    uint kind;
    uint unused;
    float left;      // where the bar is on the window
    float right;
    float base;      // the end that stays where it is
    float upward;    // 1 if it grows up from there, or -1 for down
    float bar;       // which one it is
    float unused2[3];
};

StructuredBuffer<Glyph> glyphs : register(t1);

struct Corner {
    float4 at : SV_Position;
    float2 local : LOCAL; // from the middle of the bar
    nointerpolation float2 half_size : SIZE;
    float4 clipped : SV_ClipDistance;
};

Corner vertex(uint id : SV_VertexID, uint instance : SV_InstanceID) {
    Glyph glyph = glyphs[first_glyph + instance];
    uint bar = (uint)glyph.bar;
    float height = heights[bar / 4][bar % 4];
    float2 half_size = float2(glyph.right - glyph.left, height) / 2;
    float2 middle = float2(
        (glyph.left + glyph.right) / 2,
        glyph.base - glyph.upward * half_size.y
    );

    Corner corner;
    // With a pixel to spare all around, for smooth edges.
    corner.local = (float2(id & 1, id >> 1) * 2 - 1) * (half_size + 1);
    corner.half_size = half_size;
    float2 at = middle + corner.local;
    corner.at = on_window(at);
    corner.clipped = clipped_at(at);
    return corner;
}

Pixel pixel(Corner corner) {
    // How far outside of the bar this is. Its ends are round.
    float radius = min(corner.half_size.x, corner.half_size.y);
    float2 beyond = abs(corner.local) - corner.half_size + radius;
    float outside = length(max(beyond, 0)) + min(max(beyond.x, beyond.y), 0) - radius;

    Pixel result;
    result.color = float4(color.rgb, 1);
    result.alpha = float4((saturate(0.5 - outside) * color.a * opacity).xxx, 1);
    return result;
}
