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

struct Glyph {
    float2 origin;   // on the window
    float2 size;
    int2 tile;       // in the texture
    uint kind;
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
    corner.at = on_window(at);
    corner.local = local;
    corner.glyph = n;
    corner.clipped = clipped_at(at);
    return corner;
}

Pixel pixel(Corner corner) {
    Glyph glyph = glyphs[corner.glyph];
    // Blend the two rows that this pixel is between.
    float row = corner.local.y - 0.5;
    int2 at = int2(floor(corner.local.x), floor(row));
    float4 there = lerp(
        texel(glyph.tile, glyph.size, at),
        texel(glyph.tile, glyph.size, at + int2(0, 1)),
        row - floor(row)
    );

    Pixel result;
    if (glyph.kind == EMOJI) {
        result.color = float4(there.rgb, 1);
        result.alpha = there.a * glyph.seen * opacity;
        return result;
    }

    // Letters that lean out of their space are lit along with it.
    float along = clamp(corner.at.x / scale + glyph.row_shift, glyph.start, glyph.end);
    float strength = saturate((soft.y - along) / max(soft.y - soft.x, 1e-3));

    float3 cover = coverage(glyph.kind, there.rgb, color.rgb);
    result.color = float4(color.rgb, 1);
    result.alpha = float4(cover * lerp(unlit, lit, strength) * glyph.seen * opacity, 1);
    return result;
}
