//! GPU-accelerated moving blurred album-art background for the Lyrics view.
//!
//! GPUI's built-in shaders give us two hardware-accelerated primitives that
//! compose into a fluid, Apple-Music-style ambient color field with zero CPU
//! pixel work per frame:
//!
//! 1. **Hardware bilinear ultra-blurred cover washes** (`paint_image`): once
//!    per track (on the metadata worker thread), the cover art is shrunk,
//!    heavily Gaussian-blurred, color-graded for lyrics contrast, and uploaded
//!    as two tiny 32×32 BGRA `RenderImage` tiles (~4 KB each — one normal, one
//!    rotated 180°). At paint time they are drawn oversized and clipped to the
//!    lyrics viewport via `ContentMask`, drifting and breathing along counter-
//!    rotating Lissajous paths with sub-pixel GPU bilinear interpolation.
//! 2. **Analytical GPU Gaussian color orbs** (`paint_drop_shadows`): six
//!    regional + chroma-weighted swatches extracted from the cover art orbit
//!    slowly across the canvas as huge `BoxShadow` circles, evaluated directly
//!    by GPUI's analytical `blurred_rounded_rect` fragment shader (both D3D11
//!    and WGPU) with zero banding and O(1) GPU cost per pixel.
//!
//! Switching tracks crossfades smoothly between the previous and next backdrop
//! over ~0.9s and queues expired `RenderImage` tiles for atlas eviction.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, Bounds, BoxShadow, ColorSpace, ContentMask, Corners, Hsla, Pixels, RenderImage,
    Window, canvas, div, fill, hsla, linear_color_stop, linear_gradient, point, prelude::*, px,
    rgb, size,
};
use image::{DynamicImage, Frame, RgbaImage, imageops};

/// Resolution of the tiny ultra-blurred wash texture uploaded to the GPU atlas.
/// 32×32 BGRA is only 4 KB and magnified with hardware bilinear filtering.
const WASH_PX: u32 = 32;
/// Strong blur sigma on the 32×32 grid (equivalent to ~200+ px on screen).
const WASH_BLUR_SIGMA: f32 = 4.6;
/// Crossfade duration when changing tracks or when cover art arrives.
const CROSSFADE_SECS: f32 = 0.9;
/// Animation speed multiplier while paused (gentle ambient breathing).
const PAUSED_SPEED: f32 = 0.25;
/// How quickly animation speed eases between playing and paused.
const SPEED_EASE_RATE: f32 = 3.5;

/// Extracted visual palette + tiny GPU wash textures for one track's cover art.
#[derive(Clone)]
pub struct LyricsBackdrop {
    /// Deep atmospheric base gradient stops (top / bottom).
    pub base_top: Hsla,
    pub base_bottom: Hsla,
    /// Six regional + vibrancy-weighted colors for orbiting GPU Gaussian orbs.
    pub orbs: [Hsla; 6],
    /// Adaptive readability scrim opacity (stronger on very bright covers).
    pub scrim_alpha: f32,
    /// Primary ultra-blurred cover wash (straight-alpha BGRA).
    pub wash_a: Option<Arc<RenderImage>>,
    /// 180°-rotated ultra-blurred cover wash for organic counter-swirl.
    pub wash_b: Option<Arc<RenderImage>>,
    /// Stable identity key so identical covers don't restart crossfades.
    pub key: u64,
}

