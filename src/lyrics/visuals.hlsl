// The backgrounds that move with the music. This follows swirl.hlsl, which has
// the parameters and the liquid one. All of them are light on a dark color.

static const float TAU = 6.2831853;

float clock(int i) {
    return clocks[i].x;
}

float w7(float x) {
    float x2 = x * x;
    return x2 * x2 * x2 * x + 1e-4;
}

// The cover's colors blended into a circle; `u` is how far around, from 0.
float3 around(float u) {
    float su, cu;
    sincos(TAU * u, su, cu);
    // cos(a - i * pi/3) for i = 0..5 from a single sincos.
    float c0 = cu;
    float c1 = 0.5 * cu + 0.8660254 * su;
    float c2 = -0.5 * cu + 0.8660254 * su;
    float w0 = w7(0.5 + 0.5 * c0);
    float w1 = w7(0.5 + 0.5 * c1);
    float w2 = w7(0.5 + 0.5 * c2);
    float w3 = w7(0.5 - 0.5 * c0);
    float w4 = w7(0.5 - 0.5 * c1);
    float w5 = w7(0.5 - 0.5 * c2);
    float3 sum = glows[0].xyz * w0 + glows[1].xyz * w1 + glows[2].xyz * w2
        + glows[3].xyz * w3 + glows[4].xyz * w4 + glows[5].xyz * w5;
    return sum / (w0 + w1 + w2 + w3 + w4 + w5);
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

// Where a clock's hand points. Moving noise about by it never jumps.
float2 hand(int i) {
    return float2(cos(clock(i)), sin(clock(i)));
}

float hash(int2 cell) {
    uint n = (uint)cell.x * 1597334677u ^ (uint)cell.y * 3812015801u;
    n = (n ^ (n >> 15)) * 2246822519u;
    n = (n ^ (n >> 13)) * 3266489917u;
    return (n ^ (n >> 16)) / 4294967295.0;
}

// Smooth random hills, from 0 to 1.
float noise(float2 p) {
    int2 cell = (int2)floor(p);
    float2 f = p - floor(p);
    f = f * f * f * (f * (f * 6 - 15) + 10);
    return lerp(
        lerp(hash(cell), hash(cell + int2(1, 0)), f.x),
        lerp(hash(cell + int2(0, 1)), hash(cell + int2(1, 1)), f.x), f.y);
}

// And with ever smaller hills on top.
float clouds(float2 p) {
    float sum = 0, size = 0.5;
    for (int i = 0; i < 5; i++) {
        sum += noise(p) * size;
        p = float2(0.8 * p.x - 0.6 * p.y, 0.6 * p.x + 0.8 * p.y) * 2.03 + 17.3;
        size *= 0.5;
    }
    return sum / 0.97;
}

// Curtains of light hanging in the sky, seen from below: each is a winding line
// drawn on the sky, stretched upward into rays. The line lights up where its
// part of the music is loud.
float3 aurora(float2 p) {
    static const int STEPS = 64;
    float3 light = to_linear(night.xyz) * (1.5 - 1.1 * p.y);
    // How steeply up this pixel looks. Low ones see far away.
    float up = 0.92 - 0.78 * p.y;
    float2 h0 = hand(0) * 0.5;
    float2 h1 = hand(1) * 0.5;
    float s4_0 = 0.8 * sin(clock(4));
    float s4_1 = 0.8 * sin(clock(5));
    float h5y = hand(5).y * 0.6;
    float c6 = clock(6) / TAU;
    float3 sum = 0;
    for (int i = 0; i < STEPS; i++) {
        float rise = (i + 0.5) / STEPS;
        float far = (1 + 1.1 * rise) / up;
        float across = p.x * far;
        float rise_fade = smoothstep(0, 0.04, rise) * (1 - smoothstep(0.7, 1, rise));
        for (int k = 0; k < 2; k++) {
            // Folds that slide along the line and bunch it up.
            float x = across + 0.30 * sin(far * 3.4 + clock(k) + k * 2.0);
            float line_at = 1.10 + 0.50 * k
                + 0.24 * sin(x * (1.6 - 0.3 * k) + clock(k + 1) + k * 2.4)
                + 0.12 * sin(x * (3.7 - 0.7 * k) - clock(k + 3) + k)
                + 0.035 * sin(x * 8.3 + clock(k + 2) + k * 4.0);
            float off = (far - line_at) / (0.028 + 0.009 * k);
            float off2 = off * off;
            if (off2 > 12.0) {
                continue;
            }
            float lit = exp(-off2);
            float2 hk = k == 0 ? h0 : h1;
            float patch = noise(float2(x * 1.3 + hk.x, k * 9 + hk.y));
            float loud = level(patch);
            float fine = noise(float2(x * 15 + (k == 0 ? s4_0 : s4_1), k * 5 + 3 + h5y));
            // Parts of the line are hardly there at all.
            float rays = (0.12 + 0.88 * smoothstep(0.28, 0.56, patch)) * (0.45 + 0.9 * fine * fine);
            // Bright along the hem, then fading, slower where it's loud.
            float fade = rise_fade * exp(-rise * (9.0 - 4.2 * loud - 2.6 * fine));
            float3 color = around(0.30 * k + 0.10 * x + 0.62 * rise + c6);
            sum += color * lit * rays * fade * (0.30 + 1.15 * loud);
        }
    }
    return light + sum * (26.0 / STEPS);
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
        light = lerp(light, sheet, 0.9 * smoothstep(0, 0.012 + 0.003 * (5 - k), under));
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
        // Wider screens have more of them.
        if (lights[i].w <= 0) {
            continue;
        }
        float loud = bands[i % BANDS].x;
        float size = lights[i].z * (0.9 + 0.28 * loud);
        float2 d = (p - lights[i].xy) / size;
        float far2 = dot(d, d);
        if (far2 > 22.0) {
            continue;
        }
        float far = sqrt(far2);
        // Big ones are nearer, so softer at the edge.
        float soft = 0.22 + 2.4 * lights[i].z;
        float disc = 1 - smoothstep(1 - soft, 1 + soft, far);
        disc *= 0.78 + 0.22 * smoothstep(0.2, 0.9, far);
        float halo = exp(-far2 * 0.42);
        float bright = lights[i].w * (0.18 + 0.95 * loud);
        light += glows[i % SPOTS].xyz * bright * (0.62 * disc + 0.28 * halo);
    }
    return light;
}

