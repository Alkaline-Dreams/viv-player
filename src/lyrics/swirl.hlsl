// The liquid background of the Lyrics view. `draw_swirl` in backdrop.rs does
// the same without a graphics card, minus the sheen; keep the two in step.

static const int SPOTS = 18;
static const int RIPPLES = 4;

cbuffer Params : register(b0) {
    float4 spots[SPOTS];     // Oklab color
    float4 places[SPOTS];    // x, y
    float4 slants[RIPPLES];  // sin, cos, tightness, push
    float4 phases[RIPPLES];  // across, down
    float aspect;
    float softness;
    float sheen;
    float unused;
    float2 pixels;
};

float4 vertex(uint id : SV_VertexID) : SV_Position {
    // One triangle that covers the whole image. Clockwise, or it is skipped.
    return float4(id == 2 ? 3 : -1, id == 1 ? 3 : -1, 0, 1);
}

// Where the color at `p` comes from, after every ripple has pushed it about.
float2 stir(float2 p) {
    for (int i = 0; i < RIPPLES; i++) {
        float s = slants[i].x, c = slants[i].y, tight = slants[i].z;
        float2 q = float2(p.x * c + p.y * s, p.y * c - p.x * s);
        float2 d = slants[i].w * sin(q.yx * tight + phases[i].xy);
        p += float2(d.x * c - d.y * s, d.x * s + d.y * c);
    }
    return p;
}

// How high the surface stands, to catch the light.
float height(float2 p) {
    float2 q = stir(p);
    return sin(q.x * 4.3 + 0.7) * sin(q.y * 4.9 + 1.9);
}

float3 to_srgb(float3 lab) {
    float3 lms = float3(
        lab.x + 0.39633778 * lab.y + 0.21580376 * lab.z,
        lab.x - 0.105561346 * lab.y - 0.06385417 * lab.z,
        lab.x - 0.08948418 * lab.y - 1.2914855 * lab.z);
    lms = lms * lms * lms;
    float3 c = saturate(float3(
        4.0767417 * lms.x - 3.3077116 * lms.y + 0.23096994 * lms.z,
        -1.268438 * lms.x + 2.6097574 * lms.y - 0.3413194 * lms.z,
        -0.0041960863 * lms.x - 0.7034186 * lms.y + 1.7076147 * lms.z));
    return c <= 0.0031308 ? c * 12.92 : 1.055 * pow(c, 1 / 2.4) - 0.055;
}

float4 pixel(float4 at : SV_Position) : SV_Target {
    float2 p = (at.xy / pixels - 0.5) * float2(aspect, 1);
    float2 q = stir(p);
    float3 sum = 0;
    float total = 1e-9;
    for (int i = 0; i < SPOTS; i++) {
        float2 d = q - places[i].xy;
        float w = softness / (softness + dot(d, d));
        w *= w;
        w *= w;
        sum += spots[i].xyz * w;
        total += w;
    }
    float3 lab = sum / total;

    if (sheen > 0) {
        const float e = 0.006;
        float h = height(p);
        float2 slope = float2(height(p + float2(e, 0)) - h, height(p + float2(0, e)) - h) / e;
        float3 normal = normalize(float3(-slope * 0.11, 1));
        // Lit from the upper left: soft shading, and a highlight on top.
        float lit = dot(normal, normalize(float3(-0.5, -0.65, 0.75))) - 0.67;
        float shine = pow(saturate(dot(normal, normalize(float3(-0.30, -0.40, 0.88)))), 36);
        float light = lab.x * 0.30 * lit + 0.055 * shine;
        // Bright colors have little room left before white lyrics get lost.
        light *= light > 0 ? saturate((0.64 - lab.x) / 0.2) : 1;
        lab.x += sheen * light;
        lab.yz *= 1 - sheen * 0.12 * shine;
    }

    // Speckle by less than one step, so slow blends don't show bands.
    float speckle = frac(52.9829189 * frac(dot(floor(at.xy), float2(0.06711056, 0.00583715))));
    return float4(to_srgb(lab) + (speckle - 0.5) / 255, 1);
}