impl LyricsBackdrop {
    /// Build a blurred moving backdrop from decoded album artwork (call on a
    /// background thread during metadata loading).
    pub fn from_image(img: &DynamicImage, key: u64) -> Self {
        let small = img
            .resize_exact(WASH_PX, WASH_PX, imageops::FilterType::Triangle)
            .to_rgba8();

        // Measure overall brightness and colorfulness so monochrome or bright
        // white covers stay tasteful and legible.
        let mut luma_sum = 0.0_f32;
        let mut sat_sum = 0.0_f32;
        let pixel_count = (WASH_PX * WASH_PX) as f32;
        for p in small.pixels() {
            let (r, g, b) = (p[0] as f32 / 255., p[1] as f32 / 255., p[2] as f32 / 255.);
            let (_, s, l) = rgb_to_hsl(r, g, b);
            luma_sum += l;
            sat_sum += s;
        }
        let mean_luma = luma_sum / pixel_count;
        let mean_sat = sat_sum / pixel_count;
        let is_monochrome = mean_sat < 0.08;

        // Extract 6 distinct regional swatches (3×2 overlapping grid) weighted
        // toward chromatic pixels so vivid highlights aren't drowned out by
        // black/white margins.
        const ZONES: [(f32, f32, f32, f32); 6] = [
            (0.00, 0.00, 0.58, 0.58), // top-left
            (0.42, 0.00, 1.00, 0.58), // top-right
            (0.00, 0.25, 0.62, 0.78), // mid-left
            (0.38, 0.22, 1.00, 0.75), // mid-right
            (0.00, 0.45, 0.58, 1.00), // bottom-left
            (0.42, 0.45, 1.00, 1.00), // bottom-right
        ];
        let mut orbs = [hsla(0., 0., 0.2, 1.); 6];
        for (i, &(x0, y0, x1, y1)) in ZONES.iter().enumerate() {
            let (r, g, b) = sample_zone(&small, x0, y0, x1, y1);
            orbs[i] = grade_orb_color(r, g, b, is_monochrome);
        }

        // Deep base tones from top half and bottom half of the cover.
        let (tr, tg, tb) = sample_zone(&small, 0.0, 0.0, 1.0, 0.55);
        let (br, bg, bb) = sample_zone(&small, 0.0, 0.45, 1.0, 1.0);
        let base_top = grade_base_color(tr, tg, tb, is_monochrome, 0.11);
        let base_bottom = grade_base_color(br, bg, bb, is_monochrome, 0.07);

        // Heavily blur the 32×32 cover and color-grade it into two tiny BGRA
        // RenderImages (primary + 180°-rotated counter-swirl).
        let blurred = imageops::blur(&small, WASH_BLUR_SIGMA);
        let wash_a = build_wash_texture(&blurred, is_monochrome, false, 214);
        let wash_b = build_wash_texture(&blurred, is_monochrome, true, 128);

        // Stronger readability scrim for very bright covers; lighter for moody
        // dark covers so their colors breathe.
        let scrim_alpha = (0.18 + mean_luma * 0.22).clamp(0.18, 0.40);

        Self {
            base_top,
            base_bottom,
            orbs,
            scrim_alpha,
            wash_a: Some(wash_a),
            wash_b: Some(wash_b),
            key: key & !(1_u64 << 63),
        }
    }

    /// Fallback moody moving gradient derived from the user's accent colour
    /// when no album art is available.
    pub fn from_accent(accent_rgb: u32) -> Self {
        let accent: Hsla = rgb(accent_rgb).into();
        let h = accent.h;
        let s = accent.s.clamp(0.28, 0.78);
        let shift = |dh: f32, ds: f32, l: f32| {
            hsla((h + dh).rem_euclid(1.0), (s * ds).clamp(0.18, 0.85), l, 1.0)
        };
        Self {
            base_top: shift(-0.04, 0.55, 0.10),
            base_bottom: shift(0.06, 0.45, 0.06),
            orbs: [
                shift(0.00, 1.05, 0.36),
                shift(0.06, 0.90, 0.30),
                shift(-0.07, 0.95, 0.34),
                shift(0.13, 0.75, 0.26),
                shift(-0.14, 0.80, 0.28),
                shift(0.03, 0.65, 0.22),
            ],
            scrim_alpha: 0.22,
            wash_a: None,
            wash_b: None,
            key: u64::from(accent_rgb) | (1_u64 << 63),
        }
    }

    pub fn is_accent_fallback(&self) -> bool {
        (self.key & (1_u64 << 63)) != 0
    }

    fn render_images(&self) -> Vec<Arc<RenderImage>> {
        let mut out = Vec::with_capacity(2);
        if let Some(a) = &self.wash_a {
            out.push(a.clone());
        }
        if let Some(b) = &self.wash_b {
            out.push(b.clone());
        }
        out
    }
}

