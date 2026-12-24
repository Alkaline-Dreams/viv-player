// A title that scrolls sideways, and fades where it's cut off.

cbuffer Params : register(b0) {
    float4 color;    // sRGB
    float2 view;     // where the line starts and ends, in pixels of the window
    float2 fades;    // how wide the fades are there. Zero for none
    float shift;     // how far it has scrolled, in pixels
};

struct Glyph {
    float2 origin;   // on the window, before it has scrolled
    float2 size;
    int2 tile;       // in the texture
    uint kind;
    uint unused;
    float unused2[8];
};

StructuredBuffer<Glyph> glyphs : register(t1);

struct Corner {
    float4 at : SV_Position;
    float2 local : LOCAL;
    nointerpolation uint glyph : GLYPH;
    float4 clipped : SV_ClipDistance;
};

Corner vertex(uint id : SV_VertexID, uint instance : SV_InstanceID) {
    uint n = first_glyph + instance;
    Glyph glyph = glyphs[n];
    // With a column to spare on both sides, for letters between two pixels.
    float2 local = float2(id & 1, id >> 1) * (glyph.size + float2(2, 0)) - float2(1, 0);
    float2 at = glyph.origin + local - float2(shift, 0);

    Corner corner;
    corner.at = on_window(at);
    corner.local = local;
    corner.glyph = n;
    corner.clipped = clipped_at(at);
    return corner;
}

float4 there(Glyph glyph, int column, int row) {
    return texel(glyph.tile, glyph.size, int2(column, row));
}

// The level of one subpixel, counted from the left of the glyph.
float subpixel(Glyph glyph, int n, int row) {
    int column = (int)floor(n / 3.);
    return there(glyph, column, row)[n - column * 3];
}

// What's between two pixels of a glyph. Its subpixels are only a third as far
// apart, so blending those keeps letters sharp as they move.
float4 between(Glyph glyph, float column, int row) {
    if (glyph.kind != SUBPIXEL) {
        int left = (int)floor(column);
        return lerp(there(glyph, left, row), there(glyph, left + 1, row), column - left);
    }
    float4 levels = 0;
    [unroll] for (int i = 0; i < 3; i++) {
        float at = column * 3 + i;
        int left = (int)floor(at);
        levels[i] = lerp(subpixel(glyph, left, row), subpixel(glyph, left + 1, row), at - left);
    }
    return levels;
}

// From 0 to 1 over the width of a fade.
float fade(float inside, float width) {
    return width > 0 ? smoothstep(0, width, inside) : 1;
}

Pixel pixel(Corner corner) {
    Glyph glyph = glyphs[corner.glyph];
    float4 levels = between(glyph, corner.local.x - 0.5, (int)floor(corner.local.y));
    float seen = opacity * fade(corner.at.x - view.x, fades.x) * fade(view.y - corner.at.x, fades.y);

    Pixel result;
    if (glyph.kind == EMOJI) {
        result.color = float4(levels.rgb, 1);
        result.alpha = levels.a * seen;
        return result;
    }
    result.color = float4(color.rgb, 1);
    result.alpha = float4(coverage(glyph.kind, levels.rgb, color.rgb) * color.a * seen, 1);
    return result;
}