// Clouds of glowing dust, which shines where its part of the music is loud. The
// stars are drawn over it at full size: see `add_stars`.
float3 nebula(float2 p) {
    float2 q = p * 1.7 + 3;
    float2 bend = float2(clouds(q + hand(0) * 0.25), clouds(q + 5.2 + hand(1) * 0.25));
    float2 r = q + 1.5 * (bend - 0.5);
    float dust = clouds(r * 1.25 + hand(2) * 0.2);
    float shade = clouds(r * 2.1 + 9.7 + hand(3) * 0.2);
    float loud = level(saturate(bend.x * 2.2 - 0.6));
    float thick = smoothstep(0.39, 0.72, dust);
    float3 color = around(bend.y * 1.3 + 0.25 * dust + clock(4) / TAU);
    float3 light = to_linear(night.xyz) * 0.8;
    light += color * thick * (0.16 + 0.75 * loud) * (0.35 + 1.1 * shade);
    // The densest parts glow from within.
    float t2 = thick * thick;
    light += color * (t2 * t2) * (0.10 + 0.8 * loud);
    return light;
}

// Lay a huge flower's petals over `light`. They sit in rings around `heart`,
// every ring covering the start of the one outside it, and each ring is as much
// bigger as the last one was, so it can keep opening forever. `opened` goes from
// 0 to 1 and starts over without a jump. Petals end around `reach` from the heart.
float3 blossom(
    float3 light, float2 p, float2 heart, float count, float tight, float curl,
    float opened, float hue, float reach
) {
    static const int LAYERS = 4;
    float2 to = p - heart;
    float out_by = log(length(to) + 1e-4) * tight;
    float around_by = atan2(to.y, to.x) / TAU * count + curl * out_by;
    // Every other ring is turned by half a petal, so it repeats after two.
    float ring = out_by - opened * 2;
    for (int i = LAYERS - 1; i >= 0; i--) {
        // From the petals at the back to the ones in front. A petal starts at
        // its own ring and reaches over the next ones.
        float start = floor(ring) - (LAYERS - 1 - i);
        float turned = around_by + 0.5 * fmod(abs(start), 2);
        float side = turned - floor(turned) - 0.5;
        // Where the petal is, rather than this pixel, so it has one color.
        float middle = start + opened * 2;
        // The last ones shrink back under the others.
        float grown = 1 - smoothstep(tight * 0.5 + reach, tight * 0.5 + reach + 2, middle);
        float along = (ring - start) / LAYERS / lerp(0.2, 1, grown);
        float angle = (floor(turned) + 0.5 - 0.5 * fmod(abs(start), 2) - curl * out_by) / count * TAU;
        float loud = level(0.5 + 0.5 * sin(angle * 2 + middle * 0.9));

        // Narrow where it starts, then wide, with a round tip.
        float tip = saturate((along - 0.46) / (0.49 + 0.05 * loud));
        float wide = lerp(0.26, 0.47, smoothstep(0, 0.55, along)) * pow(saturate(1 - pow(tip, 1.8)), 0.66);
        float across = abs(side) / max(wide, 1e-3);
        // It casts a soft shadow on what is under it.
        float shade = (1 - smoothstep(0.8, 1.35, across)) * smoothstep(1.02, 0.85, along);
        float shown = smoothstep(0, 0.1, grown);
        light *= 1 - 0.60 * shade * shown;

        float3 color = around(hue + 0.10 * middle + 0.10 * sin(angle) + 0.13 * along);
        float bright = 0.05 + 0.95 * pow(smoothstep(0.08, 1.0, along), 1.35);
        // Faint veins fan out from where it starts.
        bright *= 1 - 0.13 * (0.5 + 0.5 * cos(across * 15)) * smoothstep(0.95, 0.5, along);
        // It arches, so it's lightest along the middle and at the very rim.
        bright *= 1 - 0.42 * across * across;
        bright += 0.16 * smoothstep(0.55, 0.95, across) * along;
        float there = (1 - smoothstep(0.85, 1.0, across)) * smoothstep(0.01, 0.06, wide) * shown;
        light = lerp(light, color * bright * (0.16 + 0.85 * loud), there);
    }
    return light;
}

