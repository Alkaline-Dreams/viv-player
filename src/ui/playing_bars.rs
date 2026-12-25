//! The bars that move beside the playing song. They're drawn over the rest of
//! the window, in a view of their own. See [`super::layers`].
//!
//! The graphics card has them, as if they were six letters. Each frame only
//! tells the shaders in playing_bars.hlsl how tall they are now, and nothing is
//! painted again.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

#[cfg(windows)]
use gpui::{
    Bounds, ContentMask, Context, Pixels, Rgba, ShaderText, ShaderTextProgram, ShaderTextRun,
    Window, canvas, point, prelude::*, px,
};
#[cfg(not(windows))]
use gpui::{
    Bounds, ContentMask, Context, Corners, Pixels, Window, canvas, fill, point, prelude::*, px,
    size,
};

use crate::{
    theme::{lerp, with_alpha},
    ui::widgets::eq_bar_level,
};

/// playing_bars.hlsl, compiled along with the app by build.rs (Windows D3D11).
#[cfg(windows)]
const PROGRAM: ShaderTextProgram = ShaderTextProgram {
    vertex: include_bytes!(concat!(env!("OUT_DIR"), "/bars_vertex.cso")),
    pixel: include_bytes!(concat!(env!("OUT_DIR"), "/bars_pixel.cso")),
};

/// How often the bars move on Windows (D3D11 shader params update).
#[cfg(windows)]
const FRAME: Duration = Duration::from_millis(30);
/// How often to look for them while there are none on screen.
const LOOK: Duration = Duration::from_millis(200);
/// A window that hasn't shown a frame for this long is likely minimized.
#[cfg(windows)]
const LONGEST_FRAME: Duration = Duration::from_millis(250);
/// The tallest and shortest a bar gets, how wide they are and how far apart.
pub(crate) const BAR_MAX_H: f32 = 10.5;
const BAR_MIN_H: f32 = 2.5;
const BAR_W: f32 = 3.;
const BAR_GAP: f32 = 3.;
/// Three bars side by side.
pub(crate) const BARS_W: f32 = BAR_W * 3. + BAR_GAP * 2.;
/// Three above the icon, and three below it.
const BARS: usize = 6;

/// Where the playing song's bars go. The song list fills this in as it's
/// drawn; it's empty while they aren't on screen.
#[derive(Clone, Copy, Default)]
pub(crate) struct BarsSpot {
    /// Bars above this and below it, as in [`super::widgets::playing_marker`].
    pub(crate) marker: Option<Bounds<Pixels>>,
    /// What part of the window the list shows.
    pub(crate) visible: Option<Bounds<Pixels>>,
    /// The whole row. The bars hide while the pointer is on it, for its play
    /// button.
    pub(crate) row: Option<Bounds<Pixels>>,
    pub(crate) color: u32,
}

impl BarsSpot {
    /// The pointer is on the row.
    fn covered(&self, window: &Window) -> bool {
        match (self.row, self.visible) {
            (Some(row), Some(visible)) => {
                row.intersect(&visible).contains(&window.mouse_position())
            }
            _ => false,
        }
    }
}

pub(crate) type SharedSpot = Rc<RefCell<BarsSpot>>;

/// What the shaders are told for each frame. Matches `Params` in
/// playing_bars.hlsl.
#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Params {
    color: [f32; 4],
    heights: [f32; BARS.next_multiple_of(4)],
}

#[cfg(windows)]
impl Params {
    fn as_bytes(&self) -> &[u8] {
        // Shaders take whole rows of four numbers, so there are no gaps.
        const { assert!(size_of::<Params>().is_multiple_of(16) && align_of::<Params>() == 4) };
        // SAFETY: it's all numbers of 4 bytes, one right after the other.
        unsafe { std::slice::from_raw_parts((&raw const *self).cast(), size_of::<Self>()) }
    }
}

/// The bars once they're painted.
#[cfg(windows)]
struct Painted {
    text: ShaderText,
    color: Rgba,
    /// Pixels of the window for each that things are laid out in.
    scale: f32,
    params: Params,
}

#[cfg(windows)]
impl Painted {
    fn new(color: Rgba, scale: f32, seconds: f32, hidden: bool) -> Self {
        let params = Self::params_at(color, scale, seconds, hidden);
        Self {
            text: ShaderText::new(PROGRAM, params.as_bytes()),
            color,
            scale,
            params,
        }
    }

    fn params_at(color: Rgba, scale: f32, seconds: f32, hidden: bool) -> Params {
        let alpha = if hidden { 0. } else { color.a };
        let mut heights = [0.; _];
        if !hidden {
            for (i, height) in heights.iter_mut().take(BARS).enumerate() {
                *height = lerp(BAR_MIN_H, BAR_MAX_H, eq_bar_level(seconds, i)) * scale;
            }
        }
        Params {
            color: [color.r, color.g, color.b, alpha],
            heights,
        }
    }