/// Live animation & crossfade state for the Lyrics background.
pub struct LyricsBgState {
    current: LyricsBackdrop,
    prev: Option<LyricsBackdrop>,
    mix: f32,
    /// Continuous animation clock (in seconds) driving all drift & orbit paths.
    phase: f32,
    /// Smoothed playback-aware speed multiplier.
    speed: f32,
    last_tick: Option<Instant>,
    /// Expired `RenderImage`s waiting to be dropped from the GPU atlas.
    retired: Vec<Arc<RenderImage>>,
}

impl LyricsBgState {
    pub fn new(accent_rgb: u32) -> Self {
        Self {
            current: LyricsBackdrop::from_accent(accent_rgb),
            prev: None,
            mix: 1.0,
            // Start at a pleasant non-zero phase so orbs aren't clustered at origin.
            phase: 7.3,
            speed: PAUSED_SPEED,
            last_tick: None,
            retired: Vec::new(),
        }
    }

    /// Transition smoothly to a new backdrop (no-op if its key already matches).
    pub fn set_backdrop(&mut self, next: LyricsBackdrop) {
        if self.current.key == next.key {
            return;
        }
        if let Some(old_prev) = self.prev.take() {
            self.retired.extend(old_prev.render_images());
        }
        let old_curr = std::mem::replace(&mut self.current, next);
        self.prev = Some(old_curr);
        self.mix = 0.0;
    }

    /// If currently displaying a fallback accent backdrop, keep it synced with
    /// the user's chosen accent colour (without disturbing a track's cover
    /// backdrop while the next track's metadata is still loading).
    pub fn sync_accent_fallback(&mut self, accent_rgb: u32) {
        if self.current.is_accent_fallback() {
            let fallback = LyricsBackdrop::from_accent(accent_rgb);
            self.set_backdrop(fallback);
        }
    }

    /// Reset the frame clock when leaving the Lyrics view so returning doesn't
    /// suffer a large time jump.
    pub fn pause_clock(&mut self) {
        self.last_tick = None;
    }

    /// Advance animation phase and crossfade progress. Returns any retired
    /// `RenderImage` tiles that can now be freed from the GPU atlas.
    pub fn step(&mut self, playing: bool) -> Vec<Arc<RenderImage>> {
        let now = Instant::now();
        let dt = self
            .last_tick
            .map(|prev| now.saturating_duration_since(prev))
            .unwrap_or(Duration::ZERO)
            .as_secs_f32()
            .min(0.05);
        self.last_tick = Some(now);

        self.advance_dt(dt, playing);
        std::mem::take(&mut self.retired)
    }

    /// Pure deterministic step helper (used by unit tests as well as `step`).
    fn advance_dt(&mut self, dt: f32, playing: bool) {
        let target_speed = if playing { 1.0 } else { PAUSED_SPEED };
        let blend = (dt * SPEED_EASE_RATE).min(1.0);
        self.speed += (target_speed - self.speed) * blend;
        self.phase += dt * self.speed;
        // Keep phase bounded over multi-day sessions without visible seams.
        if self.phase > 10_000.0 {
            self.phase -= 10_000.0;
        }

        if self.prev.is_some() {
            self.mix = (self.mix + dt / CROSSFADE_SECS).min(1.0);
            if self.mix >= 1.0
                && let Some(done) = self.prev.take()
            {
                self.retired.extend(done.render_images());
            }
        }
    }

    /// Whether the backdrop needs another animation frame (always true while
    /// visible so the blurred gradient drifts and breathes continuously).
    pub fn is_animating(&self) -> bool {
        self.speed > 0.0 || self.prev.is_some()
    }

    /// Build the full-bleed GPU backdrop element to place behind the lyrics.
    pub fn render(&self) -> AnyElement {
        let phase = self.phase;
        let curr = self.current.clone();
        let prev = self.prev.clone();
        let mix = smoothstep(self.mix);

        let mut container = div().absolute().inset_0().size_full().overflow_hidden();

        if let Some(prev_bd) = prev {
            // Paint outgoing backdrop at full opacity underneath, then fade in
            // the incoming backdrop cleanly on top.
            container = container.child(backdrop_canvas(prev_bd, phase)).child(
                div()
                    .absolute()
                    .inset_0()
                    .size_full()
                    .opacity(mix)
                    .child(backdrop_canvas(curr, phase)),
            );
        } else {
            container = container.child(backdrop_canvas(curr, phase));
        }

        container.into_any_element()
    }
}

