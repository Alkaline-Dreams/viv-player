//! The moving background of the Lyrics view: the cover's main colors, swirled
//! together like liquid.
//!
//! [`LyricsBackdrop`] holds the colors, picked once per cover on a background
//! thread. [`LyricsBgState`] moves them: for every frame it tells the shaders in
//! gpu.rs where everything is, and GPUI runs those as it puts the window on
//! screen. The rest of the window needn't be drawn again for that.
//!
//! There are other styles made from the same colors, which move with the music.
//! Those are in visuals.hlsl.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

#[cfg(any(target_os = "macos", target_os = "ios"))]
use gpui::div;
use gpui::{
    AnyElement, Bounds, Hsla, Pixels, Rgba, Size, Window, canvas, fill, prelude::*, px, rgb,
};
use image::{DynamicImage, imageops};

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
use super::gpu;
use crate::{audio::spectrum::BANDS, settings::BackgroundStyle};

/// The least long edge of the image that is drawn, and the most pixels it has:
/// a 1440p screen's worth. How much of the view's own size it is depends on the
/// style.
const MIN_SIDE: u32 = 512;
const MAX_PIXELS: u32 = 2560 * 1440;
/// How strongly the liquid catches the light.
pub(super) const SHEEN: f32 = 1.;
/// Spots of color that get swirled. Main colors cover several.
pub(super) const SPOTS: usize = 18;
/// How softly one color gives way to the next.
pub(super) const SOFTNESS: f32 = 0.015;
/// Layers of ripples that push the colors about.
pub(super) const RIPPLES: usize = 4;
/// Lights that drift upward in the Lanterns style.
pub(super) const LIGHTS: usize = 56;
/// Glows that drift about over the liquid.
pub(super) const ORBS: usize = 4;
/// How many lanterns a 16:9 view has. Wider ones have more, up to [`LIGHTS`].
const LANTERNS: f32 = 28.;
/// The most colors to pick from a cover.
const MAX_COLORS: usize = 6;
/// And the most to add from the small parts of a gray one.
const MAX_ACCENTS: usize = 2;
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
    pub(super) fn from_rgb([r, g, b]: [f32; 3]) -> Self {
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
    pub(super) fn to_rgb(self) -> [f32; 3] {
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
    pub(super) fn distance(self, other: Self) -> f32 {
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

/// The cover's pixels once it's `side` of them wide and tall.
fn pixels_of(img: &DynamicImage, side: u32) -> Vec<Lab> {
    img.resize_exact(side, side, imageops::FilterType::Triangle)
        .to_rgb8()
        .pixels()
        .map(|p| Lab::from_rgb(p.0.map(|c| f32::from(c) / 255.)))
        .collect()
}

/// The cover's main colors, each with the share of the cover it stands for.
fn main_colors(img: &DynamicImage) -> Vec<(Lab, f32)> {
    /// Pixels this close count as the same color.
    const SAME: f32 = 0.065;
    /// Picked colors are at least this far apart.
    const APART: f32 = 0.085;
    /// Ignore colors with less of the cover than this.
    const MIN_SHARE: f32 = 0.012;

    let pixels = pixels_of(img, SAMPLE_PX);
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

/// The few colors on a cover that's otherwise black, white and gray: lettering,
/// a logo, a splash of paint. Too small a part of it for [`main_colors`].
fn accents(img: &DynamicImage) -> Vec<(Lab, f32)> {
    /// Large enough for lettering to keep its color.
    const SIDE: usize = 256;
    /// The most color that half of a gray cover has. Beige has more.
    const GRAY: f32 = 0.02;
    /// The least a color of its own has. What saving as a JPEG does to grays
    /// stays well below, except in the dark.
    const VIVID: f32 = 0.09;
    const DARK: f32 = 0.25;
    /// With more of those than this, it's a colorful cover.
    const MOST: f32 = 0.05;
    /// The least of one hue: a short word.
    const LEAST: f32 = 0.0003;
    /// Parts of the color wheel, and how many to either side are the same hue.
    const HUES: usize = 24;
    const BESIDE: usize = 1;

    // Most covers aren't gray, which a small copy is enough to tell.
    let mut chromas: Vec<f32> = pixels_of(img, SAMPLE_PX)
        .iter()
        .map(|p| p.chroma())
        .collect();
    let half = chromas.len() / 2;
    if *chromas.select_nth_unstable_by(half, f32::total_cmp).1 > GRAY {
        return Vec::new();
    }
    let pixels = pixels_of(img, SIDE as u32);

    let vivid = |p: &Lab| p.chroma() > VIVID && p.l > DARK;
    // Specks on their own could be dirt, so it takes a few together.
    let together = |ix: usize| {
        let (x, y) = (ix % SIDE, ix / SIDE);
        let rows = y.saturating_sub(1)..=(y + 1).min(SIDE - 1);
        let near = rows
            .flat_map(|y| (x.saturating_sub(1)..=(x + 1).min(SIDE - 1)).map(move |x| y * SIDE + x));
        near.filter(|&ix| vivid(&pixels[ix])).count() >= 4
    };
    let mut by_hue: [Vec<Lab>; HUES] = Default::default();
    for (ix, p) in pixels.iter().enumerate() {
        if vivid(p) && together(ix) {
            let turn = p.b.atan2(p.a) / std::f32::consts::TAU + 0.5;
            by_hue[(turn * HUES as f32) as usize % HUES].push(*p);
        }
    }
    let share = |count: usize| count as f32 / pixels.len() as f32;
    if share(by_hue.iter().map(Vec::len).sum()) > MOST {
        return Vec::new();
    }

    let mut found = Vec::new();
    while found.len() < MAX_ACCENTS {
        let around =
            |hue: usize| (0..=2 * BESIDE).map(move |step| (hue + HUES + step - BESIDE) % HUES);
        let count = |hue: usize| around(hue).map(|h| by_hue[h].len()).sum::<usize>();
        let Some(hue) = (0..HUES).max_by_key(|&hue| count(hue)) else {
            break;
        };
        let size = share(count(hue));
        if size < LEAST {
            break;
        }
        // Its edges blend into what's around them, so go by the liveliest.
        let mut own: Vec<Lab> = around(hue)
            .flat_map(|h| std::mem::take(&mut by_hue[h]))
            .collect();
        own.sort_by(|a, b| b.chroma().total_cmp(&a.chroma()));
        own.truncate(own.len().div_ceil(3));
        let part = 1. / own.len() as f32;
        let color = own.iter().fold(Lab::default(), |sum, p| Lab {
            l: sum.l + p.l * part,
            a: sum.a + p.a * part,
            b: sum.b + p.b * part,
        });
        found.push((color, size));
    }
    found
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
        let accents = accents(img);
        if !accents.is_empty() {
            // In place of washed out versions of them and the least of the grays.
            colors.retain(|(color, _)| color.chroma() < 0.02);
            colors.truncate(MAX_COLORS - accents.len());
            colors.extend(accents);
        }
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

/// `color` as lively as white text on it allows, for the top of a page.
pub fn vivid_tint_of(color: u32) -> u32 {
    const LIGHT: f32 = 0.55;
    const MOST_CHROMA: f32 = 0.19;
    let c = rgb(color);
    let lab = Lab::from_rgb([c.r, c.g, c.b]);
    let chroma = lab.chroma();
    // Grays stay gray.
    let wanted = (chroma * 1.5).min(MOST_CHROMA);
    let mut scale = wanted / chroma.max(0.001);
    loop {
        let vivid = Lab {
            l: LIGHT,
            a: lab.a * scale,
            b: lab.b * scale,
        };
        // Colors the screen can't show would change their hue.
        let fits = |c: f32| (-0.001..=1.).contains(&c);
        if scale < 0.05 || vivid.to_linear().into_iter().all(fits) {
            let [r, g, b] = vivid.to_rgb().map(|c| (c * 255.).round() as u32);
            return (r << 16) | (g << 8) | b;
        }
        scale *= 0.95;
    }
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
    /// How long it has moved for.
    pub(super) seconds: f32,
    /// How wide and tall the view is, and how many pixels on screen each of its
    /// own is.
    pub(super) view: (f32, f32),
    pub(super) scale: f32,
}

impl Scene {
    pub(super) const fn only(style: BackgroundStyle, bands: [f32; BANDS]) -> Self {
        Self {
            from: None,
            style,
            mix: 1.,
            bands,
            seconds: 0.,
            view: (1280., 800.),
            scale: 1.,
        }
    }

    /// How much of `style` there is in it.
    #[cfg(test)]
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

/// Views past these are drawn stretched.
const NARROWEST: f32 = 0.4;
const WIDEST: f32 = 4.;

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
        let aspect = aspect.clamp(NARROWEST, WIDEST);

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

/// Where the liquid's glows are, and their colors, as swirl.hlsl wants them.
/// They're measured in heights of the view, from its middle.
pub(super) fn orbs(spots: &[Lab; SPOTS], scene: &Scene) -> ([[f32; 4]; ORBS], [[f32; 4]; ORBS]) {
    /// One that wanders around `x` and `y`, which go from 0 to 1.
    struct Orb {
        spot: usize,
        x: f32,
        y: f32,
        /// How far it gets, and how fast.
        reach: (f32, f32),
        speed: (f32, f32),
        start: (f32, f32),
        wide: f32,
        blur: f32,
        opaque: f32,
    }
    const ALL: [Orb; ORBS] = [
        Orb {
            spot: 0,
            x: 0.25,
            y: 0.30,
            reach: (0.28, 0.24),
            speed: (0.27, 0.19),
            start: (0.4, 1.3),
            wide: 0.42,
            blur: 0.34,
            opaque: 0.22,
        },
        Orb {
            spot: 2,
            x: 0.74,
            y: 0.32,
            reach: (0.26, 0.26),
            speed: (0.21, 0.29),
            start: (2.1, 0.5),
            wide: 0.46,
            blur: 0.38,
            opaque: 0.20,
        },
        Orb {
            spot: 5,
            x: 0.30,
            y: 0.72,
            reach: (0.30, 0.22),
            speed: (0.31, 0.17),
            start: (4.0, 2.9),
            wide: 0.44,
            blur: 0.36,
            opaque: 0.21,
        },
        Orb {
            spot: 11,
            x: 0.72,
            y: 0.70,
            reach: (0.27, 0.25),
            speed: (0.18, 0.26),
            start: (1.5, 4.4),
            wide: 0.40,
            blur: 0.34,
            opaque: 0.19,
        },
    ];
    let t = scene.seconds;
    let (w, h) = (scene.view.0.max(1.), scene.view.1.max(1.));
    let longest = w.max(h);
    let places = ALL.map(|orb| {
        let x = orb.x + orb.reach.0 * (t * orb.speed.0 + orb.start.0).sin();
        let y = orb.y + orb.reach.1 * (t * orb.speed.1 + orb.start.1).cos();
        let breathe = 1. + 0.10 * (t * 0.23 + orb.start.0).sin();
        [
            (x - 0.5) * (w / h).clamp(NARROWEST, WIDEST),
            y - 0.5,
            (longest * orb.wide * breathe).max(120.) / h,
            (longest * orb.blur).max(110.) / h,
        ]
    });
    let colors = ALL.map(|orb| {
        let [r, g, b] = spots[orb.spot].to_rgb();
        let opaque = orb.opaque + 0.04 * (t * 0.29 + orb.start.1).cos();
        [r, g, b, opaque.clamp(0.12, 0.28)]
    });
    (places, colors)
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
    /// What GPUI runs the shaders for (Windows D3D11 and Android/Linux wgpu).
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    surface: gpui::ShaderSurface,
    /// It hasn't been shown with these colors yet, so there's nothing for
    /// another style to fade in from.
    fresh: bool,
    /// How big the view was when last drawn.
    view: Rc<Cell<Size<Pixels>>>,
    /// Where in the window to draw it, while it's on screen.
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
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
            #[cfg(not(any(target_os = "macos", target_os = "ios")))]
            surface: gpu::surface(),
            fresh: true,
            view: Rc::default(),
            area: Rc::default(),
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
        self.fresh = true;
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

    /// Whether it looks different in every frame.
    pub fn moving(&self) -> bool {
        self.liquid || self.mix < 1.
    }

    /// Whether a new frame shows as soon as the window is presented again,
    /// without anything being drawn for it.
    pub fn in_shader(&self) -> bool {
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        {
            self.liquid && self.surface.is_usable()
        }
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            false
        }
    }

    /// Call while the background isn't shown. Returning then doesn't cause a
    /// large time jump.
    pub fn pause(&mut self) {
        self.last_tick = None;
    }

    /// Move on to the current frame. `scale` is the number of pixels on screen
    /// per pixel of the view.
    pub fn step(&mut self, playing: bool, scale: f32) {
        if std::mem::take(&mut self.fresh) {
            self.scene = Scene::only(self.wanted, self.scene.bands);
        }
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

        if !self.in_shader() {
            return;
        }
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        {
            // While one style changes into another, both get the size that the more
            // detailed one needs.
            let from = self.scene.from.filter(|_| self.scene.mix < 1.);
            let (was, is) = (
                from.map_or((0., 0.), BackgroundStyle::detail),
                self.scene.style.detail(),
            );
            let size = pixel_size(view, scale, (was.0.max(is.0), was.1.max(is.1)));
            let scene = Scene {
                mix: smoothstep(self.scene.mix),
                seconds: self.phase as f32,
                view: (view.width.into(), view.height.into()),
                scale,
                ..self.scene
            };
            self.draw(size, &Motion::at(self.phase, aspect), &scene);
        }
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let _ = (view, aspect, scale);
    }

    /// Tell the shaders what to draw next.
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    fn draw(&self, size: (u32, u32), motion: &Motion, scene: &Scene) {
        let params = gpu::Params::new(size, &self.spots(), motion, scene);
        let size = Size::new(size.0 as i32, size.1 as i32).map(gpui::DevicePixels);
        self.surface.set_frame(params.as_bytes(), size);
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
    /// [`Self::place`] says.
    pub fn render(&self) -> AnyElement {
        let area = self.area.clone();
        let view = self.view.clone();
        // The cover's main color.
        let [r, g, b] = self.spots()[0].to_rgb();
        let plain: Hsla = Rgba { r, g, b, a: 1. }.into();
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        let surface = self.in_shader().then(|| self.surface.clone());
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let Some(bounds) = area.get() else {
                    return;
                };
                view.set(bounds.size);
                #[cfg(not(any(target_os = "macos", target_os = "ios")))]
                match surface {
                    Some(surface) => window.paint_shader_surface(bounds, surface),
                    None => window.paint_quad(fill(bounds, plain)),
                }
                #[cfg(any(target_os = "macos", target_os = "ios"))]
                window.paint_quad(fill(bounds, plain));
            },
        )
        .absolute()
        .inset_0()
        .size_full()
        .into_any_element()
    }

    /// In its place while it isn't shown: a pixel of it, under the player. The
    /// graphics driver can take a while over new shaders, so this gets that done
    /// before the page is opened. It stays the same, so it's only drawn once,
    /// and frees the image that the page had.
    pub fn render_idle(&self) -> AnyElement {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            div().into_any_element()
        }
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        {
            const SIDE: u32 = 16;
            let drawn = |frame: &gpui::ShaderSurfaceFrame| frame.image_size.width.0 == SIDE as i32;
            if !self.surface.with_frame(drawn) {
                self.draw((SIDE, SIDE), &Motion::at(self.phase, 1.), &self.scene);
            }
            let surface = self.surface.clone();
            canvas(
                |_, _, _| {},
                move |bounds, _, window: &mut Window, _| {
                    window.paint_shader_surface(bounds, surface);
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size(px(1.))
            .into_any_element()
        }
    }
}

/// How big an image to draw for the view: `detail` of its size on screen across
/// and down, with a long edge of at least [`MIN_SIDE`], at most
/// [`MAX_PIXELS`], and never bigger than the view.
fn pixel_size(view: Size<Pixels>, scale: f32, (across, down): (f32, f32)) -> (u32, u32) {
    let w = (f32::from(view.width) * scale).max(1.);
    let h = (f32::from(view.height) * scale).max(1.);
    let (dw, dh) = (w * across, h * down);
    let ratio = (MIN_SIDE as f32 / dw.max(dh))
        .max(1.)
        .min((MAX_PIXELS as f32 / (dw * dh)).sqrt());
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
    use gpui::size;
    use image::RgbaImage;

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
    fn gray_covers_stay_gray() {
        let cover = striped(&[([255; 3], 20), ([128; 3], 24), ([5; 3], 20)]);
        for spot in LyricsBackdrop::from_image(&cover, 1).spots {
            assert!(spot.chroma() < 0.01, "{spot:?}");
        }
    }

    /// A gray cover with dots or a block of red on it.
    fn gray_with_red(red: impl Fn(u32, u32) -> bool) -> DynamicImage {
        DynamicImage::ImageRgba8(RgbaImage::from_fn(256, 256, |x, y| {
            let gray = (x / 2 + y / 4) as u8 + 30;
            image::Rgba(if red(x, y) {
                [200, 30, 40, 255]
            } else {
                [gray, gray, gray, 255]
            })
        }))
    }

    #[test]
    fn a_little_color_on_a_gray_cover_is_used() {
        let lettering = gray_with_red(|x, y| (100..116).contains(&x) && (20..24).contains(&y));
        let backdrop = LyricsBackdrop::from_image(&lettering, 1);
        let red = rgb(backdrop.tint());
        assert!(red.r > red.g * 2., "{red:?}");
        // The rest stays gray.
        let mixed = |s: &&Lab| s.chroma() > 0.02 && s.chroma() < 0.08;
        assert_eq!(backdrop.spots.iter().filter(mixed).count(), 0);
    }

    #[test]
    fn specks_on_a_gray_cover_are_not() {
        let specks = gray_with_red(|x, y| x % 16 == 3 && y % 16 == 5);
        assert!(accents(&specks).is_empty());
        let tint = rgb(LyricsBackdrop::from_image(&specks, 1).tint());
        assert!((tint.r - tint.b).abs() < 0.05, "{tint:?}");
    }

    #[test]
    fn beige_covers_stay_beige() {
        let beige = striped(&[([214, 200, 178], 56), ([90, 40, 160], 4), ([20; 3], 4)]);
        assert!(accents(&beige).is_empty());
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
    fn playlist_colors_are_livelier_but_white_text_shows_on_them() {
        for color in [0xffe000, 0x0000ff, 0xf06292, 0x45d6a0, 0xff8340] {
            let lab = |color| {
                let c = rgb(color);
                Lab::from_rgb([c.r, c.g, c.b])
            };
            let (tint, vivid) = (lab(tint_of(color)), lab(vivid_tint_of(color)));
            assert!((vivid.l - 0.55).abs() < 0.02, "{color:06x} gives {vivid:?}");
            assert!(vivid.chroma() > tint.chroma(), "{color:06x}");
            let turned = vivid.a * tint.b - vivid.b * tint.a;
            assert!(turned.abs() < 0.2 * vivid.chroma() * tint.chroma());
        }
        let gray = vivid_tint_of(0x808080);
        assert!((gray >> 16).abs_diff(gray & 0xff) < 4);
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

    /// How many frames the shaders have been given.
    fn frames(state: &LyricsBgState) -> u64 {
        state.surface.with_frame(|frame| frame.number)
    }

    #[test]
    fn every_step_gives_the_shaders_a_frame_that_fits_the_view() {
        let mut state = LyricsBgState::new(0x7c3aed);
        state.view.set(size(px(1920.), px(1080.)));
        for number in 1..4 {
            state.step(true, 1.);
            assert_eq!(frames(&state), number);
        }
        state.surface.with_frame(|frame| {
            assert_eq!(frame.params.len(), size_of::<gpu::Params>());
            assert!(frame.image_size.width.0 >= 480 && frame.image_size.width.0 <= 1920);
        });
        assert!(state.moving() && state.in_shader());
    }

    #[test]
    fn unseen_it_draws_one_tiny_image() {
        let mut state = LyricsBgState::new(0x7c3aed);
        state.view.set(size(px(1920.), px(1080.)));
        for before in [0, 2] {
            state.render_idle();
            state.render_idle();
            assert_eq!(frames(&state), before + 1);
            state.step(true, 1.);
        }
    }

    #[test]
    fn turned_off_it_is_one_color_that_still_changes() {
        let mut state = LyricsBgState::new(0x7c3aed);
        assert!(state.set_liquid(false, 1.) && !state.set_liquid(false, 1.));
        state.step(true, 1.);
        assert!(frames(&state) == 0 && !state.moving() && !state.in_shader());
        state.set_backdrop(LyricsBackdrop::from_accent(0x3fbf7f));
        assert!(state.moving());
        state.advance_dt(1., true);
        assert!(!state.moving());
    }

    #[test]
    fn opening_with_other_colors_starts_with_the_chosen_style() {
        use BackgroundStyle::{Aurora, Waves};
        let mut state = LyricsBgState::new(0x7c3aed);
        state.set_scene(Aurora, [0.; BANDS]);
        state.step(true, 1.);
        assert_eq!((state.scene.from, state.scene.style), (None, Aurora));
        // The same page changes it slowly.
        state.set_scene(Waves, [0.; BANDS]);
        state.step(true, 1.);
        assert_eq!(state.scene.from, Some(Aurora));
        state.jump_to(LyricsBackdrop::from_accent(0x3fbf7f));
        state.step(true, 1.);
        assert_eq!((state.scene.from, state.scene.style), (None, Waves));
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
        assert_eq!(pixel_size(wide, 2., (1., 1.)), (2560, 1440));
        assert_eq!(
            pixel_size(size(px(400.), px(300.)), 1., (0.75, 0.75)),
            (400, 300)
        );
        // Ribbons on an ultrawide screen: half across, all the way down.
        let ultrawide = size(px(3440.), px(1440.));
        assert_eq!(pixel_size(ultrawide, 1., (0.5, 1.)), (1720, 1440));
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