    /// Show them as they are at `seconds` from the next time the window is
    /// presented. Returns whether they look any different.
    fn move_to(&mut self, seconds: f32, hidden: bool) -> bool {
        let params = Self::params_at(self.color, self.scale, seconds, hidden);
        let changed = params != self.params;
        if changed {
            self.params = params;
            self.text.set_params(params.as_bytes());
        }
        changed
    }
}

/// What the shaders are told of each bar around `marker`, on whole pixels.
#[cfg(windows)]
fn places(marker: Bounds<Pixels>, scale: f32) -> [[f32; 8]; BARS] {
    let on_pixel = |at: Pixels| (f32::from(at) * scale).round();
    let start = marker.center().x - px(BARS_W / 2.);
    let width = (BAR_W * scale).round().max(1.);
    std::array::from_fn(|i| {
        let left = on_pixel(start + px((BAR_W + BAR_GAP) * (i % 3) as f32));
        // The first three grow up from above the icon, the others down from
        // below it.
        let (base, upward) = if i < 3 {
            (marker.top() + px(BAR_MAX_H), 1.)
        } else {
            (marker.bottom() - px(BAR_MAX_H), -1.)
        };
        let base = on_pixel(base);
        [left, left + width, base, upward, i as f32, 0., 0., 0.]
    })
}

#[cfg(windows)]
fn paint(marker: Bounds<Pixels>, text: ShaderText, window: &mut Window) -> Option<()> {
    // Any letter does. The shaders put a bar in its place.
    let style = window.text_style();
    let letter =
        window
            .text_system()
            .shape_line("I".into(), px(BAR_MAX_H), &[style.to_run(1)], None);
    let run = letter.runs.first()?;
    let glyph = run.glyphs.first()?;
    let letters = places(marker, window.scale_factor()).map(|data| ShaderTextRun {
        origin: point(marker.left(), marker.bottom()),
        font_id: run.font_id,
        glyph_id: glyph.id,
        font_size: letter.font_size,
        is_emoji: false,
        data,
    });
    window
        .paint_shader_text(marker.dilate(px(1.)), text, letters)
        .ok()
}

/// Pure-GPUI quad fallback for non-Windows renderers (e.g. Android wgpu).
#[cfg(not(windows))]
fn paint_quads(marker: Bounds<Pixels>, color: u32, seconds: f32, window: &mut Window) {
    let start = marker.center().x - px(BARS_W / 2.);
    let fill_color = with_alpha(color, 0.85);
    let radii = Corners::all(px(BAR_W / 2.));
    for i in 0..BARS {
        let height = lerp(BAR_MIN_H, BAR_MAX_H, eq_bar_level(seconds, i));
        let left = start + px((BAR_W + BAR_GAP) * (i % 3) as f32);
        let top = if i < 3 {
            marker.top() + px(BAR_MAX_H - height)
        } else {
            marker.bottom() - px(BAR_MAX_H)
        };
        let rect = Bounds::new(point(left, top), size(px(BAR_W), px(height)));
        window.paint_quad(fill(rect, fill_color).corner_radii(radii));
    }
}

/// Draws the bars, and moves them while there are some.
pub(crate) struct PlayingBars {
    spot: SharedSpot,
    #[cfg(windows)]
    painted: Rc<RefCell<Option<Painted>>>,
    started: Instant,
    /// Since when the window has had a frame to show.
    waiting: Rc<Cell<Option<Instant>>>,
}

impl PlayingBars {
    pub(crate) fn new(spot: SharedSpot, window: &Window, cx: &mut Context<Self>) -> Self {
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(moving) = this.update_in(cx, |this, window, cx| this.step(window, cx)) {
                #[cfg(windows)]
                let wait = if moving { FRAME } else { LOOK };
                #[cfg(not(windows))]
                let wait = {
                    let _ = moving;
                    LOOK
                };
                cx.background_executor().timer(wait).await;
            }
        })
        .detach();
        Self {
            spot,
            #[cfg(windows)]
            painted: Rc::default(),
            started: Instant::now(),
            waiting: Rc::default(),
        }
    }

    /// Move the bars on. Returns whether there are any to be seen.
    fn step(&self, window: &Window, #[allow(unused_variables)] cx: &mut Context<Self>) -> bool {
        #[cfg(windows)]
        {
            let mut painted = self.painted.borrow_mut();
            let Some(painted) = painted.as_mut() else {
                return false;
            };
            if let Some(since) = self.waiting.get() {
                return since.elapsed() < LONGEST_FRAME;
            }
            let hidden = self.spot.borrow().covered(window);
            if painted.move_to(self.started.elapsed().as_secs_f32(), hidden) {
                self.waiting.set(Some(Instant::now()));
                let waiting = self.waiting.clone();
                window.on_next_frame(move |_, _| waiting.set(None));
                window.present_again();
            }
            true
        }
        #[cfg(not(windows))]
        {
            let _ = window;
            let spot = *self.spot.borrow();
            let (Some(marker), Some(visible)) = (spot.marker, spot.visible) else {
                return false;
            };
            if !marker.intersects(&visible) {
                return false;
            }
            // Kick off the hardware-vsync `on_next_frame` loop if it isn't
            // already running (e.g. right after playback starts).
            if self.waiting.get().is_none() {
                cx.notify();
            }
            true
        }
    }
}

