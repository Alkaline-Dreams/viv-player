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

// Flowing liquid surface elevation driven by a doubly-warped eddy field.
// Note: `phases[i]` wraps modulo 2*pi, so every trig term must use an integer
// multiple of `phases[i]` to stay seamless across wraps.
float height(float2 p) {
    float2 q = stir(p);
    // Secondary curl-like warp so surface ripples bend around the liquid currents.
    float2 eddy = float2(
        sin(q.y * 2.5 + phases[0].x),
        cos(q.x * 2.3 - phases[1].y)
    ) * 0.26;
    float2 r = q + eddy;
    float f1 = sin(r.x * 2.3 + r.y * 1.5 + phases[0].y);
    float f2 = sin(-r.x * 1.6 + r.y * 2.8 - phases[1].x) * 0.65;
    float f3 = cos((r.x - r.y * 0.7) * 3.9 + phases[2].x) * 0.35;
    return (f1 + f2 + f3) * 0.58;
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
        const float e = 0.011;
        float h = height(p);
        float2 slope = float2(height(p + float2(e, 0)) - h, height(p + float2(0, e)) - h) / e;
        float3 normal = normalize(float3(-slope * 0.22, 1));
        // Key light + glossy wet-liquid specular + opposing rim reflection.
        float lit = dot(normal, normalize(float3(-0.45, -0.58, 0.68))) - 0.64;
        float3 key_half = normalize(float3(-0.30, -0.40, 0.86));
        float satin = pow(saturate(dot(normal, key_half)), 10);
        float glint = pow(saturate(dot(normal, key_half)), 38);
        float rim = pow(saturate(dot(normal, normalize(float3(0.46, 0.50, 0.73)))), 18);
        // Liquid fold depth: crests catch soft caustic light, troughs deepen.
        float fold = h * 0.036;
        float light = lab.x * 0.38 * lit + 0.055 * satin + 0.135 * glint + 0.048 * rim + fold;
        // Bright colors have little room left before white lyrics get lost.
        light *= light > 0 ? saturate((0.62 - lab.x) / 0.22) : 1;
        lab.x += sheen * light;
        // Enrich jewel color in liquid troughs, subtly desaturate bright wet glints.
        lab.yz *= 1 + sheen * (0.12 * saturate(-lit) - 0.14 * glint);

        // Gentle radial vignette to frame the lyrics with atmospheric depth.
        float2 uv = (at.xy / pixels - 0.5) * 2.0;
        float vig = smoothstep(0.45, 1.45, length(uv));
        lab.x *= 1.0 - sheen * 0.22 * vig;
    }

    // Speckle by less than one step, so slow blends don't show bands.
    float speckle = frac(52.9829189 * frac(dot(floor(at.xy), float2(0.06711056, 0.00583715))));
    return float4(to_srgb(lab) + (speckle - 0.5) / 255, 1);
}
