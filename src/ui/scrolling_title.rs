//! A title in two rows. If it's longer than that, the rest of it is all in the
//! second one, which rests for a while, scrolls around once and rests again.
//!
//! Its letters stay on the graphics card. Each frame of the scrolling is a few
//! new numbers for the shaders in scrolling_title.hlsl, and nothing is laid out
//! or painted again.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, Bounds, FontWeight, Hsla, Pixels, Rgba, ShaderText, ShaderTextProgram,
    SharedString, TextRun, TextStyle, Window, canvas, div, prelude::*, px, relative,
};

use crate::theme::{TEXT, with_alpha};
/// scrolling_title.hlsl, compiled along with the app by build.rs (Windows D3D11).
#[cfg(windows)]
const PROGRAM: ShaderTextProgram = ShaderTextProgram {
    vertex: include_bytes!(concat!(env!("OUT_DIR"), "/title_vertex.cso")),
    pixel: include_bytes!(concat!(env!("OUT_DIR"), "/title_pixel.cso")),
};
/// The same for wgpu.
#[cfg(not(windows))]
const PROGRAM: ShaderTextProgram = ShaderTextProgram {
    vertex: include_bytes!("scrolling_title.wgsl"),
    pixel: &[],
};

/// How long it rests before each round, in seconds.
const REST: f32 = 4.;
/// How long it takes to get up to speed, and to stop.
const RAMP: f32 = 0.8;
/// The rest are in text sizes. How far it goes in a second.
const SPEED: f32 = 1.6;
/// Between the end of the title and its start, coming around again.
const GAP: f32 = 2.5;
/// How wide the fades at the ends are.
const FADE: f32 = 1.5;

/// How far it has scrolled `seconds` after it first came to rest, if a round is
/// `length` long and it goes `speed` a second. Always less than `length`.
fn shift_at(seconds: f32, length: f32, speed: f32) -> f32 {
    // A short one doesn't get up to full speed.
    let speed = speed.min(length / RAMP);
    let round = length / speed + RAMP;
    let t = seconds.rem_euclid(REST + round) - REST;
    if t <= 0. {
        0.
    } else if t < RAMP {
        speed * t * t / (2. * RAMP)
    } else if t < round - RAMP {
        speed * (t - RAMP / 2.)
    } else {
        let left = round - t;
        length - speed * left * left / (2. * RAMP)
    }
}

/// What the shaders are told for each frame. Matches `Params` in
/// scrolling_title.hlsl and scrolling_title.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Params {
    color: [f32; 4],
    view: [f32; 2],
    fades: [f32; 2],
    shift: f32,
    unused: [f32; 3],
}

impl Params {
    fn as_bytes(&self) -> &[u8] {
        // Shaders take whole rows of four numbers, so there are no gaps.
        const { assert!(size_of::<Params>().is_multiple_of(16) && align_of::<Params>() == 4) };
        // SAFETY: it's all numbers of 4 bytes, one right after the other.
        unsafe { std::slice::from_raw_parts((&raw const *self).cast(), size_of::<Self>()) }
    }
}

/// A row that has been painted, and can be scrolled. In pixels of the window.
struct Painted {
    text: ShaderText,
    params: Params,
    /// From the start of the title to where it starts again.
    length: f32,
    speed: f32,
    fade: f32,
}

impl Painted {
    fn new(color: Rgba, view: [f32; 2], length: f32, font_size: f32) -> Self {
        let params = Params {
            color: [color.r, color.g, color.b, color.a],
            view,
            fades: [0.; 2],
            shift: 0.,
            unused: [0.; 3],
        };
        let mut painted = Self {
            text: ShaderText::new(PROGRAM, params.as_bytes()),
            params,
            length,
            speed: SPEED * font_size,
            fade: FADE * font_size,
        };
        painted.scroll_to(0.);
        painted
    }

    fn shift(&self, elapsed: Duration) -> f32 {
        shift_at(elapsed.as_secs_f32(), self.length, self.speed)
    }