// Two huge flowers up close, opening slowly. Their hearts are out of view. Every
// petal lights up with its part of the music.
float3 bloom(float2 p) {
    float3 light = to_linear(night.xyz) * 0.8;
    float2 sway = 0.03 * hand(1);
    light = blossom(light, p, float2(-0.62 * aspect, -0.74) + sway,
        19, 4.9, 0.12, clock(0) / TAU, clock(6) / TAU, 9);
    return blossom(light, p, float2(0.60 * aspect, 0.86) - sway,
        17, 4.5, -0.15, clock(2) / TAU, clock(6) / TAU + 0.4, -2.6);
}
// Bundles of fine glowing threads that twist as they cross the view. They spread
// out and swing further where the music is loud: bass at the left, treble at the
// right.
float3 ribbons(float2 p) {
    static const int THREADS = 11;
    float along = p.x / aspect + 0.5;
    float c5 = clock(5) / TAU;
    float3 light = to_linear(night.xyz) * (1.25 - 0.9 * abs(p.y));
    for (int k = 0; k < 3; k++) {
        float loud = level(saturate(along + 0.10 * sin(clock(k + 4) + k * 2.0)));
        float swing = 0.07 + 0.13 * loud;
        float middle = 0.17 * (k - 1)
            + swing * sin(p.x * (2.0 + 0.5 * k) + clock(k) + k * 2.2)
            + 0.05 * sin(p.x * 1.2 - clock(k + 2) + k);
        float twist = p.x * (1.7 + 0.4 * k) - clock(k + 3) + k * 1.3;
        float3 bundle = 0;
        for (int j = 0; j < THREADS; j++) {
            float t = j / (THREADS - 1.0) * 2 - 1;
            // Turning over, a ribbon looks narrow, then wide again.
            float y = middle + (0.03 + 0.12 * loud) * t * sin(twist + t * 0.9)
                + 0.014 * sin(p.x * 5.3 + clock(k + 1) + j * 0.5);
            float d = abs(p.y - y);
            if (d > 0.75) {
                continue;
            }
            float thread = 0.55 * exp(-d * d * 60000) + 0.18 * exp(-d * 75) + 0.07 * exp(-d * 16);
            bundle += around(0.28 * k + 0.16 * along + 0.07 * t + c5) * thread
                * (1 - 0.55 * t * t);
        }
        light += bundle * (0.10 + 0.62 * loud);
    }
    return light;
}
// Rows of stage lights swinging through haze, each with its part of the music.
// Thirteen of them across a 16:9 screen, as far apart on a wider one, which
// has more.
float3 spotlights(float2 p) {
    static const float WIDE = 16.0 / 9;
    static const int MOST = 31;
    float gap = 1.2 * min(aspect, WIDE) / 13;
    int lamps = min(MOST, 2 * (int)round(0.6 * max(aspect, WIDE) * 13 / (1.2 * WIDE) - 0.5) + 1);
    float3 light = to_linear(night.xyz) * (0.9 + 0.7 * (p.y + 0.5));
    float haze = 0.55 + 0.9 * clouds(p * float2(1.8, 2.4) + hand(0) * 0.4 + 6);
    for (int n = 0; n < MOST; n++) {
        if (n >= lamps) {
            break;
        }
        // Counted so the middle thirteen are 0 to 12 on any screen.
        int i = n - lamps / 2 + 6;
        int at = i + 8 * 4;
        // Every other one hangs further back: thinner and dimmer.
        bool back = at % 2 == 1;
        float loud = bands[(at * 5) % BANDS].x;
        float side = (i + 0.5) / 13 * 2 - 1;
        float2 lamp = float2((i - 6) * gap, back ? -0.58 : -0.66);
        // Neighbors swing apart and cross over again; the outer ones lean in.
        float lean = -0.30 * clamp(side, -1, 1) + 0.46 * sin(clock(at % BANDS) + i * 2.4);
        float2 aim = normalize(float2(lean, 1));
        float2 to = p - lamp;
        float along = max(dot(to, aim), 0);
        float aside = abs(to.x * aim.y - to.y * aim.x);
        float wide = (0.012 + along * (0.070 + 0.035 * loud)) * (back ? 0.6 : 1);
        float ratio = aside / wide;
        float beam = exp(-ratio * ratio * 1.8) * 0.82 + exp(-ratio * 2.6) * 0.2;
        float dim = smoothstep(0, 0.1, along) / (0.45 + 2.0 * along * along);
        float3 color = around(i / 13.0 * 2);
        light += color * beam * dim * haze * (0.05 + 0.72 * loud) * (back ? 0.6 : 1);
        // The lamp itself.
        light += lerp(color, 1, 0.3) * exp(-dot(to, to) * 700) * (0.1 + 0.9 * loud);
    }
    // What lands on the floor.
    light += around(0.2 * p.x + clock(5) / TAU) * exp(-(0.5 - p.y) * 7) * (0.04 + 0.20 * level(0.1));
    return light;
}
// One background's color, ready for the screen.
float3 look(int style, float2 at) {
    float2 p = (at / pixels - 0.5) * float2(aspect, 1);
    float3 light = to_linear(night.xyz);
    if (style == 0) {
        return add_orbs(encode(to_linear(liquid(p, at))), p);
    } else if (style == 1) {
        light = tame(aurora(p));
    } else if (style == 2) {
        light = tame(waves(p));
    } else if (style == 3) {
        light = tame(lanterns(p));
    } else if (style == 4) {
        light = tame(nebula(p));
    } else if (style == 5) {
        light = tame(bloom(p));
    } else if (style == 6) {
        light = tame(ribbons(p));
    } else if (style == 7) {
        light = tame(spotlights(p));
    }
    return encode(light);
}

