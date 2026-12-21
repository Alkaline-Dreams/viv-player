//! The moving background of the Lyrics view: the cover's main colors, swirled
//! together like liquid.
//!
//! [`LyricsBackdrop`] holds the colors, picked once per cover on a background
//! thread. [`LyricsBgState`] moves them: every frame it has a small image of
//! the swirl drawn, which is stretched smoothly over the view. The
//! graphics card draws it, on a thread of its own so nothing waits for it;
//! without one that works, the processor draws a smaller image. The thread
//! starts with the app, so its graphics device is ready by the time it's first
//! shown, and stays for good, waiting while there's nothing to draw.
//!
//! The graphics card can also draw other styles from the same colors, which
//! move with the music. Those are in visuals.hlsl.

use std::{
    cell::Cell,
    rc::Rc,
    sync::{
        Arc,
        mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, Bounds, BoxShadow, ContentMask, Corners, Hsla, Pixels, RenderImage, Rgba, Size,
    Window, canvas, fill, point, prelude::*, px, rgb, size,
};
use image::{DynamicImage, Frame, RgbaImage, imageops};

use crate::{audio::spectrum::BANDS, settings::BackgroundStyle};

#[cfg(windows)]
use super::gpu::GpuSwirl;

/// Size of the swirl image when the processor draws it.
pub(super) const FIELD_W: u32 = 128;
pub(super) const FIELD_H: u32 = 80;
/// The least long edge of the one that the graphics card draws, and the most
/// pixels it has: a 1080p screen's worth. Every one drawn is copied a few
/// times on its way to the screen, so this is what keeps memory down. How much
/// of the screen's own size it is depends on the style.
const GPU_MIN_SIDE: u32 = 512;
const GPU_MAX_PIXELS: u32 = 1920 * 1080;
/// How strongly the liquid catches the light. Only the graphics card draws it.
#[cfg(windows)]
pub(super) const SHEEN: f32 = 1.;
/// After this long without drawing, the images drawn into are freed.
const IDLE: Duration = Duration::from_secs(10);
/// Spots of color that get swirled. Main colors cover several.
pub(super) const SPOTS: usize = 18;
/// How softly one color gives way to the next.
pub(super) const SOFTNESS: f32 = 0.015;
/// Layers of ripples that push the colors about.
pub(super) const RIPPLES: usize = 4;
/// Lights that drift upward in the Lanterns style.
pub(super) const LIGHTS: usize = 56;
/// How many lanterns a 16:9 view has. Wider ones have more, up to [`LIGHTS`].
const LANTERNS: f32 = 28.;
/// The most colors to pick from a cover.
const MAX_COLORS: usize = 6;
/// Covers are shrunk to this many pixels square to pick colors from.
const SAMPLE_PX: u32 = 32;
/// Crossfade duration when changing tracks, styles or when cover art arrives.
const CROSSFADE_SECS: f32 = 0.9;
/// Animation speed multiplier while paused.
const PAUSED_SPEED: f32 = 0.14;
/// And while playing. Lively liquid flow without distracting from the lyrics.
const PLAYING_SPEED: f32 = 0.46;
/// How quickly animation speed eases between playing and paused.
const SPEED_EASE_RATE: f32 = 3.5;

/// A color in Oklab, where equal distances look about equally different and
/// blends stay clean.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Lab {
    pub(super) l: f32,
    pub(super) a: f32,
    pub(super) b: f32,
}