    /// Show it scrolled this far from the next time the window is presented.
    fn scroll_to(&mut self, shift: f32) {
        self.params.shift = shift;
        // The first letters aren't cut off while it rests. Its fade comes as
        // they leave, and goes before they're back.
        let away = shift.min(self.length - shift);
        self.params.fades = [away.clamp(0., self.fade), self.fade];
        self.text.set_params(self.params.as_bytes());
    }
}

/// A scrolling row, if there is one.
pub(crate) struct TitleScroll {
    text: SharedString,
    /// When it first came to rest.
    since: Instant,
    /// Once it's painted.
    painted: Option<Painted>,
}

pub(crate) type SharedTitle = Rc<RefCell<TitleScroll>>;

impl Default for TitleScroll {
    fn default() -> Self {
        Self {
            text: SharedString::default(),
            since: Instant::now(),
            painted: None,
        }
    }
}

impl TitleScroll {
    /// The player is about to be drawn, with the title or without.
    pub(crate) fn redrawing(&mut self, shown: bool) {
        self.painted = None;
        if !shown {
            // It starts over when it's back.
            self.text = SharedString::default();
        }
    }

    /// It doesn't look as it should by now. While the music is paused, it stays
    /// at rest once it is.
    pub(crate) fn due(&mut self, now: Instant, playing: bool) -> bool {
        let Some(painted) = &self.painted else {
            return false;
        };
        let shift = painted.shift(now.saturating_duration_since(self.since));
        if shift == 0. && !playing {
            self.since = now;
        }
        shift != painted.params.shift
    }

    /// Scroll it to where it should be, without drawing anything again.
    pub(crate) fn step(&mut self, now: Instant) {
        if let Some(painted) = &mut self.painted {
            painted.scroll_to(painted.shift(now.saturating_duration_since(self.since)));
        }
    }

    // There are no shaders for text there.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    fn paint(&mut self, _: &SharedString, _: &TextStyle, _: Bounds<Pixels>, _: &mut Window) {}

    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    fn paint(
        &mut self,
        text: &SharedString,
        style: &TextStyle,
        bounds: Bounds<Pixels>,
        window: &mut Window,
    ) {
        let now = Instant::now();
        if self.text != *text {
            self.text = text.clone();
            self.since = now;
        }
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = style.line_height_in_pixels(window.rem_size());
        let line = window.text_system().shape_line(
            text.clone(),
            font_size,
            &[style.clone().to_run(text.len())],
            None,
        );
        let scale = window.scale_factor();
        // Whole pixels, so that it looks the same after a round as before it.
        let length = (f32::from(line.width + font_size * GAP) * scale).round();
        let view = [bounds.left(), bounds.right()].map(|x| f32::from(x) * scale);
        let color = style.color.into();
        let mut painted = Painted::new(color, view, length, f32::from(font_size) * scale);

        let baseline = (line_height - line.ascent - line.descent) / 2. + line.ascent;
        let letters = [px(0.), px(length / scale)].into_iter().flat_map(|start| {
            let origin = bounds.origin + gpui::point(start, baseline);
            let font_size = line.font_size;
            line.runs.iter().flat_map(move |run| {
                run.glyphs.iter().map(move |glyph| gpui::ShaderTextRun {
                    origin: origin + glyph.position,
                    font_id: run.font_id,
                    glyph_id: glyph.id,
                    font_size,
                    is_emoji: glyph.is_emoji,
                    data: [0.; 8],
                })
            })
        });
        // With room for letters that lean out of their space.
        let area = bounds.dilate(font_size * 0.1);
        if window
            .paint_shader_text(area, painted.text.clone(), letters)
            .is_ok()
        {
            painted.scroll_to(painted.shift(now.saturating_duration_since(self.since)));
            self.painted = Some(painted);
        }
    }
}
/// How a name looks.
#[derive(Clone, Copy)]
pub(crate) struct NameLook {
    pub(crate) size: f32,
    pub(crate) line_height: f32,
    pub(crate) weight: FontWeight,
    pub(crate) color: Hsla,
}