/// One GPU-painted backdrop layer (base gradient + drifting blurred washes +
/// 6 orbiting analytical Gaussian orbs + adaptive readability scrim).
fn backdrop_canvas(backdrop: LyricsBackdrop, phase: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            paint_backdrop(&backdrop, phase, bounds, window);
        },
    )
    .absolute()
    .inset_0()
    .size_full()
}

/// Paint all GPU primitives for a single backdrop inside a clipped `ContentMask`.
fn paint_backdrop(backdrop: &LyricsBackdrop, t: f32, bounds: Bounds<Pixels>, window: &mut Window) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    if w <= 1.0 || h <= 1.0 {
        return;
    }

    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        // 1. Slowly rotating deep Oklab base gradient.
        let angle = 135.0 + 38.0 * (t * 0.13).sin();
        let base_grad = linear_gradient(
            angle,
            linear_color_stop(backdrop.base_top, 0.0),
            linear_color_stop(backdrop.base_bottom, 1.0),
        )
        .color_space(ColorSpace::Oklab);
        window.paint_quad(fill(bounds, base_grad));

        let max_dim = w.max(h);

        // 2. Counter-drifting, breathing ultra-blurred album art washes.
        // Passing `image_bounds == draw_bounds` lets GPUI take its sub-pixel
        // GPU bilinear `SIMPLE_PRIMITIVE_FLAG` fast path clipped to `bounds`.
        if let Some(wash_a) = &backdrop.wash_a {
            let scale = 1.72 + 0.12 * (t * 0.19).sin();
            let side = max_dim * scale;
            let dx = w * 0.20 * (t * 0.16).sin();
            let dy = h * 0.20 * (t * 0.123 + 1.1).cos();
            let wash_bounds = Bounds {
                origin: point(
                    bounds.origin.x + px((w - side) * 0.5 + dx),
                    bounds.origin.y + px((h - side) * 0.5 + dy),
                ),
                size: size(px(side), px(side)),
            };
            let _ = window.paint_image(
                wash_bounds,
                wash_bounds,
                Corners::default(),
                wash_a.clone(),
                0,
                false,
            );
        }

        if let Some(wash_b) = &backdrop.wash_b {
            let scale = 1.84 + 0.14 * (t * 0.15 + 2.4).cos();
            let side = max_dim * scale;
            let dx = -w * 0.22 * (t * 0.131 + 2.2).cos();
            let dy = h * 0.19 * (t * 0.173 + 0.5).sin();
            let wash_bounds = Bounds {
                origin: point(
                    bounds.origin.x + px((w - side) * 0.5 + dx),
                    bounds.origin.y + px((h - side) * 0.5 + dy),
                ),
                size: size(px(side), px(side)),
            };
            let _ = window.paint_image(
                wash_bounds,
                wash_bounds,
                Corners::default(),
                wash_b.clone(),
                0,
                false,
            );
        }

        // 3. Six analytical GPU Gaussian-blurred color orbs moving along
        // mutually irrational harmonic orbits so the motion never feels
        // repetitive or mechanical.
        struct OrbTrack {
            cx: f32,
            cy: f32,
            ax: f32,
            ay: f32,
            fx: f32,
            fy: f32,
            px_phase: f32,
            py_phase: f32,
            size_frac: f32,
            blur_frac: f32,
            alpha_base: f32,
            alpha_amp: f32,
            alpha_freq: f32,
        }
        const TRACKS: [OrbTrack; 6] = [
            OrbTrack {
                cx: 0.26,
                cy: 0.28,
                ax: 0.30,
                ay: 0.24,
                fx: 0.23,
                fy: 0.17,
                px_phase: 0.0,
                py_phase: 0.9,
                size_frac: 0.44,
                blur_frac: 0.32,
                alpha_base: 0.56,
                alpha_amp: 0.10,
                alpha_freq: 0.29,
            },
            OrbTrack {
                cx: 0.74,
                cy: 0.30,
                ax: 0.28,
                ay: 0.28,
                fx: 0.19,
                fy: 0.25,
                px_phase: 1.7,
                py_phase: 0.3,
                size_frac: 0.48,
                blur_frac: 0.36,
                alpha_base: 0.52,
                alpha_amp: 0.10,
                alpha_freq: 0.21,
            },
            OrbTrack {
                cx: 0.50,
                cy: 0.52,
                ax: 0.34,
                ay: 0.26,
                fx: 0.15,
                fy: 0.21,
                px_phase: 3.1,
                py_phase: 1.8,
                size_frac: 0.50,
                blur_frac: 0.38,
                alpha_base: 0.48,
                alpha_amp: 0.09,
                alpha_freq: 0.24,
            },
            OrbTrack {
                cx: 0.24,
                cy: 0.74,
                ax: 0.30,
                ay: 0.24,
                fx: 0.27,
                fy: 0.16,
                px_phase: 4.4,
                py_phase: 2.7,
                size_frac: 0.42,
                blur_frac: 0.31,
                alpha_base: 0.54,
                alpha_amp: 0.10,
                alpha_freq: 0.31,
            },
            OrbTrack {
                cx: 0.76,
                cy: 0.72,
                ax: 0.29,
                ay: 0.26,
                fx: 0.17,
                fy: 0.29,
                px_phase: 2.3,
                py_phase: 4.1,
                size_frac: 0.46,
                blur_frac: 0.35,
                alpha_base: 0.50,
                alpha_amp: 0.09,
                alpha_freq: 0.18,
            },
            OrbTrack {
                cx: 0.52,
                cy: 0.22,
                ax: 0.36,
                ay: 0.34,
                fx: 0.13,
                fy: 0.18,
                px_phase: 5.2,
                py_phase: 3.5,
                size_frac: 0.38,
                blur_frac: 0.30,
                alpha_base: 0.44,
                alpha_amp: 0.11,
                alpha_freq: 0.26,
            },
        ];

        for (i, tr) in TRACKS.iter().enumerate() {
            let breathe = 1.0 + 0.12 * (t * tr.alpha_freq + tr.px_phase).sin();
            let diam = (max_dim * tr.size_frac * breathe).max(120.0);
            let blur = (max_dim * tr.blur_frac).max(96.0);

            let x = w * (tr.cx + tr.ax * (t * tr.fx + tr.px_phase).sin());
            let y = h * (tr.cy + tr.ay * (t * tr.fy + tr.py_phase).cos());

            let orb_bounds = Bounds {
                origin: point(
                    bounds.origin.x + px(x - diam * 0.5),
                    bounds.origin.y + px(y - diam * 0.5),
                ),
                size: size(px(diam), px(diam)),
            };
            let alpha = (tr.alpha_base + tr.alpha_amp * (t * tr.alpha_freq + tr.py_phase).cos())
                .clamp(0.15, 0.80);
            let mut color = backdrop.orbs[i];
            color.a = alpha;

            let shadow = BoxShadow {
                color,
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(blur),
                spread_radius: px(0.0),
                inset: false,
            };
            window.paint_drop_shadows(orb_bounds, Corners::all(px(diam * 0.5)), &[shadow]);
        }

        // 4. Adaptive readability scrim so white lyrics stay crisp on any cover.
        let scrim = hsla(0.0, 0.0, 0.0, backdrop.scrim_alpha);
        window.paint_quad(fill(bounds, scrim));
    });
}