float4 pixel(float4 at : SV_Position) : SV_Target {
    float3 color = look(style, at.xy);
    if (style_mix < 1) {
        color = lerp(look(style_from, at.xy), color, style_mix);
    }
    return float4(color, 1);
}

// What `pixel` drew, for `window`.
Texture2D<float4> drawn : register(t0);
SamplerState blended : register(s0);

// The image at `at` of its pixels, enlarged along a smooth curve through them
// instead of straight lines, which looks blurred.
float3 enlarged(float2 at) {
    static const float CRISP = 0.6;
    float2 middle = floor(at - 0.5) + 0.5;
    float2 f = at - middle;
    float2 w0 = CRISP * f * (f * (2 - f) - 1);
    float2 w1 = 1 + f * f * ((CRISP - 3) + (2 - CRISP) * f);
    float2 w3 = CRISP * f * f * (f - 1);
    float2 w2 = 1 - w0 - w1 - w3;
    // The two in the middle are read at once, by where the light between them
    // falls.
    float2 inner = w1 + w2;
    float2 a = (middle - 1) / pixels;
    float2 b = (middle + w2 / inner) / pixels;
    float2 c = (middle + 2) / pixels;
    float3 sum =
        (drawn.SampleLevel(blended, float2(a.x, a.y), 0).rgb * w0.x
            + drawn.SampleLevel(blended, float2(b.x, a.y), 0).rgb * inner.x
            + drawn.SampleLevel(blended, float2(c.x, a.y), 0).rgb * w3.x) * w0.y
        + (drawn.SampleLevel(blended, float2(a.x, b.y), 0).rgb * w0.x
            + drawn.SampleLevel(blended, float2(b.x, b.y), 0).rgb * inner.x
            + drawn.SampleLevel(blended, float2(c.x, b.y), 0).rgb * w3.x) * inner.y
        + (drawn.SampleLevel(blended, float2(a.x, c.y), 0).rgb * w0.x
            + drawn.SampleLevel(blended, float2(b.x, c.y), 0).rgb * inner.x
            + drawn.SampleLevel(blended, float2(c.x, c.y), 0).rgb * w3.x) * w3.y;
    return saturate(sum);
}

