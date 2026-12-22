// The liquid background of the Lyrics view, and what every background shares;
// the rest are in visuals.hlsl.

static const int SPOTS = 18;
static const int RIPPLES = 4;
static const int BANDS = 8;
static const int LIGHTS = 56;
static const int ORBS = 4;

cbuffer Params : register(b0) {
    float4 spots[SPOTS];     // Oklab color
    float4 glows[SPOTS];     // linear RGB from glow(spots[i])
    float4 places[SPOTS];    // x, y
    float4 slants[RIPPLES];  // sin, cos, tightness, push
    float4 phases[RIPPLES];  // across, down
    float4 bands[BANDS];     // how loud, from bass to treble
    float4 lights[LIGHTS];   // x, y, size, brightness
    float4 clocks[BANDS];    // each from 0 to 2 pi, at its own speed
    float4 night;            // Oklab color behind the lights
    float aspect;
    float softness;
    float sheen;
    float style_mix;         // how far from `style_from` to `style`
    float2 pixels;
    int style_from;          // -1 is just the color behind the lights
    int style;
    float seconds;           // of movement so far
    float scale;             // pixels on the window per pixel of the view
    float2 unused;
    float4 orbs[ORBS];       // x, y, how wide, how blurred
    float4 orb_colors[ORBS]; // sRGB, how opaque
};

// Where it goes on the window. Given by GPUI.
cbuffer Placement : register(b1) {
    float2 origin;
    float2 extent;
    float opacity;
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

// How high the surface stands at an already-stirred point `q`. It folds along
// with the colors, so that light runs down the same currents.
// `phases` wrap at 2 pi, so only whole multiples of them can be used, or the
// picture would jump.
float height_at(float2 q) {
    q += 0.22 * sin(q.yx * 2.6 + float2(phases[0].x, -phases[1].y));
    float swell = sin(q.x * 2.7 + q.y * 1.7 + phases[0].y)
        + 0.6 * sin(q.y * 3.6 - q.x * 2.1 - phases[1].x);
    // Rounded crests with a crease between them, like thick paint.
    float fold = sin(q.x * 3.1 - q.y * 2.3 + phases[2].x);
    return 0.42 * swell + 0.40 * sqrt(fold * fold + 0.09);
}

float3 to_linear(float3 lab) {
    float3 lms = float3(
        lab.x + 0.39633778 * lab.y + 0.21580376 * lab.z,
        lab.x - 0.105561346 * lab.y - 0.06385417 * lab.z,
        lab.x - 0.08948418 * lab.y - 1.2914855 * lab.z);
    lms = lms * lms * lms;
    return float3(
        4.0767417 * lms.x - 3.3077116 * lms.y + 0.23096994 * lms.z,
        -1.268438 * lms.x + 2.6097574 * lms.y - 0.3413194 * lms.z,
        -0.0041960863 * lms.x - 0.7034186 * lms.y + 1.7076147 * lms.z);
}

// How much of the light of a blurred disc gets as far as `far` from its middle.
// The same way that GPUI blurs shadows.
float erf_near(float x) {
    x = clamp(x, -10, 10) * 1.1283792;
    float x2 = x * x;
    x += (0.24295 + (0.03395 + 0.0104 * x2) * x2) * (x * x2);
    return x / sqrt(1 + x * x);
}
float blurred_disc(float far, float wide, float blur) {
    float sharp = 1 / (max(blur, 1e-6) * 1.4142136);
    float peak = 0.5 * erf_near(sharp * 0.375 * wide);
    return peak * (erf_near(sharp * (far + 0.5 * wide)) - erf_near(sharp * (far - 0.5 * wide)));
}

// Soft glows that drift about over the liquid, for depth.
float3 add_orbs(float3 color, float2 p) {
    for (int i = 0; i < ORBS; i++) {
        float there = blurred_disc(length(p - orbs[i].xy), orbs[i].z, orbs[i].w);
        color = lerp(color, orb_colors[i].rgb, orb_colors[i].a * there);
    }
    return color;
}

float3 encode(float3 light) {
    float3 c = saturate(light);
    return c <= 0.0031308 ? c * 12.92 : 1.055 * pow(c, 1 / 2.4) - 0.055;
}

// The color at `p`, which is `at` in pixels.
float3 liquid(float2 p, float2 at) {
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
        float h = height_at(q);
        float2 slope = float2(
            height_at(stir(p + float2(e, 0))) - h,
            height_at(stir(p + float2(0, e))) - h
        ) / e;
        float3 normal = normalize(float3(-slope * 0.20, 1));
        // Key light + glossy wet-liquid specular + opposing rim reflection.
        float lit = dot(normal, normalize(float3(-0.45, -0.58, 0.68))) - 0.64;
        float3 key_half = normalize(float3(-0.30, -0.40, 0.86));
        float kh = saturate(dot(normal, key_half));
        float kh2 = kh * kh;
        float kh4 = kh2 * kh2;
        float satin = kh4 * kh4 * kh2; // kh^10
        float kh20 = satin * satin;
        float glint = kh20 * kh20 * kh4 * kh; // kh^45
        float rh = saturate(dot(normal, normalize(float3(0.46, 0.50, 0.73))));
        float rh2 = rh * rh;
        float rh4 = rh2 * rh2;
        float rh8 = rh4 * rh4;
        float rim = rh8 * rh8 * rh2; // rh^18
        // Liquid fold depth: crests catch soft caustic light, troughs deepen.
        float fold = h * 0.036;
        float light = lab.x * 0.38 * lit + 0.04 * satin + 0.08 * glint + 0.048 * rim + fold;
        // Bright colors have little room left before white lyrics get lost.
        light *= light > 0 ? saturate((0.62 - lab.x) / 0.22) : 1;
        lab.x += sheen * light;
        // Enrich jewel color in liquid troughs, subtly desaturate bright wet glints.
        lab.yz *= 1 + sheen * (0.12 * saturate(-lit) - 0.14 * glint);

        // Gentle radial vignette to frame the lyrics with atmospheric depth.
        float2 uv = (at / pixels - 0.5) * 2.0;
        float vig = smoothstep(0.45, 1.45, length(uv));
        lab.x *= 1.0 - sheen * 0.22 * vig;
    }
    return lab;
}