/// Chroma-weighted mean RGB over a normalized rectangle `[x0, x1] × [y0, y1]`.
fn sample_zone(img: &RgbaImage, x0: f32, y0: f32, x1: f32, y1: f32) -> (f32, f32, f32) {
    let w = img.width() as f32;
    let h = img.height() as f32;
    let px0 = ((x0 * w).floor() as u32).min(img.width().saturating_sub(1));
    let py0 = ((y0 * h).floor() as u32).min(img.height().saturating_sub(1));
    let px1 = ((x1 * w).ceil() as u32).clamp(px0 + 1, img.width());
    let py1 = ((y1 * h).ceil() as u32).clamp(py0 + 1, img.height());

    let (mut sr, mut sg, mut sb, mut sw) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
    for y in py0..py1 {
        for x in px0..px1 {
            let p = img.get_pixel(x, y);
            let (r, g, b) = (p[0] as f32 / 255., p[1] as f32 / 255., p[2] as f32 / 255.);
            let (_, s, l) = rgb_to_hsl(r, g, b);
            // Favour chromatic mid-tones over near-black / near-white borders.
            let mid_weight = 1.0 - (2.0 * l - 1.0).abs() * 0.65;
            let weight = 0.15 + s * 2.4 * mid_weight;
            sr += r * weight;
            sg += g * weight;
            sb += b * weight;
            sw += weight;
        }
    }
    if sw <= 1e-6 {
        (0.15, 0.15, 0.18)
    } else {
        (sr / sw, sg / sw, sb / sw)
    }
}