float chance(int2 cell, int salt) {
    return hash(cell + salt * int2(131, 57));
}

// Stars behind the nebula's dust, one in most cells of a grid, as sharp as the
// window can show. `seen` is how much of them to show.
float3 add_stars(float3 color, float2 uv, float seen) {
    static const int2 CELLS = int2(29, 17);
    float treble = bands[BANDS - 1].x;
    int2 first = (int2)floor(uv * CELLS - 0.5);
    float cell_side = min(extent.x / CELLS.x, extent.y / CELLS.y) / scale;
    for (int n = 0; n < 4; n++) {
        int2 cell = first + int2(n % 2, n / 2);
        if (any(cell < 0) || any(cell >= CELLS) || chance(cell, 0) > 0.77) {
            continue;
        }
        float2 star = (cell + float2(chance(cell, 1), chance(cell, 2))) / CELLS;
        float far = length((uv - star) * extent) / scale;
        float big = pow(chance(cell, 3), 9);
        float wide = 1.3 + 1.7 * big;
        // Only a few have a glow around them.
        float blur = min(5 + 4 * treble, 0.2 * cell_side);
        if (far > (big > 0.35 ? 3 * blur + 2 : 3)) {
            continue;
        }
        // It hides where there's dust in front of it.
        float3 dust = drawn.SampleLevel(blended, star, 0).rgb;
        float clear = 1 - smoothstep(0.094, 0.369, max(dust.r, max(dust.g, dust.b)));
        float twinkle = 0.75 + 0.25 * sin(seconds * (1.1 + 2 * chance(cell, 4)) + chance(cell, 5) * 40);
        float bright = saturate((0.25 + 0.55 * chance(cell, 6) + 0.6 * big)
            * (0.75 + 0.5 * treble) * twinkle * clear * seen);
        float3 tint = chance(cell, 7) < 0.5 ? float3(0.875, 0.910, 1) : float3(1, 0.945, 0.878);
        if (big > 0.35) {
            color = lerp(color, tint, bright * 0.45 * blurred_disc(far, wide + 1, blur));
        }
        color = lerp(color, tint, bright * saturate(0.5 + (0.5 * wide - far) * scale));
    }
    return color;
}

// How much of one background there is, part way through a change or not.
float share(int of) {
    return (style == of ? style_mix : 0) + (style_from == of ? 1 - style_mix : 0);
}

// The image on the window, at the window's own size.
float4 window(float4 at : SV_Position) : SV_Target {
    float2 uv = (at.xy - origin) / extent;
    float3 color = enlarged(uv * pixels);
    float seen = share(4);
    if (seen > 0) {
        color = add_stars(color, uv, seen);
    }
    // Speckle by less than one step, so slow blends don't show bands.
    float speckle = frac(52.9829189 * frac(dot(floor(at.xy), float2(0.06711056, 0.00583715))));
    return float4(color + (speckle - 0.5) / 255, opacity);
}