impl Lab {
    /// From sRGB channels in `0..=1`.
    fn from_rgb([r, g, b]: [f32; 3]) -> Self {
        let linear = |c: f32| {
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        let (r, g, b) = (linear(r), linear(g), linear(b));
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        Self {
            l: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            a: 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            b: 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        }
    }

    fn to_linear(self) -> [f32; 3] {
        let l = (self.l + 0.396_337_78 * self.a + 0.215_803_76 * self.b).powi(3);
        let m = (self.l - 0.105_561_346 * self.a - 0.063_854_17 * self.b).powi(3);
        let s = (self.l - 0.089_484_18 * self.a - 1.291_485_5 * self.b).powi(3);
        [
            4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s,
            -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
        ]
    }

    /// To sRGB channels in `0..=1`.
    fn to_rgb(self) -> [f32; 3] {
        self.to_linear().map(|c| {
            let c = c.clamp(0., 1.);
            if c <= 0.003_130_8 {
                c * 12.92
            } else {
                1.055 * c.powf(1. / 2.4) - 0.055
            }
        })
    }

    fn chroma(self) -> f32 {
        self.a.hypot(self.b)
    }

    /// Squared perceptual distance in Oklab (avoids `sqrt` in hot loops).
    #[inline]
    fn distance_sq(self, other: Self) -> f32 {
        let l = (self.l - other.l) * 0.5;
        let a = self.a - other.a;
        let b = self.b - other.b;
        l * l + a * a + b * b
    }

    /// How different two colors look, minding hue more than brightness.
    fn distance(self, other: Self) -> f32 {
        self.distance_sq(other).sqrt()
    }

    fn mix(self, other: Self, t: f32) -> Self {
        Self {
            l: self.l + (other.l - self.l) * t,
            a: self.a + (other.a - self.a) * t,
            b: self.b + (other.b - self.b) * t,
        }
    }

    /// The same brightness for every color, so that none glares.
    fn tint(self) -> u32 {
        const LIGHT: f32 = 0.44;
        const MOST_CHROMA: f32 = 0.13;
        let scale = (MOST_CHROMA / self.chroma().max(MOST_CHROMA)).min(1.);
        let color = Self {
            l: LIGHT,
            a: self.a * scale,
            b: self.b * scale,
        };
        let [r, g, b] = color.to_rgb().map(|c| (c * 255.).round() as u32);
        (r << 16) | (g << 8) | b
    }

    /// Dark enough to read white lyrics on, with velvet darks and jewel-toned color.
    fn graded(self) -> Self {
        let l = 0.15 + 0.37 * self.l.clamp(0., 1.);
        // Nearly gray colors would look tinted if they only got darker.
        let vivid = (self.chroma() / 0.08).min(1.);
        let gray = (l / self.l.max(l)) * 0.8;
        let mut scale = gray + (1.24 - gray) * vivid;
        loop {
            let color = Self {
                l,
                a: self.a * scale,
                b: self.b * scale,
            };
            // Ease off colors the screen can't show at this brightness.
            let fits = |c: f32| (-0.001..=1.).contains(&c);
            if scale < 0.05 || color.to_linear().into_iter().all(fits) {
                return color;
            }
            scale *= 0.94;
        }
    }
}

/// The cover's main colors, each with the share of the cover it stands for.
fn main_colors(img: &DynamicImage) -> Vec<(Lab, f32)> {
    /// Pixels this close count as the same color.
    const SAME: f32 = 0.065;
    /// Picked colors are at least this far apart.
    const APART: f32 = 0.085;
    /// Ignore colors with less of the cover than this.
    const MIN_SHARE: f32 = 0.012;

    let pixels: Vec<Lab> = img
        .resize_exact(SAMPLE_PX, SAMPLE_PX, imageops::FilterType::Triangle)
        .to_rgb8()
        .pixels()
        .map(|p| Lab::from_rgb(p.0.map(|c| f32::from(c) / 255.)))
        .collect();
    let total = pixels.len() as f32;
    // How much of the cover looks like each pixel. Colorful parts count for
    // more than black, white and gray ones.
    // Symmetric upper-triangle count halves the pairwise Oklab distance checks.
    const SAME_SQ: f32 = SAME * SAME;
    const APART_SQ: f32 = APART * APART;
    let mut alike = vec![1_usize; pixels.len()];
    for i in 0..pixels.len() {
        let p = pixels[i];
        for j in (i + 1)..pixels.len() {
            if p.distance_sq(pixels[j]) < SAME_SQ {
                alike[i] += 1;
                alike[j] += 1;
            }
        }
    }
    let scores: Vec<(f32, f32)> = pixels
        .iter()
        .zip(alike)
        .map(|(p, count)| {
            let share = count as f32 / total;
            (share, share.sqrt() * (0.06 + p.chroma()))
        })
        .collect();

    let mut picked: Vec<Lab> = Vec::new();
    while picked.len() < MAX_COLORS {
        let best = pixels
            .iter()
            .zip(&scores)
            .filter_map(|(p, &(share, score))| {
                if share < MIN_SHARE {
                    return None;
                }
                let nearest_sq = picked
                    .iter()
                    .map(|c| p.distance_sq(*c))
                    .fold(f32::MAX, f32::min);
                // Prefer colors unlike the ones already picked.
                (nearest_sq >= APART_SQ).then(|| (*p, score * nearest_sq.sqrt().min(0.3)))
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        match best {
            Some((color, _)) => picked.push(color),
            None => break,
        }
    }
    if picked.is_empty() {
        // Confetti: no color has a real share, so use the average.
        let sum = pixels.iter().fold(Lab::default(), |s, p| Lab {
            l: s.l + p.l / total,
            a: s.a + p.a / total,
            b: s.b + p.b / total,
        });
        picked.push(sum);
    }

    let mut shares = vec![0.; picked.len()];
    for p in &pixels {
        let nearest = (0..picked.len())
            .min_by(|&a, &b| {
                p.distance_sq(picked[a])
                    .total_cmp(&p.distance_sq(picked[b]))
            })
            .unwrap_or(0);
        shares[nearest] += 1. / total;
    }
    picked.into_iter().zip(shares).collect()
}

/// Hand the spots out to the colors: one each, then more to the main ones.
fn fill_spots(colors: &[(Lab, f32)]) -> [Lab; SPOTS] {
    let mut counts = vec![0_usize; colors.len()];
    std::array::from_fn(|spot| {
        let ix = if spot < colors.len() {
            spot
        } else {
            // The square root keeps a big background from taking over.
            let want = |ix: usize| colors[ix].1.sqrt() / (counts[ix] + 1) as f32;
            (0..colors.len())
                .max_by(|&a, &b| want(a).total_cmp(&want(b)))
                .unwrap_or(0)
        };
        counts[ix] += 1;
        colors[ix].0
    })
}

/// Reorder the first spots so that each is as much like the ones beside it as
/// can be, going around, with the main color still first. Neighbors get blended
/// into each other, and opposite colors would turn gray.
fn line_up(spots: &mut [Lab; SPOTS]) {
    fn search(order: &mut [Lab], from: usize, length: f32, best: &mut (f32, Vec<Lab>)) {
        if length >= best.0 {
            return;
        }
        if from == order.len() {
            let length = length + order[from - 1].distance(order[0]);
            if length < best.0 {
                *best = (length, order.to_vec());
            }
            return;
        }
        for next in from..order.len() {
            order.swap(from, next);
            let step = order[from - 1].distance(order[from]);
            search(order, from + 1, length + step, best);
            order.swap(from, next);
        }
    }
    let around = &mut spots[..MAX_COLORS];
    let mut best = (f32::MAX, around.to_vec());
    search(around, 1, 0., &mut best);
    around.copy_from_slice(&best.1);
}

/// The colors to swirl for one cover.
#[derive(Clone)]
pub struct LyricsBackdrop {
    pub(super) spots: [Lab; SPOTS],
    /// Stable identity key so identical covers don't restart crossfades.
    key: u64,
}

impl LyricsBackdrop {
    /// Pick the colors of a cover. Call this on a background thread.
    pub fn from_image(img: &DynamicImage, key: u64) -> Self {
        let mut colors = main_colors(img);
        for (color, _) in &mut colors {
            *color = color.graded();
        }
        // Covers with one or two colors get darker and lighter shades of them,
        // so there is still something to swirl.
        if colors.len() < 3 {
            for (color, share) in colors.clone() {
                for shade in [0.62, 1.2] {
                    let shaded = Lab {
                        l: color.l * shade,
                        a: color.a * shade.min(1.),
                        b: color.b * shade.min(1.),
                    };
                    colors.push((shaded, share * 0.5));
                }
            }
        }
        let mut spots = fill_spots(&colors);
        line_up(&mut spots);
        Self {
            spots,
            key: key & !(1_u64 << 63),
        }
    }

    /// Shades around the accent color, for songs without a cover.
    pub fn from_accent(accent_rgb: u32) -> Self {
        let accent: Hsla = rgb(accent_rgb).into();
        let shade = |turn: f32, light: f32, share: f32| {
            let color = Rgba::from(Hsla {
                h: (accent.h + turn).rem_euclid(1.),
                l: light,
                ..accent
            });
            let color = Lab::from_rgb([color.r, color.g, color.b]);
            (color.graded(), share)
        };
        Self {
            spots: fill_spots(&[
                shade(0., 0.5, 0.35),
                shade(0., 0.08, 0.35),
                shade(0.07, 0.45, 0.15),
                shade(-0.08, 0.3, 0.15),
            ]),
            key: u64::from(accent_rgb) | (1_u64 << 63),
        }
    }

    /// The color to tint the rest of the app with: one that there's a lot of,
    /// but a lively one over a bigger dull one.
    pub fn tint(&self) -> u32 {
        let weight = |spot: &Lab| {
            let share = self.spots.iter().filter(|other| *other == spot).count();
            (share as f32).sqrt() * (0.01 + spot.chroma())
        };
        let best = self
            .spots
            .iter()
            .max_by(|a, b| weight(a).total_cmp(&weight(b)));
        best.copied().unwrap_or_default().tint()
    }

    fn is_accent_fallback(&self) -> bool {
        (self.key & (1_u64 << 63)) != 0
    }
}

/// `color` as bright as the tints that covers give.
pub fn tint_of(color: u32) -> u32 {
    let c = rgb(color);
    Lab::from_rgb([c.r, c.g, c.b]).tint()
}

/// What's behind the lights in the styles other than liquid: all of the cover's
/// colors together, nearly black.
pub(super) fn night(spots: &[Lab; SPOTS]) -> Lab {
    let mean = spots.iter().fold(Lab::default(), |sum, spot| Lab {
        l: 0.17,
        a: sum.a + spot.a / SPOTS as f32,
        b: sum.b + spot.b / SPOTS as f32,
    });
    let scale = 0.6 * (0.06 / mean.chroma().max(0.06));
    Lab {
        a: mean.a * scale,
        b: mean.b * scale,
        ..mean
    }
}

/// An image of one color, as small as the processor's.
pub(super) fn plain_image(color: Lab) -> RgbaImage {
    let [r, g, b] = color.to_rgb().map(|c| (c * 255.).round() as u8);
    RgbaImage::from_pixel(FIELD_W, FIELD_H, image::Rgba([b, g, r, 255]))
}

/// Which style to draw, part way through a change or not, and to what music.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Scene {
    /// The style being changed from. `None` is just the dark color behind the
    /// lights.
    pub(super) from: Option<BackgroundStyle>,
    pub(super) style: BackgroundStyle,
    /// How far the change is, from 0 to 1.
    pub(super) mix: f32,
    /// How loud the music is, from bass to treble.
    pub(super) bands: [f32; BANDS],
    /// How many times bigger it's shown than drawn, across and down.
    pub(super) stretch: [f32; 2],
}

impl Scene {
    pub(super) const fn only(style: BackgroundStyle, bands: [f32; BANDS]) -> Self {
        Self {
            from: None,
            style,
            mix: 1.,
            bands,
            stretch: [1.; 2],
        }
    }

    /// How much of `style` there is in it.
    fn share(&self, style: BackgroundStyle) -> f32 {
        let part = |is: bool, share: f32| if is { share } else { 0. };
        part(self.style == style, self.mix) + part(self.from == Some(style), 1. - self.mix)
    }
}

/// Pushes everything sideways along a wave, in two directions.
#[derive(Clone, Copy)]
pub(super) struct Ripple {
    /// The direction it runs in.
    pub(super) sin: f32,
    pub(super) cos: f32,
    /// How close together the waves are, and how far they push.
    pub(super) tight: f32,
    pub(super) push: f32,
    /// How far along each of the two waves is.
    pub(super) across: f32,
    pub(super) down: f32,
}

/// Where everything is at one moment.
pub(super) struct Motion {
    pub(super) places: [(f32, f32); SPOTS],
    pub(super) ripples: [Ripple; RIPPLES],
    /// Angles that go around at speeds of their own.
    pub(super) clocks: [f32; BANDS],
    /// Where each lantern is, its size and brightness.
    pub(super) lights: [[f32; 4]; LIGHTS],
    /// How many times as wide as tall the view is.
    pub(super) aspect: f32,
}

impl Motion {
    pub(super) fn at(t: f64, aspect: f32) -> Self {
        let wave = |speed: f64, start: f64| (t * speed + start).sin() as f32;
        let aspect = aspect.clamp(0.4, 4.);

        // Spots start spread out evenly, like sunflower seeds. Each wanders on its
        // own; the speeds never line up, so the paths don't repeat.
        let places: [(f32, f32); SPOTS] = std::array::from_fn(|i| {
            let n = i as f32 + 0.5;
            let far = (n / SPOTS as f32).sqrt() * 0.62;
            let angle = n * 2.399_963;
            let seed = f64::from(n);
            let pace = 1. + 0.45 * (seed * 4.7).sin();
            let drift = |a: f64, b: f64| {
                0.17 * wave(a * pace, seed * 2.3 + a * 40.) + 0.10 * wave(b * pace, seed * 5.1)
            };
            (
                (far * angle.cos() + drift(0.17, 0.41)) * aspect,
                far * angle.sin() + drift(0.21, 0.37),
            )
        });
        // Ripples from broad curling currents to fine liquid eddies:
        // (direction, tightness, push, and how far along it is across and down).
        let ripples = [
            (0.4_f32, 2.4_f32, 0.25_f32, 0.17, 0.21),
            (1.7, 4.6, 0.16, 0.24, 0.19),
            (2.9, 8.2, 0.09, 0.29, 0.34),
            (4.4, 14., 0.042, 0.37, 0.31),
        ]
        .map(|(slant, tight, push, across, down)| {
            // Surging and easing off, rather than sliding by evenly.
            let along = |speed: f64| {
                let t = t * speed + f64::from(slant) * 3. + 1.1 * (t * speed * 0.61).sin();
                t.rem_euclid(std::f64::consts::TAU) as f32
            };
            let (sin, cos) = slant.sin_cos();
            Ripple {
                sin,
                cos,
                tight,
                push,
                across: along(across),
                down: along(down),
            }
        });
        let clocks = [0.31, 0.43, 0.37, 0.53, 0.47, 0.61, 0.41, 0.57]
            .map(|speed: f64| (t * speed + speed * 60.).rem_euclid(std::f64::consts::TAU) as f32);
        let lights = std::array::from_fn(|i| {
            let n = i as f64 + 1.;
            // Evenly spread, yet without a pattern.
            let spread = |by: f64| (n * by).fract();
            let size = 0.028 + 0.085 * spread(0.754_877_666).powi(2);
            // Near ones are bigger and pass faster.
            let risen = (spread(0.569_840_291) + t * (0.018 + 0.28 * size)).rem_euclid(1.);
            let sway = 0.035 * wave(0.23 + 0.2 * spread(0.327), n * 1.9);
            let across = (spread(0.618_033_989) as f32 - 0.5) * 1.1 * aspect + sway;
            // It fades in at the bottom and out again at the top.
            let seen = (risen * std::f64::consts::PI).sin().powf(0.7);
            let bright = 0.55 + 0.45 * spread(0.438);
            // Wider views have more, as far apart.
            let shown = (i as f32) < (LANTERNS * aspect / (16. / 9.)).max(LANTERNS);
            let bright = if shown { bright } else { 0. };
            [
                across,
                (0.66 - 1.32 * risen) as f32,
                size as f32,
                (seen * bright) as f32,
            ]
        });

        Self {
            places,
            ripples,
            clocks,
            lights,
            aspect,
        }
    }
}

/// Draw the swirl without the graphics card. The same as swirl.hlsl, minus the
/// sheen; keep the two in step.
pub(super) fn draw_swirl(spots: &[Lab; SPOTS], motion: &Motion) -> RgbaImage {
    let aspect = motion.aspect;
    RgbaImage::from_fn(FIELD_W, FIELD_H, |px, py| {
        let mut x = ((px as f32 + 0.5) / FIELD_W as f32 - 0.5) * aspect;
        let mut y = (py as f32 + 0.5) / FIELD_H as f32 - 0.5;
        for r in &motion.ripples {
            let (u, v) = (x * r.cos + y * r.sin, y * r.cos - x * r.sin);
            let du = r.push * (v * r.tight + r.across).sin();
            let dv = r.push * (u * r.tight + r.down).sin();
            x += du * r.cos - dv * r.sin;
            y += du * r.sin + dv * r.cos;
        }
        let mut sum = Lab::default();
        let mut total = 1e-9;
        for (spot, (sx, sy)) in spots.iter().zip(motion.places) {
            let (dx, dy) = (x - sx, y - sy);
            let weight = (SOFTNESS / (SOFTNESS + dx * dx + dy * dy)).powi(4);
            sum.l += spot.l * weight;
            sum.a += spot.a * weight;
            sum.b += spot.b * weight;
            total += weight;
        }
        let color = Lab {
            l: sum.l / total,
            a: sum.a / total,
            b: sum.b / total,
        };
        // Speckle by less than one step, so slow blends don't show bands.
        let speckle = ((px * 37 + py * 91) % 16) as f32 / 16.;
        let [r, g, b] = color.to_rgb().map(|c| (c * 255. + speckle) as u8);
        // GPUI wants blue first.
        image::Rgba([b, g, r, 255])
    })
}

/// What to draw.
struct Request {
    spots: [Lab; SPOTS],
    scene: Scene,
    phase: f64,
    aspect: f32,
    /// In pixels. The processor draws its own size instead.
    size: (u32, u32),
}

/// Draws images on its own thread, one at a time. When there has been nothing
/// to draw for a while, it frees what it drew into and waits.
struct Painter {
    requests: Sender<Request>,
    images: Receiver<RgbaImage>,
    busy: bool,
}

impl Painter {
    fn start() -> Self {
        let (requests, to_draw) = mpsc::channel::<Request>();
        let (done, images) = mpsc::channel();
        thread::spawn(move || {
            #[cfg(windows)]
            let mut gpu = GpuSwirl::new().ok();
            loop {
                let request = match to_draw.recv_timeout(IDLE) {
                    Ok(request) => request,
                    Err(RecvTimeoutError::Timeout) => {
                        #[cfg(windows)]
                        if let Some(gpu) = &mut gpu {
                            gpu.rest();
                        }
                        match to_draw.recv() {
                            Ok(request) => request,
                            Err(_) => break,
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                let Request {
                    spots,
                    scene,
                    phase,
                    aspect,
                    size,
                } = request;
                let motion = Motion::at(phase, aspect);
                #[cfg(windows)]
                let image = {
                    let drawn = gpu
                        .as_mut()
                        .and_then(|gpu| gpu.draw(size, &spots, &motion, &scene, SHEEN).ok());
                    if drawn.is_none() && gpu.is_some() {
                        // The driver may have restarted. This one is drawn
                        // without it, and the next thread tries it again.
                        let image = draw_swirl(&spots, &motion);
                        let _ = done.send(image);
                        break;
                    }
                    drawn
                };
                #[cfg(not(windows))]
                let image = {
                    let _ = (size, scene);
                    None
                };
                let image = image.unwrap_or_else(|| draw_swirl(&spots, &motion));
                if done.send(image).is_err() {
                    break;
                }
            }
        });
        Self {
            requests,
            images,
            busy: false,
        }
    }
}

/// Live animation & crossfade state for the Lyrics background.
pub struct LyricsBgState {
    current: LyricsBackdrop,
    /// The colors being blended away from.
    from: [Lab; SPOTS],
    mix: f32,
    /// Seconds of movement so far.
    phase: f64,
    /// Smoothed playback-aware speed multiplier.
    speed: f32,
    last_tick: Option<Instant>,
    /// Off, the view is one plain color.
    liquid: bool,
    /// How many times its usual speed it moves at.
    pace: f32,
    /// The style to change to once any earlier change is done.
    wanted: BackgroundStyle,
    scene: Scene,
    painter: Option<Painter>,
    /// How big the view was when last drawn.
    view: Rc<Cell<Size<Pixels>>>,
    /// Where in the window to draw it, while it's on screen.
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
    image: Option<Arc<RenderImage>>,
    /// The image before that, kept until the new one is on screen.
    retired: Option<Arc<RenderImage>>,
}

impl LyricsBgState {
    pub fn new(accent_rgb: u32) -> Self {
        let current = LyricsBackdrop::from_accent(accent_rgb);
        Self {
            from: current.spots,
            current,
            mix: 1.0,
            phase: 7.3,
            speed: PAUSED_SPEED,
            last_tick: None,
            liquid: true,
            pace: 1.,
            wanted: BackgroundStyle::Liquid,
            scene: Scene::only(BackgroundStyle::Liquid, [0.; BANDS]),
            // Started now, so that the graphics device is ready before it's needed.
            painter: Some(Painter::start()),
            view: Rc::default(),
            area: Rc::default(),
            image: None,
            retired: None,
        }
    }

    /// The colors right now, part way through a crossfade or not.
    fn spots(&self) -> [Lab; SPOTS] {
        let t = smoothstep(self.mix);
        std::array::from_fn(|i| self.from[i].mix(self.current.spots[i], t))
    }

    /// Transition smoothly to a new backdrop (no-op if its key already matches).
    pub fn set_backdrop(&mut self, next: LyricsBackdrop) {
        if self.current.key == next.key {
            return;
        }
        self.from = self.spots();
        self.current = next;
        self.mix = 0.0;
    }

    /// Change to a new backdrop at once, while it isn't on screen, so that the
    /// page opens with the right colors.
    pub fn jump_to(&mut self, next: LyricsBackdrop) {
        if self.current.key == next.key {
            return;
        }
        self.from = next.spots;
        self.current = next;
        self.mix = 1.0;
        // It has the old colors. [`Self::pause`] hands it over to be freed.
        if let Some(image) = self.image.take() {
            self.retired = Some(image);
        }
    }

    /// If currently displaying a fallback accent backdrop, keep it synced with
    /// the user's chosen accent colour (without disturbing a track's cover
    /// backdrop while the next track's metadata is still loading).
    pub fn sync_accent_fallback(&mut self, accent_rgb: u32) {
        if self.current.is_accent_fallback() {
            self.set_backdrop(LyricsBackdrop::from_accent(accent_rgb));
        }
    }

    /// Turn the liquid on or off and set its speed. Returns whether it was
    /// turned on or off just now.
    pub fn set_liquid(&mut self, on: bool, pace: f32) -> bool {
        self.pace = pace;
        std::mem::replace(&mut self.liquid, on) != on
    }

    /// What it should look like, and how loud the music is from bass to treble.
    pub fn set_scene(&mut self, style: BackgroundStyle, bands: [f32; BANDS]) {
        self.wanted = style;
        self.scene.bands = bands;
    }

    /// Whether it has anything new to draw.
    pub fn moving(&self) -> bool {
        self.liquid || self.mix < 1. || self.retired.is_some()
    }

    /// Call while the background isn't shown. Returning then doesn't cause a
    /// large time jump. The thread that draws stays, ready for then. The last
    /// image is kept to show on returning, until there's a new one. Returns an
    /// image that can be freed.
    pub fn pause(&mut self) -> Option<Arc<RenderImage>> {
        self.last_tick = None;
        self.retired.take()
    }

    /// Move on to the current frame. Returns an image that is no longer shown
    /// and can be freed. `scale` is the number of pixels on screen per pixel of
    /// the view.
    pub fn step(&mut self, playing: bool, scale: f32) -> Option<Arc<RenderImage>> {
        let view = self.view.get();
        let aspect = if view.height > px(0.) {
            view.width / view.height
        } else {
            1.6
        };
        let now = Instant::now();
        let dt = self
            .last_tick
            .map(|prev| now.saturating_duration_since(prev))
            .unwrap_or(Duration::ZERO)
            .as_secs_f32()
            .min(0.1);
        self.last_tick = Some(now);
        self.advance_dt(dt, playing);

        if !self.liquid {
            return std::mem::replace(&mut self.retired, self.image.take());
        }
        let drawn = match self.painter.as_mut().map(|p| p.images.try_recv()) {
            Some(Ok(image)) => {
                if let Some(painter) = &mut self.painter {
                    painter.busy = false;
                }
                Some(image)
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.painter = None;
                None
            }
            Some(Err(TryRecvError::Empty)) | None => None,
        };
        // Starting up takes a moment, so the very first one is drawn here. The
        // styles that only the graphics card draws light up from the dark.
        let drawn = drawn.or_else(|| {
            self.image.is_none().then(|| {
                self.scene = Scene::only(self.wanted, self.scene.bands);
                if self.wanted == BackgroundStyle::Liquid {
                    draw_swirl(&self.spots(), &Motion::at(self.phase, aspect))
                } else {
                    self.scene.mix = 0.;
                    plain_image(night(&self.spots()))
                }
            })
        });
        // While one style changes into another, both get the size that the more
        // detailed one needs.
        let from = self.scene.from.filter(|_| self.scene.mix < 1.);
        let (was, is) = (
            from.map_or((0., 0.), BackgroundStyle::detail),
            self.scene.style.detail(),
        );
        let size = pixel_size(view, scale, (was.0.max(is.0), was.1.max(is.1)));
        let stretch = [
            f32::from(view.width) * scale / size.0 as f32,
            f32::from(view.height) * scale / size.1 as f32,
        ];
        self.request_image(aspect, size, stretch);
        self.show(drawn?)
    }

    /// Have the next image drawn, if the last one is done.
    fn request_image(&mut self, aspect: f32, size: (u32, u32), stretch: [f32; 2]) {
        if self.painter.as_ref().is_some_and(|p| p.busy) {
            return;
        }
        let request = Request {
            spots: self.spots(),
            scene: Scene {
                mix: smoothstep(self.scene.mix),
                stretch,
                ..self.scene
            },
            phase: self.phase,
            aspect,
            size,
        };
        let painter = self.painter.get_or_insert_with(Painter::start);
        if painter.requests.send(request).is_ok() {
            painter.busy = true;
        } else {
            // It just ended. Start another next time.
            self.painter = None;
        }
    }

    /// Switch to a new image. Returns one that can be freed.
    fn show(&mut self, image: RgbaImage) -> Option<Arc<RenderImage>> {
        let next = Arc::new(RenderImage::new(vec![Frame::new(image)]));
        std::mem::replace(&mut self.retired, self.image.replace(next))
    }

    /// Pure deterministic step helper (used by unit tests as well as `step`).
    fn advance_dt(&mut self, dt: f32, playing: bool) {
        let target_speed = if playing { PLAYING_SPEED } else { PAUSED_SPEED };
        let blend = (dt * SPEED_EASE_RATE).min(1.0);
        self.speed += (target_speed - self.speed) * blend;
        self.phase += f64::from(dt * self.speed * self.pace);
        self.mix = (self.mix + dt / CROSSFADE_SECS).min(1.0);
        if self.scene.mix < 1. {
            self.scene.mix = (self.scene.mix + dt / CROSSFADE_SECS).min(1.);
        } else if self.scene.style != self.wanted {
            self.scene.from = Some(self.scene.style);
            self.scene.style = self.wanted;
            self.scene.mix = 0.;
        }
    }

    /// The size of the Lyrics view; zero until it has been drawn once.
    pub fn view_size(&self) -> Size<Pixels> {
        self.view.get()
    }

    /// Invisible, to fill the area the background is for. Tells how big the
    /// view is, so that even its first frame is laid out right, and while it's
    /// `shown`, where [`Self::render`] is to draw it. That's known once the
    /// window is laid out, before anything is drawn.
    pub fn place(&self, shown: bool) -> AnyElement {
        let (view, area) = (self.view.clone(), self.area.clone());
        canvas(
            move |bounds, _, _| {
                view.set(bounds.size);
                area.set(shown.then_some(bounds));
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full()
        .into_any_element()
    }

    /// The background, to go under the whole window, drawn where
    /// [`Self::place`] says: the capped HLSL image stretched smoothly by the
    /// GPU. The liquid is layered with native analytical GPU Gaussian glow orbs
    /// for depth.
    pub fn render(&self) -> AnyElement {
        let area = self.area.clone();
        let image = self.image.clone();
        let view = self.view.clone();
        let phase = self.phase as f32;
        let orb_share = smoothstep(self.scene.share(BackgroundStyle::Liquid));
        let stars = smoothstep(self.scene.share(BackgroundStyle::Nebula));
        let treble = self.scene.bands[BANDS - 1];
        let spots = self.spots();
        let spot_color = |i: usize| -> Hsla {
            let [r, g, b] = spots[i].to_rgb();
            Rgba { r, g, b, a: 1.0 }.into()
        };
        let orb_colors: [Hsla; 4] = [0, 2, 5, 11].map(spot_color);
        // The cover's main color.
        let plain = (!self.liquid).then(|| spot_color(0));
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let Some(bounds) = area.get() else {
                    return;
                };
                view.set(bounds.size);
                let w = f32::from(bounds.size.width);
                let h = f32::from(bounds.size.height);
                if w <= 1.0 || h <= 1.0 {
                    return;
                }
                if let Some(color) = plain {
                    window.paint_quad(fill(bounds, color));
                    return;
                }
                let corners = Corners::all(px(0.));
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    if let Some(image) = image {
                        // Slightly oversized so bilinear sampling never pulls
                        // from the outer atlas edge.
                        let edge_x = bounds.size.width / FIELD_W as f32;
                        let edge_y = bounds.size.height / FIELD_H as f32;
                        let stretched = Bounds {
                            origin: point(bounds.origin.x - edge_x, bounds.origin.y - edge_y),
                            size: size(
                                bounds.size.width + edge_x * 2.,
                                bounds.size.height + edge_y * 2.,
                            ),
                        };
                        let nebula = (stars > 0.).then(|| image.clone());
                        let _ = window.paint_image(stretched, stretched, corners, image, 0, false);
                        if let Some(nebula) = nebula {
                            paint_stars(bounds, &nebula, phase, treble, stars, window);
                        }
                    }

                    // Native GPUI analytical GPU Gaussian glow orbs with zero
                    // CPU/PCIe readback.
                    struct GlowOrb {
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
                    }
                    const ORBS: [GlowOrb; 4] = [
                        GlowOrb {
                            cx: 0.25,
                            cy: 0.30,
                            ax: 0.28,
                            ay: 0.24,
                            fx: 0.27,
                            fy: 0.19,
                            px_phase: 0.4,
                            py_phase: 1.3,
                            size_frac: 0.42,
                            blur_frac: 0.34,
                            alpha_base: 0.22,
                        },
                        GlowOrb {
                            cx: 0.74,
                            cy: 0.32,
                            ax: 0.26,
                            ay: 0.26,
                            fx: 0.21,
                            fy: 0.29,
                            px_phase: 2.1,
                            py_phase: 0.5,
                            size_frac: 0.46,
                            blur_frac: 0.38,
                            alpha_base: 0.20,
                        },
                        GlowOrb {
                            cx: 0.30,
                            cy: 0.72,
                            ax: 0.30,
                            ay: 0.22,
                            fx: 0.31,
                            fy: 0.17,
                            px_phase: 4.0,
                            py_phase: 2.9,
                            size_frac: 0.44,
                            blur_frac: 0.36,
                            alpha_base: 0.21,
                        },
                        GlowOrb {
                            cx: 0.72,
                            cy: 0.70,
                            ax: 0.27,
                            ay: 0.25,
                            fx: 0.18,
                            fy: 0.26,
                            px_phase: 1.5,
                            py_phase: 4.4,
                            size_frac: 0.40,
                            blur_frac: 0.34,
                            alpha_base: 0.19,
                        },
                    ];
                    if orb_share == 0. {
                        return;
                    }
                    let max_dim = w.max(h);
                    for (i, orb) in ORBS.iter().enumerate() {
                        let breathe = 1.0 + 0.10 * (phase * 0.23 + orb.px_phase).sin();
                        let diam = (max_dim * orb.size_frac * breathe).max(120.0);
                        let blur = (max_dim * orb.blur_frac).max(110.0);
                        let x = w * (orb.cx + orb.ax * (phase * orb.fx + orb.px_phase).sin());
                        let y = h * (orb.cy + orb.ay * (phase * orb.fy + orb.py_phase).cos());
                        let orb_bounds = Bounds {
                            origin: point(
                                bounds.origin.x + px(x - diam * 0.5),
                                bounds.origin.y + px(y - diam * 0.5),
                            ),
                            size: size(px(diam), px(diam)),
                        };
                        let mut color = orb_colors[i];
                        color.a = (orb.alpha_base + 0.04 * (phase * 0.29 + orb.py_phase).cos())
                            .clamp(0.12, 0.28)
                            * orb_share;
                        let shadow = BoxShadow {
                            color,
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(blur),
                            spread_radius: px(0.),
                            inset: false,
                        };
                        window.paint_drop_shadows(
                            orb_bounds,
                            Corners::all(px(diam * 0.5)),
                            &[shadow],
                        );
                    }
                });
            },
        )
        .absolute()
        .inset_0()
        .size_full()
        .into_any_element()
    }
}

/// Stars to look at behind the dust of the Nebula style.
const STARS: u32 = 380;

struct StarSpec {
    x: f32,
    y: f32,
    big: f32,
    speed: f32,
    offset: f32,
    base_alpha: f32,
    side: f32,
    color: Hsla,
}

static STAR_FIELD: std::sync::LazyLock<Box<[StarSpec]>> = std::sync::LazyLock::new(|| {
    (0..STARS)
        .map(|star| {
            // Scattered at random, the same every time.
            let chance = |salt: u32| {
                let mut n = star.wrapping_mul(0x9e37_79b9) ^ salt.wrapping_mul(0x85eb_ca6b);
                n = (n ^ (n >> 15)).wrapping_mul(0x2c1b_3c6d);
                n = (n ^ (n >> 12)).wrapping_mul(0x297a_2d39);
                (n ^ (n >> 15)) as f32 / u32::MAX as f32
            };
            let big = chance(3).powi(9);
            StarSpec {
                x: chance(1),
                y: chance(2),
                big,
                speed: 1.1 + 2. * chance(4),
                offset: chance(5) * 40.,
                base_alpha: 0.25 + 0.55 * chance(6) + 0.6 * big,
                side: 1.3 + 1.7 * big,
                color: Hsla::from(rgb(if chance(7) < 0.5 { 0xdfe8ff } else { 0xfff1e0 })),
            }
        })
        .collect::<Vec<_>>()
        .into_boxed_slice()
});

/// Draw the stars over `nebula`, right on the window, so that they're as sharp
/// as it gets. Each hides where there's dust in front of it. `strength` is how
/// much of them to show and `treble` how loud that is, both from 0 to 1.
fn paint_stars(
    bounds: Bounds<Pixels>,
    nebula: &RenderImage,
    phase: f32,
    treble: f32,
    strength: f32,
    window: &mut Window,
) {
    let (Some(pixels), size_px) = (nebula.as_bytes(0), nebula.size(0)) else {
        return;
    };
    let (w, h) = (size_px.width.0 as usize, size_px.height.0 as usize);
    let (view_w, view_h) = (bounds.size.width, bounds.size.height);
    let treble_scale = (0.75 + 0.5 * treble) * strength;
    let glow_blur = px(5. + 4. * treble);
    for spec in STAR_FIELD.iter() {
        let at = (((spec.y * h as f32) as usize).min(h - 1) * w
            + ((spec.x * w as f32) as usize).min(w - 1))
            * 4;
        let dust = pixels[at].max(pixels[at + 1]).max(pixels[at + 2]);
        let clear = 1. - smoothstep((f32::from(dust) - 24.) / 70.);
        let twinkle = 0.75 + 0.25 * (phase * spec.speed + spec.offset).sin();
        let alpha = (spec.base_alpha * treble_scale * twinkle * clear).min(1.);
        if alpha < 0.02 {
            continue;
        }
        let side = px(spec.side);
        let middle = point(
            bounds.origin.x + view_w * spec.x,
            bounds.origin.y + view_h * spec.y,
        );
        let star = Bounds::centered_at(middle, size(side, side));
        let corners = Corners::all(side / 2.);
        if spec.big > 0.35 {
            let glow = BoxShadow {
                color: spec.color.opacity(alpha * 0.45),
                offset: point(px(0.), px(0.)),
                blur_radius: glow_blur,
                spread_radius: px(0.5),
                inset: false,
            };
            window.paint_drop_shadows(star, corners, &[glow]);
        }
        window.paint_quad(fill(star, spec.color.opacity(alpha)).corner_radii(corners));
    }
}

/// How big an image to draw for the view: `detail` of its size on screen across
/// and down, with a long edge of at least [`GPU_MIN_SIDE`], at most
/// [`GPU_MAX_PIXELS`], and never bigger than the view.
fn pixel_size(view: Size<Pixels>, scale: f32, (across, down): (f32, f32)) -> (u32, u32) {
    let w = (f32::from(view.width) * scale).max(1.);
    let h = (f32::from(view.height) * scale).max(1.);
    let (dw, dh) = (w * across, h * down);
    let ratio = (GPU_MIN_SIDE as f32 / dw.max(dh))
        .max(1.)
        .min((GPU_MAX_PIXELS as f32 / (dw * dh)).sqrt());
    (
        (dw * ratio).min(w).round().max(1.) as u32,
        (dh * ratio).min(h).round().max(1.) as u32,
    )
}
fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cover with vertical stripes of these colors and widths, 64 in all.
    fn striped(stripes: &[([u8; 3], u32)]) -> DynamicImage {
        let mut row = Vec::new();
        for &([r, g, b], width) in stripes {
            row.extend(std::iter::repeat_n(
                image::Rgba([r, g, b, 255]),
                width as usize,
            ));
        }
        assert_eq!(row.len(), 64);
        DynamicImage::ImageRgba8(RgbaImage::from_fn(64, 64, |x, _| row[x as usize]))
    }

    fn lab([r, g, b]: [u8; 3]) -> Lab {
        Lab::from_rgb([r, g, b].map(|c| f32::from(c) / 255.))
    }

    #[test]
    fn oklab_roundtrip_is_accurate() {
        for rgb in [[0.9, 0.2, 0.3], [0.1, 0.8, 0.5], [0.5; 3], [0.; 3], [1.; 3]] {
            for (was, is) in rgb.into_iter().zip(Lab::from_rgb(rgb).to_rgb()) {
                assert!((was - is).abs() < 2e-3, "{was} became {is}");
            }
        }
    }

    #[test]
    fn finds_every_main_color_even_small_bright_ones() {
        let stripes = [
            ([12, 12, 14], 34),
            ([220, 40, 50], 10),
            ([30, 120, 230], 8),
            ([240, 200, 40], 8),
            ([40, 170, 80], 4),
        ];
        let colors = main_colors(&striped(&stripes));
        for (stripe, _) in stripes {
            let nearest = colors
                .iter()
                .map(|(c, _)| c.distance(lab(stripe)))
                .fold(f32::MAX, f32::min);
            assert!(nearest < 0.07, "{stripe:?} missing from {colors:?}");
        }
        let shares: f32 = colors.iter().map(|(_, share)| share).sum();
        assert!((shares - 1.).abs() < 1e-3);
    }

    #[test]
    fn colors_stay_dark_enough_for_white_lyrics() {
        for color in [[255, 255, 255], [255, 240, 0], [0, 255, 255], [255, 0, 255]] {
            let backdrop = LyricsBackdrop::from_image(&striped(&[(color, 64)]), 1);
            for pixel in draw_swirl(&backdrop.spots, &Motion::at(3., 1.6)).pixels() {
                let [b, g, r, _] = pixel.0;
                assert!(lab([r, g, b]).l < 0.66, "{color:?} gave {:?}", pixel.0);
            }
        }
    }

    #[test]
    fn gray_covers_stay_gray() {
        let cover = striped(&[([255; 3], 20), ([128; 3], 24), ([5; 3], 20)]);
        for spot in LyricsBackdrop::from_image(&cover, 1).spots {
            assert!(spot.chroma() < 0.01, "{spot:?}");
        }
    }

    #[test]
    fn tints_are_equally_bright_and_keep_their_hue() {
        for color in [0xffffff, 0x000000, 0xffe000, 0x0000ff, 0xf06292] {
            let tint = tint_of(color);
            let c = rgb(tint);
            let lab = Lab::from_rgb([c.r, c.g, c.b]);
            assert!((lab.l - 0.44).abs() < 0.05, "{color:06x} gives {lab:?}");
        }
        let gray = tint_of(0xffffff);
        assert!((gray >> 16).abs_diff(gray & 0xff) < 4);
        let cover = LyricsBackdrop::from_image(&striped(&[([200, 30, 40], 64)]), 1);
        let red = rgb(cover.tint());
        assert!(red.r > red.g * 2. && red.r > red.b * 1.5);
    }

    #[test]
    fn one_color_covers_still_have_shades_to_swirl() {
        let backdrop = LyricsBackdrop::from_image(&striped(&[([200, 40, 80], 64)]), 1);
        let lights = backdrop.spots.map(|s| s.l);
        let spread =
            lights.iter().copied().fold(0., f32::max) - lights.iter().copied().fold(1., f32::min);
        assert!(spread > 0.1, "{lights:?}");
    }

    #[test]
    fn the_swirl_shows_all_colors_and_moves() {
        let spots = fill_spots(&[
            (lab([160, 20, 30]), 0.6),
            (lab([20, 60, 150]), 0.3),
            (lab([20, 120, 40]), 0.1),
        ]);
        let first = draw_swirl(&spots, &Motion::at(10., 1.6));
        for want in [[160, 20, 30], [20, 60, 150], [20, 120, 40]] {
            let near = first
                .pixels()
                .filter(|p| lab([p[2], p[1], p[0]]).distance(lab(want)) < 0.05)
                .count();
            assert!(near > 60, "only {near} pixels of {want:?}");
        }
        assert_ne!(first, draw_swirl(&spots, &Motion::at(11., 1.6)));
    }

    #[test]
    fn crossfade_is_smooth_even_when_interrupted() {
        let mut state = LyricsBgState::new(0x7c3aed);
        let cover = |rgb, key| LyricsBackdrop::from_image(&striped(&[(rgb, 64)]), key);
        state.set_backdrop(cover([200, 40, 80], 10));
        state.advance_dt(0.4, true);
        let before = state.spots();
        state.set_backdrop(cover([40, 120, 220], 20));
        for (was, is) in before.iter().zip(state.spots()) {
            assert!(was.distance(is) < 1e-4);
        }
        let end = cover([40, 120, 220], 20);
        state.advance_dt(1.0, true);
        assert!(state.spots()[0].distance(end.spots[0]) < 1e-4);
        // The same cover again changes nothing.
        state.set_backdrop(end);
        assert_eq!(state.mix, 1.);
    }

    #[test]
    fn an_image_is_freed_only_after_the_next_one_is_up() {
        let mut state = LyricsBgState::new(0x7c3aed);
        let mut redraw = || {
            let freed = state.show(RgbaImage::new(4, 4)).map(|i| i.id);
            (state.image.as_ref().unwrap().id, freed)
        };
        let (first, freed) = redraw();
        assert_eq!(freed, None);
        assert_eq!(redraw().1, None);
        assert_eq!(redraw().1, Some(first));
    }

    #[test]
    fn leaving_keeps_only_the_last_image() {
        let mut state = LyricsBgState::new(0x7c3aed);
        state.step(true, 1.);
        let first = state.image.as_ref().unwrap().id;
        state.show(RgbaImage::new(4, 4));
        let last = state.image.as_ref().unwrap().id;
        assert_eq!(state.pause().unwrap().id, first);
        assert!(state.painter.is_some() && state.pause().is_none());
        // It's still there on returning, rather than a plain one.
        state.step(true, 1.);
        assert_eq!(state.image.as_ref().unwrap().id, last);
    }

    #[test]
    fn turned_off_it_frees_its_images_and_still_changes_color() {
        let mut state = LyricsBgState::new(0x7c3aed);
        state.step(true, 1.);
        let image = state.image.as_ref().unwrap().id;
        assert!(state.set_liquid(false, 1.) && !state.set_liquid(false, 1.));
        assert!(state.step(true, 1.).is_none());
        assert_eq!(state.step(true, 1.).unwrap().id, image);
        assert!(state.image.is_none() && !state.moving());
        state.set_backdrop(LyricsBackdrop::from_accent(0x3fbf7f));
        assert!(state.moving());
        state.advance_dt(1., true);
        assert!(!state.moving());
    }

    #[test]
    fn speed_changes_how_far_it_moves() {
        let moved = |pace| {
            let mut state = LyricsBgState::new(0x7c3aed);
            state.set_liquid(true, pace);
            let start = state.phase;
            state.advance_dt(0.1, true);
            state.phase - start
        };
        assert!((moved(2.) / moved(1.) - 2.).abs() < 1e-3);
    }

    #[test]
    fn the_background_thread_keeps_new_images_coming() {
        let mut state = LyricsBgState::new(0x7c3aed);
        state.step(true, 1.);
        let first = state.image.as_ref().unwrap().id;
        let started = Instant::now();
        while state.image.as_ref().unwrap().id == first {
            assert!(started.elapsed() < Duration::from_secs(20), "nothing drawn");
            thread::sleep(Duration::from_millis(5));
            state.step(true, 1.);
        }
        // One that ended is replaced.
        state.painter = Some(Painter {
            requests: mpsc::channel().0,
            images: mpsc::channel().1,
            busy: true,
        });
        state.step(true, 1.);
        assert!(state.painter.as_ref().is_none_or(|p| p.busy));
    }

    #[test]
    fn image_size_follows_the_screen_and_the_style() {
        // 4K, upright and on its side.
        let wide = size(px(1920.), px(1080.));
        assert_eq!(pixel_size(wide, 2., (0.25, 0.25)), (960, 540));
        assert_eq!(
            pixel_size(size(px(1080.), px(1920.)), 2., (0.25, 0.25)),
            (540, 960)
        );
        // 1080p would be 480 wide, which is below the minimum.
        assert_eq!(pixel_size(wide, 1., (0.25, 0.25)), (512, 288));
        assert_eq!(pixel_size(wide, 1., (0.75, 0.75)), (1440, 810));
        // Never too big, nor bigger than the view.
        assert_eq!(pixel_size(wide, 2., (1., 1.)), (1920, 1080));
        assert_eq!(
            pixel_size(size(px(400.), px(300.)), 1., (0.75, 0.75)),
            (400, 300)
        );
        // Ribbons on an ultrawide screen: half across, all the way down.
        let ultrawide = size(px(3440.), px(1440.));
        assert_eq!(pixel_size(ultrawide, 1., (0.5, 1.)), (1574, 1318));
        assert_eq!(pixel_size(ultrawide, 1., (0.25, 0.25)), (860, 360));
        assert_eq!(
            pixel_size(size(px(1920.), px(1080.)), 1., (0.5, 1.)),
            (960, 1080)
        );
    }
    #[test]
    fn styles_fade_into_each_other_one_at_a_time() {
        use BackgroundStyle::{Aurora, Liquid, Waves};
        let mut state = LyricsBgState::new(0x7c3aed);
        state.set_scene(Aurora, [0.; BANDS]);
        state.advance_dt(0.1, true);
        state.advance_dt(0.3, true);
        // Chosen halfway through, so it waits.
        state.set_scene(Waves, [0.; BANDS]);
        state.advance_dt(0.1, true);
        assert_eq!(
            (state.scene.from, state.scene.style),
            (Some(Liquid), Aurora)
        );
        assert!((state.scene.share(Liquid) + state.scene.share(Aurora) - 1.).abs() < 1e-6);
        state.advance_dt(1., true);
        assert_eq!(state.scene.share(Aurora), 1.);
        state.advance_dt(0.1, true);
        assert_eq!((state.scene.from, state.scene.style), (Some(Aurora), Waves));
    }

    #[test]
    fn colors_line_up_with_the_ones_most_like_them() {
        // Two reds, two blues and two greens, as mixed up as can be.
        let colors = [
            [200, 40, 40],
            [40, 60, 200],
            [40, 160, 60],
            [220, 70, 40],
            [40, 100, 210],
            [80, 170, 50],
        ]
        .map(lab);
        let mut spots = std::array::from_fn(|i| colors[i % 6]);
        line_up(&mut spots);
        assert_eq!(spots[0], colors[0]);
        let beside = |a: usize, b: usize| {
            let at = |c: usize| spots[..6].iter().position(|s| *s == colors[c]).unwrap();
            matches!(at(a).abs_diff(at(b)), 1 | 5)
        };
        assert!(beside(0, 3) && beside(1, 4) && beside(2, 5), "{spots:?}");
    }

    #[test]
    fn lanterns_only_jump_back_down_while_they_are_dark() {
        let mut before = Motion::at(0., 1.6).lights;
        for step in 1..4000 {
            let now = Motion::at(f64::from(step) * 0.02, 1.6).lights;
            for (was, is) in before.iter().zip(now) {
                if (was[1] - is[1]).abs() > 0.1 {
                    assert!(was[3] < 0.03 && is[3] < 0.03, "{was:?} to {is:?}");
                }
            }
            before = now;
        }
    }
}
