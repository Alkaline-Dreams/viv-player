// WGSL port of swirl.hlsl + visuals.hlsl for WGPU / Vulkan (Android & cross-platform).
// All 8 moving backgrounds (Liquid, Aurora, Waves, Lanterns, Nebula + Stars, Bloom,
// Ribbons, Spotlights) plus bicubic upscaling and anti-banding dither.

const SPOTS: i32 = 18;
const RIPPLES: i32 = 4;
const BANDS: i32 = 8;
const LIGHTS: i32 = 56;
const ORBS: i32 = 4;
const TAU: f32 = 6.2831853;

struct Params {
    spots: array<vec4<f32>, 18>,      // Oklab color
    glows: array<vec4<f32>, 18>,      // linear RGB from glow(spots[i])
    places: array<vec4<f32>, 18>,     // x, y
    slants: array<vec4<f32>, 4>,      // sin, cos, tightness, push
    phases: array<vec4<f32>, 4>,      // across, down
    bands: array<vec4<f32>, 8>,       // how loud, from bass to treble
    lights: array<vec4<f32>, 56>,     // x, y, size, brightness
    clocks: array<vec4<f32>, 8>,      // each from 0 to 2 pi, at its own speed
    night: vec4<f32>,                 // Oklab color behind the lights
    aspect: f32,
    softness: f32,
    sheen: f32,
    style_mix: f32,                   // how far from `style_from` to `style`
    pixels: vec2<f32>,
    style_from: i32,                  // -1 is just the color behind the lights
    style: i32,
    seconds: f32,                     // of movement so far
    scale: f32,                       // pixels on the window per pixel of the view
    unused: vec2<f32>,
    orbs: array<vec4<f32>, 4>,        // x, y, how wide, how blurred
    orb_colors: array<vec4<f32>, 4>,  // sRGB, how opaque
}

