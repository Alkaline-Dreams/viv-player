// The backgrounds that move with the music. This follows swirl.hlsl, which has
// the parameters and the liquid one. All of them are light on a dark color.

static const float TAU = 6.2831853;

float clock(int i) {
    return clocks[i].x;
}

// A cover's color as light: never too dark to see, never too garish.
float3 glow(float3 lab) {
    float l = 0.56 + 0.24 * lab.x;
    float2 ab = lab.yz * min(l / max(lab.x, 0.1), 1.7);
    ab *= min(1, 0.17 / max(length(ab), 1e-4));
    return max(to_linear(float3(l, ab)), 0);
}

// The cover's colors blended into a circle; `u` is how far around, from 0.
float3 around(float u) {
    float3 sum = 0;
    float total = 0;
    for (int i = 0; i < 6; i++) {
        float w = pow(0.5 + 0.5 * cos(TAU * (u - i / 6.0)), 7) + 1e-4;
        sum += glow(spots[i].xyz) * w;
        total += w;
    }
    return sum / total;
}

// The music's level from bass, 0, to treble, 1, without steps.
float level(float u) {
    float sum = 0, total = 0;
    for (int i = 0; i < BANDS; i++) {
        float d = u * (BANDS - 1) - i;
        float w = exp(-d * d * 1.1);
        sum += bands[i].x * w;
        total += w;
    }
    return sum / total;
}

// Keep it dark enough for white lyrics, however many lights overlap.
float3 tame(float3 light) {
    return light / (1 + dot(light, float3(0.2126, 0.7152, 0.0722)) / 0.27);
}

// Curtains of light, taller and brighter where the music is loud: bass in the
// middle, treble toward the sides.
float3 aurora(float2 p) {
    float3 sky = to_linear(night.xyz);
    float3 light = sky * (1.5 - 1.1 * p.y);
    for (int k = 0; k < 3; k++) {
        float x = p.x + 0.14 * sin(p.x * 2.1 + p.y * 1.3 + clock(k));
        float fold = 0.085 * sin(x * (2.3 + 0.6 * k) + clock(k + 1) + k * 2.1)
            + 0.035 * sin(x * (5.2 + k) - clock(k + 3) + k);
        float loud = level(saturate(abs(x + 0.18 * sin(clock(k + 2) + k * 2.0)) / aspect * 1.9));
        float up = 0.34 - 0.21 * k + fold - p.y;
        float tall = 0.10 + 0.30 * loud;
        float body = smoothstep(-0.035, 0.055, up) * exp(-max(up, 0) / tall * 1.9);
        // Rays bunch up where the curtain folds.
        float along = x + 0.11 * sin(x * 4.7 + clock(k + 2));
        float rays = 0.56 + 0.26 * sin(along * 17 + clock(k + 4) + k)
            + 0.18 * sin(along * 41 - clock(k + 1) * 2 + k * 4.0);
        float3 low = around(0.16 * k + 0.22 * x + 0.02);
        float3 high = around(0.16 * k + 0.22 * x + 0.36);
        float3 color = lerp(low, high, saturate(up / (tall * 1.5)));
        light += color * body * rays * (0.24 + 0.95 * loud);
        // What shines below the curtain, as if off haze.
        light += low * 0.045 * exp(-abs(up) * 7) * (0.5 + loud);
    }
    return light;
}

// Sheets of silk, one behind the other, each swelling with its part of the
// music: treble at the back, bass in front.
float3 waves(float2 p) {
    float3 light = to_linear(night.xyz) * (1.5 - p.y);
    for (int k = 0; k < 6; k++) {
        float loud = level(1 - k / 5.0);
        float swell = 0.026 + 0.085 * loud;
        float top = -0.25 + 0.125 * k
            + swell * sin(p.x * (2.2 + 0.35 * k) + clock(k) + k * 1.7)
            + swell * 0.5 * sin(p.x * (4.3 - 0.3 * k) - clock(k + 2) + k * 2.9)
            + 0.03 * sin(p.x * 1.1 + clock(k + 1));
        float under = p.y - top;
        float3 color = around(k / 6.0 + 0.07 * p.x + 0.04 * sin(clock(k)));
        // Light gathers along the crest and sinks into the fold below it.
        float crest = exp(-max(under, 0) * (9 - 3 * loud));
        float sheen = 0.8 + 0.2 * sin(p.x * 3.1 + under * 9 - clock(k + 1) + k);
        float3 sheet = color * (0.05 + (0.20 + 0.42 * loud) * crest * sheen);
        light = lerp(light, sheet, 0.9 * smoothstep(0, 0.02 + 0.004 * (5 - k), under));
        light += color * (0.03 + 0.10 * loud) * exp(-abs(under) * 17);
        light += color * (0.06 + 0.34 * loud) * exp(-abs(under - 0.012) * 75);
    }
    return light;
}

// Lights drifting upward, out of focus. Each glows with its part of the music.
float3 lanterns(float2 p) {
    float3 light = to_linear(night.xyz) * (1.2 + 1.2 * p.y);
    // The glow of everything that is out of sight below.
    light += around(0.12 * p.x + clock(0) / TAU) * 0.30 * (0.35 + level(0.1))
        * exp(-max(0.56 - p.y, 0) * 4.2);
    for (int i = 0; i < LIGHTS; i++) {
        float loud = bands[i % BANDS].x;
        float size = lights[i].z * (0.9 + 0.28 * loud);
        float far = length(p - lights[i].xy) / size;
        // Big ones are nearer, so softer at the edge.
        float soft = 0.22 + 1.6 * lights[i].z;
        float disc = 1 - smoothstep(1 - soft, 1 + soft, far);
        disc *= 0.62 + 0.38 * smoothstep(0.3, 0.95, far);
        float halo = exp(-far * far * 0.42);
        float bright = lights[i].w * (0.18 + 0.95 * loud);
        light += glow(spots[i % SPOTS].xyz) * bright * (0.62 * disc + 0.28 * halo);
    }
    return light;
}

// One background's color, ready for the screen.
float3 look(int style, float2 at) {
    float2 p = (at / pixels - 0.5) * float2(aspect, 1);
    float3 light = to_linear(night.xyz);
    if (style == 0) {
        return encode(to_linear(liquid(p, at)));
    } else if (style == 1) {
        light = tame(aurora(p));
    } else if (style == 2) {
        light = tame(waves(p));
    } else if (style == 3) {
        light = tame(lanterns(p));
    }
    return encode(light);
}

float4 pixel(float4 at : SV_Position) : SV_Target {
    float3 color = look(style, at.xy);
    if (style_mix < 1) {
        color = lerp(look(style_from, at.xy), color, style_mix);
    }
    // Speckle by less than one step, so slow blends don't show bands.
    float speckle = frac(52.9829189 * frac(dot(floor(at.xy), float2(0.06711056, 0.00583715))));
    return float4(color + (speckle - 0.5) / 255, 1);
}