impl NameLook {
    pub(crate) fn title(size: f32, line_height: f32) -> Self {
        Self {
            size,
            line_height,
            weight: FontWeight::BOLD,
            color: with_alpha(TEXT, 1.),
        }
    }

    pub(crate) fn detail(size: f32, line_height: f32, alpha: f32) -> Self {
        Self {
            weight: FontWeight::NORMAL,
            color: with_alpha(TEXT, alpha),
            ..Self::title(size, line_height)
        }
    }

    fn style(&self, window: &Window) -> TextStyle {
        TextStyle {
            color: self.color,
            font_size: px(self.size).into(),
            line_height: relative(self.line_height),
            font_weight: self.weight,
            ..window.text_style()
        }
    }

    fn text(&self) -> gpui::Div {
        div()
            .text_size(px(self.size))
            .line_height(relative(self.line_height))
            .font_weight(self.weight)
            .text_color(self.color)
    }
}

/// Where the second row of `title` starts, if it needs more than two in this
/// width.
fn second_row(
    title: &SharedString,
    style: &TextStyle,
    width: Pixels,
    window: &Window,
) -> Option<usize> {
    let font_size = style.font_size.to_pixels(window.rem_size());
    let run: TextRun = style.clone().to_run(title.len());
    let lines = window
        .text_system()
        .shape_text(title.clone(), font_size, &[run], Some(width), None)
        .ok()?;
    let [line] = &lines[..] else {
        return None;
    };
    let [first, _, ..] = &line.wrap_boundaries[..] else {
        return None;
    };
    let run = line.unwrapped_layout.runs.get(first.run_ix)?;
    Some(run.glyphs.get(first.glyph_ix)?.index)
}

/// A row that scrolls, as wide as it can be.
fn scrolling_row(
    text: SharedString,
    style: TextStyle,
    scroll: &SharedTitle,
    window: &Window,
) -> impl IntoElement + use<> {
    let line_height = style.line_height_in_pixels(window.rem_size());
    let scroll = scroll.clone();
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| scroll.borrow_mut().paint(&text, &style, bounds, window),
    )
    .flex_none()
    .w_full()
    .h(line_height)
}

/// `title` in two rows of this width at most.
pub(crate) fn two_row_title(
    title: &SharedString,
    look: NameLook,
    width: f32,
    scroll: &SharedTitle,
    window: &Window,
) -> AnyElement {
    let style = look.style(window);
    let text = look.text();
    let Some(second) = second_row(title, &style, px(width), window) else {
        return text
            .line_clamp(2)
            .text_ellipsis()
            .child(title.clone())
            .into_any_element();
    };
    let (first, rest) = title.split_at(second);
    let rest = SharedString::from(rest.trim().to_string());
    text.flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .whitespace_nowrap()
                .child(SharedString::from(first.trim_end().to_string())),
        )
        .child(scrolling_row(rest, style, scroll, window))
        .into_any_element()
}

/// `name` in one row of this width, which scrolls if it's longer.
pub(crate) fn one_row_name(
    name: &SharedString,
    look: NameLook,
    width: f32,
    scroll: &SharedTitle,
    window: &Window,
) -> AnyElement {
    let style = look.style(window);
    let font_size = style.font_size.to_pixels(window.rem_size());
    let run = style.clone().to_run(name.len());
    let line = window
        .text_system()
        .shape_line(name.clone(), font_size, &[run], None);
    if line.width <= px(width) {
        return look
            .text()
            .truncate()
            .child(name.clone())
            .into_any_element();
    }
    scrolling_row(name.clone(), style, scroll, window).into_any_element()
}
#[cfg(test)]
mod tests {
    use super::*;

    const LENGTH: f32 = 900.;
    const PER_SECOND: f32 = 60.;

    fn at(seconds: f32) -> f32 {
        shift_at(seconds, LENGTH, PER_SECOND)
    }