struct Placement {
    origin: vec2<f32>,
    extent: vec2<f32>,
    opacity: f32,
    _pad0: f32,
    _pad1: vec2<f32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<uniform> placement: Placement;
@group(0) @binding(2) var drawn: texture_2d<f32>;
@group(0) @binding(3) var blended: sampler;

@vertex
fn vertex(@builtin(vertex_index) id: u32) -> @builtin(position) vec4<f32> {
    let x = select(-1.0, 3.0, id == 2u);
    let y = select(-1.0, 3.0, id == 1u);
    return vec4<f32>(x, y, 0.0, 1.0);
}

// Where the color at `p` comes from, after every ripple has pushed it about.
fn stir(p_in: vec2<f32>) -> vec2<f32> {
    var p = p_in;
    for (var i: i32 = 0; i < RIPPLES; i = i + 1) {
        let s = params.slants[i].x;
        let c = params.slants[i].y;
        let tight = params.slants[i].z;
        let q = vec2<f32>(p.x * c + p.y * s, p.y * c - p.x * s);
        let d = params.slants[i].w * sin(q.yx * tight + params.phases[i].xy);
        p = p + vec2<f32>(d.x * c - d.y * s, d.x * s + d.y * c);
    }
    return p;
}

// How high the surface stands at an already-stirred point `q`.
fn height_at(q_in: vec2<f32>) -> f32 {
    let q = q_in + 0.22 * sin(q_in.yx * 2.6 + vec2<f32>(params.phases[0].x, -params.phases[1].y));
    let swell = sin(q.x * 2.7 + q.y * 1.7 + params.phases[0].y)
        + 0.6 * sin(q.y * 3.6 - q.x * 2.1 - params.phases[1].x);
    let fold = sin(q.x * 3.1 - q.y * 2.3 + params.phases[2].x);
    return 0.42 * swell + 0.40 * sqrt(fold * fold + 0.09);
}

fn to_linear(lab: vec3<f32>) -> vec3<f32> {
    var lms = vec3<f32>(
        lab.x + 0.39633778 * lab.y + 0.21580376 * lab.z,
        lab.x - 0.105561346 * lab.y - 0.06385417 * lab.z,
        lab.x - 0.08948418 * lab.y - 1.2914855 * lab.z,
    );
    lms = lms * lms * lms;
    return vec3<f32>(
        4.0767417 * lms.x - 3.3077116 * lms.y + 0.23096994 * lms.z,
        -1.268438 * lms.x + 2.6097574 * lms.y - 0.3413194 * lms.z,
        -0.0041960863 * lms.x - 0.7034186 * lms.y + 1.7076147 * lms.z,
    );
}

fn erf_near(x_in: f32) -> f32 {
    var x = clamp(x_in, -10.0, 10.0) * 1.1283792;
    let x2 = x * x;
    x = x + (0.24295 + (0.03395 + 0.0104 * x2) * x2) * (x * x2);
    return x / sqrt(1.0 + x * x);
}

fn blurred_disc(far: f32, wide: f32, blur: f32) -> f32 {
    let sharp = 1.0 / (max(blur, 1e-6) * 1.4142136);
    let peak = 0.5 * erf_near(sharp * 0.375 * wide);
    return peak * (erf_near(sharp * (far + 0.5 * wide)) - erf_near(sharp * (far - 0.5 * wide)));
}

fn add_orbs(color_in: vec3<f32>, p: vec2<f32>) -> vec3<f32> {
    var color = color_in;
    for (var i: i32 = 0; i < ORBS; i = i + 1) {
        let there = blurred_disc(length(p - params.orbs[i].xy), params.orbs[i].z, params.orbs[i].w);
        color = mix(color, params.orb_colors[i].rgb, params.orb_colors[i].a * there);
    }
    return color;
}

fn encode(light: vec3<f32>) -> vec3<f32> {
    let c = clamp(light, vec3<f32>(0.0), vec3<f32>(1.0));
    let hi = 1.055 * pow(max(c, vec3<f32>(1e-7)), vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055);
    return select(hi, c * 12.92, c <= vec3<f32>(0.0031308));
}

fn liquid(p: vec2<f32>, at: vec2<f32>) -> vec3<f32> {
    let q = stir(p);
    var sum = vec3<f32>(0.0);
    var total: f32 = 1e-9;
    for (var i: i32 = 0; i < SPOTS; i = i + 1) {
        let d = q - params.places[i].xy;
        var w = params.softness / (params.softness + dot(d, d));
        w = w * w;
        w = w * w;
        sum = sum + params.spots[i].xyz * w;
        total = total + w;
    }
    var lab = sum / total;

    if (params.sheen > 0.0) {
        let e: f32 = 0.011;
        let h = height_at(q);
        let slope = vec2<f32>(
            height_at(stir(p + vec2<f32>(e, 0.0))) - h,
            height_at(stir(p + vec2<f32>(0.0, e))) - h,
        ) / e;
        let normal = normalize(vec3<f32>(-slope * 0.20, 1.0));
        let lit = dot(normal, normalize(vec3<f32>(-0.45, -0.58, 0.68))) - 0.64;
        let key_half = normalize(vec3<f32>(-0.30, -0.40, 0.86));
        let kh = saturate(dot(normal, key_half));
        let kh2 = kh * kh;
        let kh4 = kh2 * kh2;
        let satin = kh4 * kh4 * kh2;
        let kh20 = satin * satin;
        let glint = kh20 * kh20 * kh4 * kh;
        let rh = saturate(dot(normal, normalize(vec3<f32>(0.46, 0.50, 0.73))));
        let rh2 = rh * rh;
        let rh4 = rh2 * rh2;
        let rh8 = rh4 * rh4;
        let rim = rh8 * rh8 * rh2;
        let fold = h * 0.036;
        var light = lab.x * 0.38 * lit + 0.04 * satin + 0.08 * glint + 0.048 * rim + fold;
        light = light * select(1.0, saturate((0.62 - lab.x) / 0.22), light > 0.0);
        lab.x = lab.x + params.sheen * light;
        let chroma_scale = 1.0 + params.sheen * (0.12 * saturate(-lit) - 0.14 * glint);
        lab = vec3<f32>(lab.x, lab.y * chroma_scale, lab.z * chroma_scale);

        let uv = (at / params.pixels - vec2<f32>(0.5)) * 2.0;
        let vig = smoothstep(0.45, 1.45, length(uv));
        lab.x = lab.x * (1.0 - params.sheen * 0.22 * vig);
    }
    return lab;
}

fn clock_val(i: i32) -> f32 {
    return params.clocks[i].x;
}

fn w7(x: f32) -> f32 {
    let x2 = x * x;
    return x2 * x2 * x2 * x + 1e-4;
}

fn around(u: f32) -> vec3<f32> {
    let a = TAU * u;
    let su = sin(a);
    let cu = cos(a);
    let c0 = cu;
    let c1 = 0.5 * cu + 0.8660254 * su;
    let c2 = -0.5 * cu + 0.8660254 * su;
    let w0 = w7(0.5 + 0.5 * c0);
    let w1 = w7(0.5 + 0.5 * c1);
    let w2 = w7(0.5 + 0.5 * c2);
    let w3 = w7(0.5 - 0.5 * c0);
    let w4 = w7(0.5 - 0.5 * c1);
    let w5 = w7(0.5 - 0.5 * c2);
    let sum = params.glows[0].xyz * w0 + params.glows[1].xyz * w1 + params.glows[2].xyz * w2
        + params.glows[3].xyz * w3 + params.glows[4].xyz * w4 + params.glows[5].xyz * w5;
    return sum / (w0 + w1 + w2 + w3 + w4 + w5);
}

fn level(u: f32) -> f32 {
    var sum: f32 = 0.0;
    var total: f32 = 0.0;
    for (var i: i32 = 0; i < BANDS; i = i + 1) {
        let d = u * f32(BANDS - 1) - f32(i);
        let w = exp(-d * d * 1.1);
        sum = sum + params.bands[i].x * w;
        total = total + w;
    }
    return sum / total;
}

fn tame(light: vec3<f32>) -> vec3<f32> {
    return light / (1.0 + dot(light, vec3<f32>(0.2126, 0.7152, 0.0722)) / 0.27);
}

fn hand(i: i32) -> vec2<f32> {
    let c = clock_val(i);
    return vec2<f32>(cos(c), sin(c));
}

fn hash2(cell: vec2<i32>) -> f32 {
    var n: u32 = (bitcast<u32>(cell.x) * 1597334677u) ^ (bitcast<u32>(cell.y) * 3812015801u);
    n = (n ^ (n >> 15u)) * 2246822519u;
    n = (n ^ (n >> 13u)) * 3266489917u;
    return f32(n ^ (n >> 16u)) / 4294967295.0;
}

fn noise(p: vec2<f32>) -> f32 {
    let fl = floor(p);
    let cell = vec2<i32>(i32(fl.x), i32(fl.y));
    var f = p - fl;
    f = f * f * f * (f * (f * 6.0 - vec2<f32>(15.0)) + vec2<f32>(10.0));
    return mix(
        mix(hash2(cell), hash2(cell + vec2<i32>(1, 0)), f.x),
        mix(hash2(cell + vec2<i32>(0, 1)), hash2(cell + vec2<i32>(1, 1)), f.x),
        f.y,
    );
}

fn clouds(p_in: vec2<f32>) -> f32 {
    var p = p_in;
    var sum: f32 = 0.0;
    var sz: f32 = 0.5;
    for (var i: i32 = 0; i < 5; i = i + 1) {
        sum = sum + noise(p) * sz;
        p = vec2<f32>(0.8 * p.x - 0.6 * p.y, 0.6 * p.x + 0.8 * p.y) * 2.03 + vec2<f32>(17.3);
        sz = sz * 0.5;
    }
    return sum / 0.97;
}

fn aurora(p: vec2<f32>) -> vec3<f32> {
    let steps: i32 = 64;
    let light = to_linear(params.night.xyz) * (1.5 - 1.1 * p.y);
    let up = 0.92 - 0.78 * p.y;
    let h0 = hand(0) * 0.5;
    let h1 = hand(1) * 0.5;
    let s4_0 = 0.8 * sin(clock_val(4));
    let s4_1 = 0.8 * sin(clock_val(5));
    let h5y = hand(5).y * 0.6;
    let c6 = clock_val(6) / TAU;
    var sum = vec3<f32>(0.0);
    for (var i: i32 = 0; i < steps; i = i + 1) {
        let rise = (f32(i) + 0.5) / f32(steps);
        let far = (1.0 + 1.1 * rise) / up;
        let across = p.x * far;
        let rise_fade = smoothstep(0.0, 0.04, rise) * (1.0 - smoothstep(0.7, 1.0, rise));
        for (var k: i32 = 0; k < 2; k = k + 1) {
            let kf = f32(k);
            let x = across + 0.30 * sin(far * 3.4 + clock_val(k) + kf * 2.0);
            let line_at = 1.10 + 0.50 * kf
                + 0.24 * sin(x * (1.6 - 0.3 * kf) + clock_val(k + 1) + kf * 2.4)
                + 0.12 * sin(x * (3.7 - 0.7 * kf) - clock_val(k + 3) + kf)
                + 0.035 * sin(x * 8.3 + clock_val(k + 2) + kf * 4.0);
            let off = (far - line_at) / (0.028 + 0.009 * kf);
            let off2 = off * off;
            if (off2 > 12.0) {
                continue;
            }
            let lit = exp(-off2);
            let hk = select(h1, h0, k == 0);
            let patch_v = noise(vec2<f32>(x * 1.3 + hk.x, kf * 9.0 + hk.y));
            let loud = level(patch_v);
            let s4k = select(s4_1, s4_0, k == 0);
            let fine = noise(vec2<f32>(x * 15.0 + s4k, kf * 5.0 + 3.0 + h5y));
            let rays = (0.12 + 0.88 * smoothstep(0.28, 0.56, patch_v)) * (0.45 + 0.9 * fine * fine);
            let fade = rise_fade * exp(-rise * (9.0 - 4.2 * loud - 2.6 * fine));
            let color = around(0.30 * kf + 0.10 * x + 0.62 * rise + c6);
            sum = sum + color * lit * rays * fade * (0.30 + 1.15 * loud);
        }
    }
    return light + sum * (26.0 / f32(steps));
}

fn waves(p: vec2<f32>) -> vec3<f32> {
    var light = to_linear(params.night.xyz) * (1.5 - p.y);
    for (var k: i32 = 0; k < 6; k = k + 1) {
        let kf = f32(k);
        let loud = level(1.0 - kf / 5.0);
        let swell = 0.026 + 0.085 * loud;
        let top = -0.25 + 0.125 * kf
            + swell * sin(p.x * (2.2 + 0.35 * kf) + clock_val(k) + kf * 1.7)
            + swell * 0.5 * sin(p.x * (4.3 - 0.3 * kf) - clock_val(k + 2) + kf * 2.9)
            + 0.03 * sin(p.x * 1.1 + clock_val(k + 1));
        let under = p.y - top;
        let color = around(kf / 6.0 + 0.07 * p.x + 0.04 * sin(clock_val(k)));
        let crest = exp(-max(under, 0.0) * (9.0 - 3.0 * loud));
        let sheen = 0.8 + 0.2 * sin(p.x * 3.1 + under * 9.0 - clock_val(k + 1) + kf);
        let sheet = color * (0.05 + (0.20 + 0.42 * loud) * crest * sheen);
        light = mix(light, sheet, 0.9 * smoothstep(0.0, 0.012 + 0.003 * f32(5 - k), under));
        light = light + color * (0.03 + 0.10 * loud) * exp(-abs(under) * 17.0);
        light = light + color * (0.06 + 0.34 * loud) * exp(-abs(under - 0.012) * 75.0);
    }
    return light;
}

fn lanterns(p: vec2<f32>) -> vec3<f32> {
    var light = to_linear(params.night.xyz) * (1.2 + 1.2 * p.y);
    light = light + around(0.12 * p.x + clock_val(0) / TAU) * 0.30 * (0.35 + level(0.1))
        * exp(-max(0.56 - p.y, 0.0) * 4.2);
    for (var i: i32 = 0; i < LIGHTS; i = i + 1) {
        if (params.lights[i].w <= 0.0) {
            continue;
        }
        let loud = params.bands[i % BANDS].x;
        let sz = params.lights[i].z * (0.9 + 0.28 * loud);
        let d = (p - params.lights[i].xy) / sz;
        let far2 = dot(d, d);
        if (far2 > 22.0) {
            continue;
        }
        let far = sqrt(far2);
        let soft = 0.22 + 2.4 * params.lights[i].z;
        var disc = 1.0 - smoothstep(1.0 - soft, 1.0 + soft, far);
        disc = disc * (0.78 + 0.22 * smoothstep(0.2, 0.9, far));
        let halo = exp(-far2 * 0.42);
        let bright = params.lights[i].w * (0.18 + 0.95 * loud);
        light = light + params.glows[i % SPOTS].xyz * bright * (0.62 * disc + 0.28 * halo);
    }
    return light;
}

fn nebula(p: vec2<f32>) -> vec3<f32> {
    let q = p * 1.7 + vec2<f32>(3.0);
    let bend = vec2<f32>(clouds(q + hand(0) * 0.25), clouds(q + vec2<f32>(5.2) + hand(1) * 0.25));
    let r = q + 1.5 * (bend - vec2<f32>(0.5));
    let dust = clouds(r * 1.25 + hand(2) * 0.2);
    let shade = clouds(r * 2.1 + vec2<f32>(9.7) + hand(3) * 0.2);
    let loud = level(saturate(bend.x * 2.2 - 0.6));
    let thick = smoothstep(0.39, 0.72, dust);
    let color = around(bend.y * 1.3 + 0.25 * dust + clock_val(4) / TAU);
    var light = to_linear(params.night.xyz) * 0.8;
    light = light + color * thick * (0.16 + 0.75 * loud) * (0.35 + 1.1 * shade);
    let t2 = thick * thick;
    light = light + color * (t2 * t2) * (0.10 + 0.8 * loud);
    return light;
}

fn blossom(
    light_in: vec3<f32>,
    p: vec2<f32>,
    heart: vec2<f32>,
    count: f32,
    tight: f32,
    curl: f32,
    opened: f32,
    hue: f32,
    reach: f32,
) -> vec3<f32> {
    var light = light_in;
    let layers: i32 = 4;
    let to = p - heart;
    let out_by = log(length(to) + 1e-4) * tight;
    let around_by = atan2(to.y, to.x) / TAU * count + curl * out_by;
    let ring = out_by - opened * 2.0;
    for (var i: i32 = layers - 1; i >= 0; i = i - 1) {
        let start = floor(ring) - f32(layers - 1 - i);
        let half_turn = 0.5 * (abs(start) % 2.0);
        let turned = around_by + half_turn;
        let side = turned - floor(turned) - 0.5;
        let middle = start + opened * 2.0;
        let grown = 1.0 - smoothstep(tight * 0.5 + reach, tight * 0.5 + reach + 2.0, middle);
        let along = (ring - start) / f32(layers) / mix(0.2, 1.0, grown);
        let angle = (floor(turned) + 0.5 - half_turn - curl * out_by) / count * TAU;
        let loud = level(0.5 + 0.5 * sin(angle * 2.0 + middle * 0.9));

        let tip = saturate((along - 0.46) / (0.49 + 0.05 * loud));
        let tip_curve = pow(max(1.0 - pow(max(tip, 0.0), 1.8), 0.0), 0.66);
        let wide = mix(0.26, 0.47, smoothstep(0.0, 0.55, along)) * tip_curve;
        let across = abs(side) / max(wide, 1e-3);
        let shade = (1.0 - smoothstep(0.8, 1.35, across)) * smoothstep(1.02, 0.85, along);
        let shown = smoothstep(0.0, 0.1, grown);
        light = light * (1.0 - 0.60 * shade * shown);

        let color = around(hue + 0.10 * middle + 0.10 * sin(angle) + 0.13 * along);
        var bright = 0.05 + 0.95 * pow(max(smoothstep(0.08, 1.0, along), 0.0), 1.35);
        bright = bright * (1.0 - 0.13 * (0.5 + 0.5 * cos(across * 15.0)) * smoothstep(0.95, 0.5, along));
        bright = bright * (1.0 - 0.42 * across * across);
        bright = bright + 0.16 * smoothstep(0.55, 0.95, across) * along;
        let there = (1.0 - smoothstep(0.85, 1.0, across)) * smoothstep(0.01, 0.06, wide) * shown;
        light = mix(light, color * bright * (0.16 + 0.85 * loud), there);
    }
    return light;
}

fn bloom(p: vec2<f32>) -> vec3<f32> {
    var light = to_linear(params.night.xyz) * 0.8;
    let sway = 0.03 * hand(1);
    light = blossom(
        light,
        p,
        vec2<f32>(-0.62 * params.aspect, -0.74) + sway,
        19.0,
        4.9,
        0.12,
        clock_val(0) / TAU,
        clock_val(6) / TAU,
        9.0,
    );
    return blossom(
        light,
        p,
        vec2<f32>(0.60 * params.aspect, 0.86) - sway,
        17.0,
        4.5,
        -0.15,
        clock_val(2) / TAU,
        clock_val(6) / TAU + 0.4,
        -2.6,
    );
}

fn ribbons(p: vec2<f32>) -> vec3<f32> {
    let threads: i32 = 11;
    let along = p.x / params.aspect + 0.5;
    let c5 = clock_val(5) / TAU;
    var light = to_linear(params.night.xyz) * (1.25 - 0.9 * abs(p.y));
    for (var k: i32 = 0; k < 3; k = k + 1) {
        let kf = f32(k);
        let loud = level(saturate(along + 0.10 * sin(clock_val(k + 4) + kf * 2.0)));
        let swing = 0.07 + 0.13 * loud;
        let middle = 0.17 * f32(k - 1)
            + swing * sin(p.x * (2.0 + 0.5 * kf) + clock_val(k) + kf * 2.2)
            + 0.05 * sin(p.x * 1.2 - clock_val(k + 2) + kf);
        let twist = p.x * (1.7 + 0.4 * kf) - clock_val(k + 3) + kf * 1.3;
        var bundle = vec3<f32>(0.0);
        for (var j: i32 = 0; j < threads; j = j + 1) {
            let t = f32(j) / f32(threads - 1) * 2.0 - 1.0;
            let y = middle + (0.03 + 0.12 * loud) * t * sin(twist + t * 0.9)
                + 0.014 * sin(p.x * 5.3 + clock_val(k + 1) + f32(j) * 0.5);
            let d = abs(p.y - y);
            if (d > 0.75) {
                continue;
            }
            let thread = 0.55 * exp(-d * d * 60000.0) + 0.18 * exp(-d * 75.0) + 0.07 * exp(-d * 16.0);
            bundle = bundle + around(0.28 * kf + 0.16 * along + 0.07 * t + c5) * thread
                * (1.0 - 0.55 * t * t);
        }
        light = light + bundle * (0.10 + 0.62 * loud);
    }
    return light;
}

fn spotlights(p: vec2<f32>) -> vec3<f32> {
    let wide_ref: f32 = 16.0 / 9.0;
    let most: i32 = 31;
    let gap = 1.2 * min(params.aspect, wide_ref) / 13.0;
    let lamps = min(most, 2 * i32(round(0.6 * max(params.aspect, wide_ref) * 13.0 / (1.2 * wide_ref) - 0.5)) + 1);
    var light = to_linear(params.night.xyz) * (0.9 + 0.7 * (p.y + 0.5));
    let haze = 0.55 + 0.9 * clouds(p * vec2<f32>(1.8, 2.4) + hand(0) * 0.4 + vec2<f32>(6.0));
    for (var n: i32 = 0; n < most; n = n + 1) {
        if (n >= lamps) {
            break;
        }
        let i = n - lamps / 2 + 6;
        let at_idx = i + 32;
        let is_back = (at_idx % 2) == 1;
        let loud = params.bands[(at_idx * 5) % BANDS].x;
        let side = (f32(i) + 0.5) / 13.0 * 2.0 - 1.0;
        let lamp = vec2<f32>(f32(i - 6) * gap, select(-0.66, -0.58, is_back));
        let lean = -0.30 * clamp(side, -1.0, 1.0) + 0.46 * sin(clock_val(at_idx % BANDS) + f32(i) * 2.4);
        let aim = normalize(vec2<f32>(lean, 1.0));
        let to = p - lamp;
        let along = max(dot(to, aim), 0.0);
        let aside = abs(to.x * aim.y - to.y * aim.x);
        let back_scale = select(1.0, 0.6, is_back);
        let wide = (0.012 + along * (0.070 + 0.035 * loud)) * back_scale;
        let ratio = aside / wide;
        let beam = exp(-ratio * ratio * 1.8) * 0.82 + exp(-ratio * 2.6) * 0.2;
        let dim = smoothstep(0.0, 0.1, along) / (0.45 + 2.0 * along * along);
        let color = around(f32(i) / 13.0 * 2.0);
        light = light + color * beam * dim * haze * (0.05 + 0.72 * loud) * back_scale;
        light = light + mix(color, vec3<f32>(1.0), 0.3) * exp(-dot(to, to) * 700.0) * (0.1 + 0.9 * loud);
    }
    light = light + around(0.2 * p.x + clock_val(5) / TAU) * exp(-(0.5 - p.y) * 7.0)
        * (0.04 + 0.20 * level(0.1));
    return light;
}

fn look(style: i32, at: vec2<f32>) -> vec3<f32> {
    let p = (at / params.pixels - vec2<f32>(0.5)) * vec2<f32>(params.aspect, 1.0);
    var light = to_linear(params.night.xyz);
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

@fragment
fn pixel(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    var color = look(params.style, at.xy);
    if (params.style_mix < 1.0) {
        color = mix(look(params.style_from, at.xy), color, params.style_mix);
    }
    return vec4<f32>(color, 1.0);
}

// Bicubic enlargement of the offscreen image pass.
fn enlarged(at: vec2<f32>) -> vec3<f32> {
    let crisp: f32 = 0.6;
    let middle = floor(at - vec2<f32>(0.5)) + vec2<f32>(0.5);
    let f = at - middle;
    let w0 = crisp * f * (f * (vec2<f32>(2.0) - f) - vec2<f32>(1.0));
    let w1 = vec2<f32>(1.0) + f * f * (vec2<f32>(crisp - 3.0) + (2.0 - crisp) * f);
    let w3 = crisp * f * f * (f - vec2<f32>(1.0));
    let w2 = vec2<f32>(1.0) - w0 - w1 - w3;
    let inner = w1 + w2;
    let a = (middle - vec2<f32>(1.0)) / params.pixels;
    let b = (middle + w2 / inner) / params.pixels;
    let c = (middle + vec2<f32>(2.0)) / params.pixels;
    let sum =
        (textureSampleLevel(drawn, blended, vec2<f32>(a.x, a.y), 0.0).rgb * w0.x
            + textureSampleLevel(drawn, blended, vec2<f32>(b.x, a.y), 0.0).rgb * inner.x
            + textureSampleLevel(drawn, blended, vec2<f32>(c.x, a.y), 0.0).rgb * w3.x) * w0.y
        + (textureSampleLevel(drawn, blended, vec2<f32>(a.x, b.y), 0.0).rgb * w0.x
            + textureSampleLevel(drawn, blended, vec2<f32>(b.x, b.y), 0.0).rgb * inner.x
            + textureSampleLevel(drawn, blended, vec2<f32>(c.x, b.y), 0.0).rgb * w3.x) * inner.y
        + (textureSampleLevel(drawn, blended, vec2<f32>(a.x, c.y), 0.0).rgb * w0.x
            + textureSampleLevel(drawn, blended, vec2<f32>(b.x, c.y), 0.0).rgb * inner.x
            + textureSampleLevel(drawn, blended, vec2<f32>(c.x, c.y), 0.0).rgb * w3.x) * w3.y;
    return clamp(sum, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn chance(cell: vec2<i32>, salt: i32) -> f32 {
    return hash2(cell + salt * vec2<i32>(131, 57));
}

// Sharp stars behind the nebula dust at full window resolution.
fn add_stars(color_in: vec3<f32>, uv: vec2<f32>, seen: f32) -> vec3<f32> {
    var color = color_in;
    let cells_i = vec2<i32>(29, 17);
    let cells_f = vec2<f32>(29.0, 17.0);
    let treble = params.bands[BANDS - 1].x;
    let fl = floor(uv * cells_f - vec2<f32>(0.5));
    let first = vec2<i32>(i32(fl.x), i32(fl.y));
    let cell_side = min(placement.extent.x / cells_f.x, placement.extent.y / cells_f.y) / params.scale;
    for (var n: i32 = 0; n < 4; n = n + 1) {
        let cell = first + vec2<i32>(n % 2, n / 2);
        if (cell.x < 0 || cell.y < 0 || cell.x >= cells_i.x || cell.y >= cells_i.y || chance(cell, 0) > 0.77) {
            continue;
        }
        let star = (vec2<f32>(f32(cell.x), f32(cell.y)) + vec2<f32>(chance(cell, 1), chance(cell, 2))) / cells_f;
        let far = length((uv - star) * placement.extent) / params.scale;
        let big = pow(max(chance(cell, 3), 0.0), 9.0);
        let wide = 1.3 + 1.7 * big;
        let blur = min(5.0 + 4.0 * treble, 0.2 * cell_side);
        let cutoff = select(3.0, 3.0 * blur + 2.0, big > 0.35);
        if (far > cutoff) {
            continue;
        }
        let dust = textureSampleLevel(drawn, blended, star, 0.0).rgb;
        let clear = 1.0 - smoothstep(0.094, 0.369, max(dust.r, max(dust.g, dust.b)));
        let twinkle = 0.75 + 0.25 * sin(params.seconds * (1.1 + 2.0 * chance(cell, 4)) + chance(cell, 5) * 40.0);
        let bright = saturate((0.25 + 0.55 * chance(cell, 6) + 0.6 * big)
            * (0.75 + 0.5 * treble) * twinkle * clear * seen);
        let tint = select(vec3<f32>(1.0, 0.945, 0.878), vec3<f32>(0.875, 0.910, 1.0), chance(cell, 7) < 0.5);
        if (big > 0.35) {
            color = mix(color, tint, bright * 0.45 * blurred_disc(far, wide + 1.0, blur));
        }
        color = mix(color, tint, bright * saturate(0.5 + (0.5 * wide - far) * params.scale));
    }
    return color;
}

fn share(of_style: i32) -> f32 {
    return select(0.0, params.style_mix, params.style == of_style)
        + select(0.0, 1.0 - params.style_mix, params.style_from == of_style);
}

@fragment
fn window(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = (at.xy - placement.origin) / placement.extent;
    var color = enlarged(uv * params.pixels);
    let seen = share(4);
    if (seen > 0.0) {
        color = add_stars(color, uv, seen);
    }
    let speckle = fract(52.9829189 * fract(dot(floor(at.xy), vec2<f32>(0.06711056, 0.00583715))));
    return vec4<f32>(color + vec3<f32>((speckle - 0.5) / 255.0), placement.opacity);
}