/// Grade an extracted orb swatch so it glows richly without washing out white text.
fn grade_orb_color(r: f32, g: f32, b: f32, is_monochrome: bool) -> Hsla {
    let (h, s, l) = rgb_to_hsl(r, g, b);
    let out_s = if is_monochrome {
        (s * 1.1).clamp(0.0, 0.12)
    } else {
        (s * 1.38 + 0.10).clamp(0.18, 0.90)
    };
    // Soft-compress luminance into a lush dark-mode glow band.
    let out_l = (0.20 + 0.30 * (l / (l + 0.45))).clamp(0.18, 0.48);
    hsla(h, out_s, out_l, 1.0)
}

/// Grade a deep atmospheric base tone derived from the cover.
fn grade_base_color(r: f32, g: f32, b: f32, is_monochrome: bool, target_l: f32) -> Hsla {
    let (h, s, l) = rgb_to_hsl(r, g, b);
    let out_s = if is_monochrome {
        (s * 0.8).clamp(0.0, 0.08)
    } else {
        (s * 0.85 + 0.08).clamp(0.12, 0.62)
    };
    let out_l = (target_l * (0.7 + 0.6 * l)).clamp(0.05, 0.15);
    hsla(h, out_s, out_l, 1.0)
}

/// Convert a blurred RGBA cover into a color-graded straight-alpha BGRA
/// `RenderImage` ready for GPUI's texture atlas.
fn build_wash_texture(
    blurred: &RgbaImage,
    is_monochrome: bool,
    rotate_180: bool,
    alpha: u8,
) -> Arc<RenderImage> {
    let (w, h) = blurred.dimensions();
    let mut bgra = RgbaImage::new(w, h);
    for y in 0..h {
        let sy = if rotate_180 { h - 1 - y } else { y };
        for x in 0..w {
            let sx = if rotate_180 { w - 1 - x } else { x };
            let p = blurred.get_pixel(sx, sy);
            let (r, g, b) = (p[0] as f32 / 255., p[1] as f32 / 255., p[2] as f32 / 255.);
            let (hue, sat, lit) = rgb_to_hsl(r, g, b);
            let gs = if is_monochrome {
                (sat * 1.05).clamp(0.0, 0.10)
            } else {
                (sat * 1.35 + 0.06).clamp(0.10, 0.88)
            };
            let gl = (0.09 + 0.34 * (lit / (lit + 0.50))).clamp(0.08, 0.42);
            let (or, og, ob) = hsl_to_rgb(hue, gs, gl);
            // GPUI `RenderImage` pixels are BGRA (straight alpha).
            bgra.put_pixel(
                x,
                y,
                image::Rgba([
                    (ob * 255.0).round() as u8,
                    (og * 255.0).round() as u8,
                    (or * 255.0).round() as u8,
                    alpha,
                ]),
            );
        }
    }
    Arc::new(RenderImage::new(vec![Frame::new(bgra)]))
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Convert sRGB `[0, 1]` channels to HSL (`h`, `s`, `l` all in `[0, 1]`).
fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if (max - r).abs() < 1e-6 {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) / 6.0
    } else if (max - g).abs() < 1e-6 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    (h.rem_euclid(1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

/// Convert HSL (`[0, 1]`) back to sRGB (`[0, 1]`).
fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s < 1e-6 {
        return (l, l, l);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue_ch = |mut t: f32| {
        t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    (hue_ch(h + 1.0 / 3.0), hue_ch(h), hue_ch(h - 1.0 / 3.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid_image(r: u8, g: u8, b: u8) -> DynamicImage {
        let buf = RgbaImage::from_pixel(64, 64, image::Rgba([r, g, b, 255]));
        DynamicImage::ImageRgba8(buf)
    }

    #[test]
    fn bright_white_cover_stays_dark_and_monochrome_for_lyrics_legibility() {
        let img = solid_image(255, 255, 255);
        let bd = LyricsBackdrop::from_image(&img, 1);
        assert!(bd.base_top.l <= 0.16);
        assert!(bd.base_bottom.l <= 0.16);
        assert!(bd.scrim_alpha >= 0.35);
        for orb in &bd.orbs {
            assert!(
                orb.s <= 0.12,
                "white cover should stay monochrome, got s={}",
                orb.s
            );
            assert!(orb.l <= 0.50, "orb too bright for white text: l={}", orb.l);
        }
        assert!(bd.wash_a.is_some() && bd.wash_b.is_some());
    }

    #[test]
    fn vibrant_split_cover_preserves_distinct_regional_hues() {
        let mut buf = RgbaImage::new(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                let px = if x < 32 {
                    image::Rgba([230, 35, 50, 255]) // crimson left
                } else {
                    image::Rgba([30, 175, 240, 255]) // cyan right
                };
                buf.put_pixel(x, y, px);
            }
        }
        let bd = LyricsBackdrop::from_image(&DynamicImage::ImageRgba8(buf), 42);
        // Top-left orb (0) vs top-right orb (1) should have very different hues.
        let dh = (bd.orbs[0].h - bd.orbs[1].h).abs();
        let hue_dist = dh.min(1.0 - dh);
        assert!(
            hue_dist > 0.25,
            "expected distinct regional hues, got dist={hue_dist}"
        );
        assert!(bd.orbs[0].s > 0.45 && bd.orbs[1].s > 0.45);
    }

    #[test]
    fn crossfade_completes_and_retires_old_textures() {
        let mut state = LyricsBgState::new(0x7c3aed);
        let bd1 = LyricsBackdrop::from_image(&solid_image(200, 40, 80), 10);
        let bd2 = LyricsBackdrop::from_image(&solid_image(40, 120, 220), 20);

        state.set_backdrop(bd1);
        // Replacing while previous was accent (no RenderImages) retires nothing yet.
        state.advance_dt(1.0, true);
        assert!(state.prev.is_none());

        state.set_backdrop(bd2);
        assert!(state.prev.is_some());
        // Mid-transition: still crossfading.
        state.advance_dt(0.3, true);
        assert!(state.prev.is_some());
        assert!(state.mix > 0.2 && state.mix < 0.5);

        // Finish transition: old bd1's two wash RenderImages should be retired.
        state.advance_dt(0.8, true);
        assert!(state.prev.is_none());
        assert_eq!(state.retired.len(), 2);
    }

    #[test]
    fn same_key_does_not_restart_crossfade() {
        let mut state = LyricsBgState::new(0x7c3aed);
        let bd1 = LyricsBackdrop::from_image(&solid_image(120, 40, 200), 99);
        state.set_backdrop(bd1.clone());
        state.advance_dt(1.2, true);
        assert!(state.prev.is_none());
        state.set_backdrop(bd1);
        assert!(state.prev.is_none());
    }

    #[test]
    fn hsl_roundtrip_is_accurate() {
        for &(r, g, b) in &[
            (0.9, 0.2, 0.3),
            (0.1, 0.8, 0.5),
            (0.2, 0.3, 0.95),
            (0.5, 0.5, 0.5),
        ] {
            let (h, s, l) = rgb_to_hsl(r, g, b);
            let (rr, gg, bb) = hsl_to_rgb(h, s, l);
            assert!((r - rr).abs() < 1e-4);
            assert!((g - gg).abs() < 1e-4);
            assert!((b - bb).abs() < 1e-4);
        }
    }
}