impl Render for PlayingBars {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let spot = self.spot.clone();
        #[cfg(windows)]
        let painted = self.painted.clone();
        let started = self.started;
        #[cfg(not(windows))]
        let (me, waiting) = (cx.entity().downgrade(), self.waiting.clone());
        #[cfg(windows)]
        let _ = cx;
        canvas(
            |_, _, _| {},
            // The song list has been drawn by now, so its row is where it says.
            move |_, (), window, _| {
                let spot = *spot.borrow();
                #[cfg(windows)]
                let mut painted = painted.borrow_mut();
                #[cfg(windows)]
                {
                    *painted = None;
                }
                let (Some(marker), Some(visible)) = (spot.marker, spot.visible) else {
                    #[cfg(not(windows))]
                    waiting.set(None);
                    return;
                };
                if !marker.intersects(&visible) {
                    #[cfg(not(windows))]
                    waiting.set(None);
                    return;
                }
                let clip = Some(ContentMask { bounds: visible });
                #[cfg(windows)]
                {
                    let bars = Painted::new(
                        with_alpha(spot.color, 0.85).into(),
                        window.scale_factor(),
                        started.elapsed().as_secs_f32(),
                        spot.covered(window),
                    );
                    let text = bars.text.clone();
                    if window
                        .with_content_mask(clip, |window| paint(marker, text, window))
                        .is_some()
                    {
                        *painted = Some(bars);
                    }
                }
                #[cfg(not(windows))]
                {
                    if !spot.covered(window) {
                        let secs = started.elapsed().as_secs_f32();
                        window.with_content_mask(clip, |window| {
                            paint_quads(marker, spot.color, secs, window);
                        });
                    }
                    // Lock directly to Android's AChoreographer vsync (60/90/120 Hz)
                    // with zero timer drift.
                    waiting.set(Some(Instant::now()));
                    let me = me.clone();
                    window.on_next_frame(move |_, cx| {
                        let _ = me.update(cx, |_, cx| cx.notify());
                    });
                }
            },
        )
        .absolute()
        .inset_0()
        .size_full()
    }
}

#[cfg(all(test, windows))]
mod tests {
    use gpui::{ShaderTextGlyph, rgb, size};
    use image::RgbaImage;

    use super::*;
    use crate::lyrics::draw_text;

    /// Where the marker is: the bars are from 20 to 35, above and below an icon.
    fn marker() -> Bounds<Pixels> {
        Bounds::new(point(px(20.), px(10.)), size(px(15.), px(44.)))
    }

    fn draw(bars: &Painted) -> RgbaImage {
        let glyphs = places(marker(), 1.).map(|data| ShaderTextGlyph {
            data,
            size: [1.; 2],
            ..Default::default()
        });
        draw_text(&bars.text, (60, 70), &glyphs, 1)
    }

    /// How many pixels of each bar are lit, along its middle.
    fn heights(image: &RgbaImage) -> [f32; BARS] {
        std::array::from_fn(|i| {
            let x = 21 + 6 * (i as u32 % 3);
            let rows = if i < 3 { 0..32 } else { 32..70 };
            rows.map(|y| f32::from(image.get_pixel(x, y).0[0]) / 255.)
                .sum()
        })
    }

    #[test]
    fn bars_are_as_tall_as_they_should_be() {
        let mut bars = Painted::new(rgb(0xffffff), 1., 0., false);
        for seconds in [0., 0.4, 1.3, 7.7] {
            bars.move_to(seconds, false);
            for (i, got) in heights(&draw(&bars)).into_iter().enumerate() {
                let want = lerp(BAR_MIN_H, BAR_MAX_H, eq_bar_level(seconds, i));
                assert!(
                    (got - want).abs() < 0.1,
                    "{seconds}, {i}: {got}, not {want}"
                );
            }
        }
    }

    #[test]
    fn bars_grow_away_from_the_icon() {
        let image = draw(&Painted::new(rgb(0xffffff), 1., 0., false));
        let lit = |x, y| image.get_pixel(x, y).0[0] > 200;
        // The icon has from 21 (20.5 on whole pixels) to 43 (43.5).
        assert!(lit(21, 19) && !lit(21, 22));
        assert!(lit(21, 45) && !lit(21, 42));
        // And nothing between them.
        assert!(!lit(24, 19) && lit(27, 19) && lit(33, 19) && !lit(36, 19));
    }

    #[test]
    fn hidden_bars_stay_still() {
        let mut bars = Painted::new(rgb(0xffffff), 1., 0., false);
        assert!(bars.move_to(0.1, false));
        assert!(!bars.move_to(0.1, false));
        assert!(bars.move_to(0.2, true));
        assert!(!bars.move_to(0.3, true));
        assert_eq!(heights(&draw(&bars)), [0.; BARS]);
        assert!(bars.move_to(0.4, false));
    }
}