    #[test]
    fn rests_goes_around_once_and_rests_again() {
        let round = LENGTH / PER_SECOND + RAMP;
        assert_eq!((at(0.), at(REST)), (0., 0.));
        assert!((at(REST + round / 2.) - LENGTH / 2.).abs() < 0.1);
        assert!(at(REST + round - 0.01) > LENGTH - 0.1);
        assert_eq!(at(REST + round + 0.1), 0.);
        assert!(at(2. * REST + round + 1.) > 0.);
    }

    #[test]
    fn speeds_up_and_slows_down_smoothly() {
        const STEP: f32 = 1. / 60.;
        let round = LENGTH / PER_SECOND + RAMP;
        let steps = (round / STEP) as usize;
        let mut last = 0.;
        for i in 0..steps {
            let t = REST + i as f32 * STEP;
            let speed = (at(t + STEP) - at(t)) / STEP;
            assert!((-0.1..PER_SECOND + 0.1).contains(&speed), "{t}: {speed}");
            // From one frame to the next, no more than the ramps change it.
            let most = PER_SECOND * STEP / RAMP + 0.1;
            assert!((speed - last).abs() < most, "{t}: {last} to {speed}");
            last = speed;
        }
    }

    #[test]
    fn a_short_round_still_ends_where_it_began() {
        for i in 0..2000 {
            let shift = shift_at(i as f32 * 0.01, 20., PER_SECOND);
            assert!((0. ..=20.).contains(&shift), "{shift}");
        }
    }

    #[cfg(windows)]
    mod shader_tests {
        use gpui::{ShaderTextGlyph, rgb};

        use super::*;
        use crate::lyrics::draw_text;

        const SIDE: u32 = 20;
        /// Where the letter is, before it scrolls.
        const LEFT: u32 = 40;

        /// How bright each pixel across the middle is, with one solid letter there.
        fn draw(kind: u32, shift: f32, fade: f32) -> Vec<[u8; 4]> {
            let width = 100;
            let mut painted = Painted::new(rgb(0xffffff), [20., 80.], 200., 1.);
            painted.fade = fade;
            painted.scroll_to(shift);
            let glyph = ShaderTextGlyph {
                origin: [LEFT as f32, 10.],
                size: [SIDE as f32; 2],
                kind,
                ..Default::default()
            };
            let image = draw_text(&painted.text, (width, 40), &[glyph], SIDE);
            (0..width).map(|x| image.get_pixel(x, 20).0).collect()
        }

        #[test]
        fn moves_by_parts_of_pixels() {
            let row = draw(0, 10.25, 0.);
            // From 29.75 to 49.75.
            let level = |x: usize| f32::from(row[x][0]) / 255.;
            for (x, want) in [
                (28, 0.),
                (29, 0.25),
                (30, 1.),
                (48, 1.),
                (49, 0.75),
                (50, 0.),
            ] {
                assert!((level(x) - want).abs() < 0.01, "{x}: {}", level(x));
            }
        }

        #[test]
        fn subpixels_move_by_thirds_of_pixels() {
            // Two thirds to the right of 39: only the last of its subpixels is lit.
            let row = draw(2, 1. / 3., 0.);
            assert_eq!(row[38][..3], [0, 0, 0]);
            let [r, g, b, _] = row[39];
            assert!(r < 3 && g < 3 && b > 252, "{:?}", row[39]);
            assert_eq!(row[45][..3], [255, 255, 255]);
            let [r, g, b, _] = row[59];
            assert!(r > 252 && g > 252 && b < 3, "{:?}", row[59]);
        }

        #[test]
        fn fades_where_it_is_cut_off() {
            // Scrolled to the left end, which starts at 20.
            let row = draw(0, 20., 10.);
            assert!(row[20][0] < 5 && row[39][0] == 255);
            assert!((21..30).all(|x| row[x][0] >= row[x - 1][0]));
            assert!((100..155).contains(&row[25][0]), "{}", row[25][0]);
            // At rest nothing is faded there.
            let mut painted = Painted::new(rgb(0xffffff), [20., 80.], 200., 1.);
            painted.scroll_to(0.);
            assert_eq!(painted.params.fades[0], 0.);
            painted.scroll_to(200.);
            assert_eq!(painted.params.fades[0], 0.);
        }
    }
}
