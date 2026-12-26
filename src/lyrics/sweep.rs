//! The karaoke-style wipe across the current lyric line.
//!
//! An edge moves pixel by pixel through the text, row after row when the line
//! wraps, so letters light up gradually rather than one at a time. It's soft:
//! bright behind it and dim ahead of it. Letters rise a little as it reaches them
//! and sink back behind it, slowly in words that are held and quickly in fast
//! ones. Those ahead of it stay still. The graphics card draws all that: see
//! wipe.rs.
//!
//! Timing: some lyrics say when each word is sung, and then the edge is at each
//! word on time. Most only say when each line starts, so the wipe runs at a
//! typical singing pace from the line's start, finishing a little before
//! the next line (singers rarely sing right up to it). A line that has somewhat
//! longer than that is likely sung slowly, so its wipe can be stretched to fit.
//! One with far longer is followed by a musical break, and keeps the usual pace.
//! After the wipe the line holds fully lit.

use std::time::Duration;

use gpui::{
    App, Bounds, ContentMask, Hsla, Pixels, SharedString, TextAlign, TextRun, TextStyle, Window,
    WrappedLine, point, px, size,
};
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
use gpui::{ShaderTextRun, WrapBoundary};

pub use super::wipe::Swept;
use super::{LyricLine, anim::edge_opacity};

/// Width of the soft leading edge, in pixels.
pub(super) const FEATHER: f32 = 28.0;
/// How long a line's wipe usually takes: a short lead-in plus a per-letter
/// allowance (the user's pace setting; ~0.075s is normal singing speed).
const CAP_BASE: f32 = 0.4;
/// Finish this fraction of the way to the next line's start.
const GAP_FRACTION: f32 = 0.9;
/// A wipe is stretched to at most this many times its usual length, and by at
/// most this many seconds. Lines with more time than that have a break after
/// them. Of the lines in well-known songs, about one in twenty does.
const MAX_STRETCH: f32 = 3.;
const MAX_EXTRA: f32 = 5.;
/// Never wipe faster than this, even for lines only a moment apart.
const MIN_DURATION: f32 = 0.25;

/// How long a letter takes to rise once the edge reaches it, in seconds, if it's
/// sung at [`USUAL_PACE`]. Quick enough to be at the top while the soft edge is
/// still passing.
pub(super) const RISE: f32 = 0.12;
/// How long it then takes to sink back.
pub(super) const SINK: f32 = 0.45;
/// Seconds per letter that singing usually takes.
const USUAL_PACE: f32 = 1. / 13.;
/// How many times as long as usual those two can take, at the least and at the
/// most. A stretched line never needs more.
const TEMPO: (f32, f32) = (0.6, MAX_STRETCH);
/// How long the soft edge takes to close up once the edge waits, in seconds.
const CATCH_UP: f32 = 0.25;
/// How far it rises, as a fraction of the text size.
const LIFT: f32 = 0.06;

/// Where the edge has got to in a line, and where it goes from there.
#[derive(Clone, Debug, PartialEq)]
pub struct Sweep {
    /// Seconds since the line started. Negative before that.
    pub(super) elapsed: f32,
    /// At least the start and the end.
    stops: Vec<Stop>,
}

/// When the edge is where.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stop {
    /// Seconds since the line started.
    time: f32,
    /// Bytes into the text.
    at: usize,
    /// How many times as long as usual the letters up to here take to rise and
    /// sink.
    tempo: f32,
}

impl Stop {
    fn new(time: f32, at: usize, secs_per_letter: f32) -> Self {
        let tempo = (secs_per_letter / USUAL_PACE).clamp(TEMPO.0, TEMPO.1);
        Self { time, at, tempo }
    }
}

impl Sweep {
    /// Through text of `letters`, at the same pace all the way.
    #[cfg(test)]
    pub(super) fn steady(elapsed: f32, span: f32, letters: usize) -> Self {
        let pace = span / letters as f32;
        let stops = vec![Stop::new(0., 0, pace), Stop::new(span, letters, pace)];
        Self { elapsed, stops }
    }

    /// Seconds the wipe takes.
    fn span(&self) -> f32 {
        self.stops.last().map_or(0., |stop| stop.time)
    }

    /// How much of the wipe's time is over, 0..=1.
    pub fn progress(&self) -> f32 {
        (self.elapsed / self.span().max(1e-3)).clamp(0., 1.)
    }

    /// Letters are still being lit or on the move.
    pub fn moving(&self) -> bool {
        // The letters of a slow word can be the last to settle.
        let settled = |stop: &Stop| stop.time + (RISE + SINK) * stop.tempo;
        self.elapsed > 0. && self.stops.iter().any(|stop| self.elapsed < settled(stop))
    }

    /// Its way through text that's `total` px long, with byte `at` of it
    /// `x_of(at)` px in.
    pub(super) fn path(&self, total: f32, x_of: impl Fn(usize) -> f32) -> Path {
        let mut furthest = 0.;
        let last = self.stops.len().saturating_sub(1);
        let points = self.stops.iter().enumerate().map(|(i, stop)| {
            // It ends far enough past the text to have all of the soft edge
            // behind it.
            let x = if i == last {
                total + FEATHER
            } else {
                x_of(stop.at)
            };
            furthest = x.max(furthest);
            Point {
                time: stop.time,
                x: furthest,
                tempo: stop.tempo,
            }
        });
        Path(points.collect())
    }
}

/// A [`Stop`] with its place in pixels.
#[derive(Clone, Copy)]
struct Point {
    time: f32,
    x: f32,
    tempo: f32,
}

/// Where the edge is when. Neither ever goes back.
pub(super) struct Path(Vec<Point>);

impl Path {
    /// Where the edge is at `time`.
    fn x_at(&self, time: f32) -> f32 {
        let next = self.0.partition_point(|p| p.time <= time);
        match (next.checked_sub(1).map(|i| self.0[i]), self.0.get(next)) {
            (Some(a), Some(b)) => a.x + (b.x - a.x) * (time - a.time) / (b.time - a.time),
            (Some(a), None) => a.x,
            (None, _) => 0.,
        }
    }

    /// When the edge goes past `x`, and the tempo there. If it waits there, that's
    /// after the wait.
    pub(super) fn passes(&self, x: f32) -> (f32, f32) {
        let next = self.0.partition_point(|p| p.x <= x);
        match (next.checked_sub(1).map(|i| self.0[i]), self.0.get(next)) {
            (Some(a), Some(b)) => {
                let time = a.time + (b.time - a.time) * (x - a.x) / (b.x - a.x);
                (time, b.tempo)
            }
            (Some(a), None) => (a.time, a.tempo),
            (None, _) => (0., 1.),
        }
    }

    /// The start and end of the soft edge at `time`.
    pub(super) fn soft_edge(&self, time: f32) -> (f32, f32) {
        let edge = self.x_at(time);
        let mut width = FEATHER;
        for (from, to) in self.0.iter().zip(self.0.iter().skip(1)) {
            if to.x > from.x || from.time >= time {
                continue;
            }
            // It closes up where the edge waits, and opens again from there.
            let waited = (to.time.min(time) - from.time) / CATCH_UP;
            width = width.min(edge - from.x + FEATHER * (1. - waited).max(0.));
        }
        (edge - width, edge)
    }

    /// How high a letter that starts at `x` is at `time`, 0..=1. As in wipe.hlsl,
    /// which works it out for every letter.
    #[cfg(test)]
    pub(super) fn height(&self, time: f32, x: f32) -> f32 {
        let (passed, tempo) = self.passes(x);
        let since = (time - passed) / tempo;
        let t = if since < RISE {
            since / RISE
        } else {
            1. - (since - RISE) / SINK
        };
        let t = t.clamp(0., 1.);
        t * t * (3. - 2. * t)
    }
}

/// The wipe of `line` at `pos` in the song.
///
/// `next`: when the following line begins (or the track ends), if known.
/// `per_char`: seconds per letter at the pace the user picked. `fit`: stretch it
/// if the line goes on for longer. Those two are for lines that don't say when
/// their words are sung.
pub fn sweep(
    pos: Duration,
    line: &LyricLine,
    next: Option<Duration>,
    per_char: f32,
    fit: bool,
) -> Sweep {
    let elapsed = pos.as_secs_f32() - line.time.as_secs_f32();
    let time = next
        .and_then(|n| n.checked_sub(line.time))
        .map(|gap| gap.as_secs_f32());
    if !line.words.is_empty() {
        let stops = word_stops(line, time, per_char);
        return Sweep { elapsed, stops };
    }

    let usual = CAP_BASE + line.text.chars().count() as f32 * per_char;
    let longest = if fit {
        (usual * MAX_STRETCH).min(usual + MAX_EXTRA)
    } else {
        usual
    };
    let span = time
        .map(|time| time * GAP_FRACTION)
        .filter(|time| *time <= longest)
        .unwrap_or(usual)
        .max(MIN_DURATION);
    let pace = per_char * span / usual;
    Sweep {
        elapsed,
        stops: vec![
            Stop::new(0., 0, pace),
            Stop::new(span, line.text.len(), pace),
        ],
    }
}

/// The stops of a line that says when its words are sung. `time` is how long
/// there is until the next line.
fn word_stops(line: &LyricLine, time: Option<f32>, per_char: f32) -> Vec<Stop> {
    let words = &line.words.starts;
    let mut stops = vec![Stop::new(0., 0, per_char)];
    for (i, word) in words.iter().enumerate() {
        let start = word.after.as_secs_f32();
        let next = words.get(i + 1);
        let at_end = next.map_or(line.text.len(), |next| next.at);
        let letters = line
            .text
            .get(word.at..at_end)
            .map_or(1, |word| word.trim_end().chars().count())
            .max(1) as f32;
        let usual = letters * per_char;
        let length = match next {
            // Held until the next one, unless that's after a break.
            Some(next) => {
                let gap = next.after.as_secs_f32() - start;
                if gap > usual + MAX_EXTRA { usual } else { gap }
            }
            // The end is sometimes given as right after the last word's start.
            None => {
                let given = line.words.end.map_or(0., |end| end.as_secs_f32() - start);
                let room = time.map_or(f32::INFINITY, |time| time - start);
                given.max(usual.min(room)).max(0.)
            }
        };
        let pace = length / letters;
        stops.push(Stop::new(start, word.at, pace));
        stops.push(Stop::new(start + length, at_end, pace));
    }
    stops
}

/// How rows of lyrics fade near the top and bottom of the view. Each row goes by
/// its own place, so a long lyric doesn't vanish when its last row reaches the
/// edge.
#[derive(Clone, Copy)]
pub struct EdgeFade {
    pub view: Bounds<Pixels>,
    /// Height of the fade.
    pub height: f32,
}

impl EdgeFade {
    /// Opacity of row `row` of a text whose first row starts at `top`.
    fn row_opacity(&self, top: Pixels, line_height: Pixels, row: usize) -> f32 {
        let row_h = f32::from(line_height);
        let row_top = f32::from(top - self.view.top()) + row_h * row as f32;
        let view_h = f32::from(self.view.size.height);
        edge_opacity(row_top, row_top + row_h, view_h, self.height)
    }
}

/// Shape `text` in this style, wrapped to `width`.
fn shape(
    text: &SharedString,
    style: &TextStyle,
    color: Hsla,
    width: Pixels,
    window: &mut Window,
) -> Option<WrappedLine> {
    let font_size = style.font_size.to_pixels(window.rem_size());
    let run = TextRun {
        color,
        ..style.clone().to_run(text.len())
    };
    window
        .text_system()
        .shape_text(text.clone(), font_size, &[run], Some(width), None)
        .ok()
        .and_then(|lines| lines.into_iter().next())
}

/// Paint `text` in the inherited style and color, each row as faded as it
/// should be where it is.
pub fn paint_faded(
    text: &SharedString,
    fade: EdgeFade,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    let style = window.text_style();
    let line_height = style.line_height_in_pixels(window.rem_size());
    let rows = (bounds.size.height / line_height).round() as usize;
    if rows == 0 {
        return;
    }
    let mut all_hidden = true;
    let mut all_opaque = true;
    for row in 0..rows {
        let opacity = fade.row_opacity(bounds.top(), line_height, row);
        if opacity > 0. {
            all_hidden = false;
        }
        if opacity < 0.999 {
            all_opaque = false;
        }
    }
    if all_hidden {
        return;
    }
    if all_opaque {
        let Some(line) = shape(text, &style, style.color, bounds.size.width, window) else {
            return;
        };
        line.paint(
            bounds.origin,
            line_height,
            TextAlign::Left,
            Some(bounds),
            window,
            cx,
        )
        .ok();
        return;
    }
    for row in 0..rows {
        let opacity = fade.row_opacity(bounds.top(), line_height, row);
        if opacity <= 0. {
            continue;
        }
        let Some(line) = shape(
            text,
            &style,
            style.color.opacity(opacity),
            bounds.size.width,
            window,
        ) else {
            return;
        };
        // Wider than the text, for letters that lean out of their space.
        let clip = Bounds::new(
            point(
                bounds.left() - line_height,
                bounds.top() + line_height * row as f32,
            ),
            size(bounds.size.width + line_height * 2., line_height),
        );
        window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
            line.paint(
                bounds.origin,
                line_height,
                TextAlign::Left,
                Some(bounds),
                window,
                cx,
            )
            .ok();
        });
    }
}

/// The parts of a row from `start` to `end` along the text that are each lit
/// evenly, and how much, with the soft edge going from `from` to `to`.
#[cfg(any(test, target_os = "macos", target_os = "ios"))]
fn strips((start, end): (f32, f32), (from, to): (f32, f32)) -> Vec<(f32, f32, f32)> {
    const STEPS: usize = 8;
    let step = (to - from) / STEPS as f32;
    let mut strips = vec![(f32::MIN, from, 1.)];
    strips.extend((0..STEPS).map(|i| {
        let i = i as f32;
        let strength = 1. - (i + 0.5) / STEPS as f32;
        (from + step * i, from + step * (i + 1.), strength)
    }));
    strips.push((to, f32::MAX, 0.));
    strips
        .into_iter()
        .map(|(from, to, strength)| (from.max(start), to.min(end), strength))
        .filter(|(from, to, _)| from < to)
        .collect()
}

/// Like [`paint_faded`], but in `style` and as far through its wipe as `sweep`
/// says. That can be changed later, without painting it again.
///
/// `unlit`/`lit` are the colors ahead of and behind the edge. Letters only
/// go up to `raise` of the full height.
#[allow(clippy::too_many_arguments)]
pub fn paint_swept(
    text: &SharedString,
    style: &TextStyle,
    sweep: &Sweep,
    raise: f32,
    (unlit, lit): (Hsla, Hsla),
    fade: EdgeFade,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    #[cfg_attr(
        not(any(target_os = "macos", target_os = "ios")),
        allow(unused_variables)
    )]
    cx: &mut App,
) -> Option<Swept> {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        // The letters stay still here.
        let _ = raise;
        let line_height = style.line_height_in_pixels(window.rem_size());
        let line = shape(text, style, lit, bounds.size.width, window)?;
        let layout = &line.unwrapped_layout;
        let total = f32::from(layout.width);
        let edge = sweep
            .path(total, |at| f32::from(layout.x_for_index(at)))
            .soft_edge(sweep.elapsed);
        let mut starts = vec![0.];
        starts.extend(line.wrap_boundaries.iter().filter_map(|b| {
            let glyph = layout.runs.get(b.run_ix)?.glyphs.get(b.glyph_ix)?;
            Some(f32::from(glyph.position.x))
        }));
        for (row, &start) in starts.iter().enumerate() {
            let opacity = fade.row_opacity(bounds.top(), line_height, row);
            if opacity <= 0. {
                continue;
            }
            let end = starts.get(row + 1).copied().unwrap_or(total);
            for (from, to, strength) in strips((start, end), edge) {
                let color = lit.opacity((unlit.a + (lit.a - unlit.a) * strength) / lit.a * opacity);
                let line = shape(text, style, color, bounds.size.width, window)?;
                // With room for letters that lean out of their space.
                let left = if from <= start {
                    bounds.left() - line_height
                } else {
                    bounds.left() + px(from - start)
                };
                let right = if to >= end {
                    bounds.right() + line_height
                } else {
                    bounds.left() + px(to - start)
                };
                let top = bounds.top() + line_height * row as f32;
                let clip = Bounds::new(point(left, top), size(right - left, line_height));
                window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                    let align = TextAlign::Left;
                    line.paint(bounds.origin, line_height, align, Some(bounds), window, cx)
                        .ok();
                });
            }
        }
        None
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    {
        let line_height = style.line_height_in_pixels(window.rem_size());
        let line = shape(text, style, lit, bounds.size.width, window)?;
        let layout = &line.unwrapped_layout;
        let total = f32::from(layout.width);
        let path = sweep.path(total, |at| f32::from(layout.x_for_index(at)));

        let scale = window.scale_factor();
        let lift = f32::from(layout.font_size) * LIFT * scale * raise;
        let baseline = (line_height - layout.ascent - layout.descent) / 2. + layout.ascent;
        let swept = Swept::new(path, sweep, (unlit, lit), lift, scale);

        let glyphs: Vec<_> = layout
            .runs
            .iter()
            .enumerate()
            .flat_map(|(run_ix, run)| {
                let glyphs = run.glyphs.iter().enumerate();
                glyphs.map(move |(glyph_ix, glyph)| (run_ix, glyph_ix, run.font_id, glyph))
            })
            .collect();
        let mut wraps = line.wrap_boundaries.iter().peekable();
        let mut row = 0;
        let mut row_start = px(0.);
        let mut letters = Vec::with_capacity(glyphs.len());
        for (i, &(run_ix, glyph_ix, font_id, glyph)) in glyphs.iter().enumerate() {
            let starts_row = |b: &&WrapBoundary| b.run_ix == run_ix && b.glyph_ix == glyph_ix;
            if wraps.next_if(starts_row).is_some() {
                row += 1;
                row_start = glyph.position.x;
            }
            let opacity = fade.row_opacity(bounds.top(), line_height, row);
            if opacity <= 0. {
                continue;
            }
            let start = f32::from(glyph.position.x);
            let end = glyphs
                .get(i + 1)
                .map_or(total, |(.., next)| f32::from(next.position.x))
                .max(start);
            letters.push(ShaderTextRun {
                origin: point(
                    bounds.left() + glyph.position.x - row_start,
                    bounds.top() + line_height * row as f32 + baseline + glyph.position.y,
                ),
                font_id,
                glyph_id: glyph.id,
                font_size: layout.font_size,
                is_emoji: glyph.is_emoji,
                data: swept.letter(start, end, f32::from(row_start - bounds.left()), opacity),
            });
        }
        // With room for letters that lean out of their space or go up.
        let area = bounds.dilate(line_height);
        window.paint_shader_text(area, swept.text(), letters).ok()?;
        Some(swept)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::words::{Word, WordTimes},
        *,
    };

    const PACE: f32 = 0.075;

    fn secs(s: f32) -> Duration {
        Duration::from_secs_f32(s)
    }

    fn line(time: f32, text: String) -> LyricLine {
        LyricLine {
            time: secs(time),
            text,
            words: WordTimes::default(),
        }
    }

    fn progress(
        pos: Duration,
        start: Duration,
        next: Option<Duration>,
        chars: usize,
        pace: f32,
    ) -> f32 {
        let line = line(start.as_secs_f32(), "x".repeat(chars));
        sweep(pos, &line, next, pace, false).progress()
    }

    fn span(gap: Option<f32>, chars: usize, fit: bool) -> f32 {
        let line = line(0., "x".repeat(chars));
        sweep(secs(0.), &line, gap.map(secs), PACE, fit).span()
    }

    /// "Hey you", ten pixels a letter.
    fn words(starts: [f32; 2], end: Option<f32>, next: f32) -> Path {
        let mut line = line(10., "Hey you".into());
        line.words = WordTimes {
            starts: [0, 4]
                .into_iter()
                .zip(starts)
                .map(|(at, after)| Word {
                    at,
                    after: secs(after),
                })
                .collect(),
            end: end.map(secs),
        };
        sweep(secs(10.), &line, Some(secs(10. + next)), PACE, true).path(70., |at| at as f32 * 10.)
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn the_edge_is_at_each_word_on_time() {
        let path = words([0.5, 2.], Some(3.), 5.);
        assert_eq!(path.x_at(-1.), 0.);
        assert_eq!(path.x_at(0.5), 0.);
        assert!(near(path.x_at(1.25), 20.));
        assert!(near(path.x_at(2.), 40.));
        assert!(near(path.x_at(3.), 70. + FEATHER));
        // The first letter of a word rises with it.
        assert!(near(path.passes(0.).0, 0.5) && near(path.passes(40.).0, 2.));
    }

    #[test]
    fn the_edge_waits_for_a_word_after_a_break() {
        let path = words([0., 9.], Some(10.), 12.);
        // Done with the first at the usual pace, and all of it lit.
        let usual = 3. * PACE;
        assert!(near(path.x_at(usual), 40.) && near(path.x_at(8.), 40.));
        assert_eq!(path.soft_edge(8.), (40., 40.));
        assert!(near(path.passes(40.).0, 9.));
        // The soft edge opens again as it goes on, up to its full width.
        let (from, to) = path.soft_edge(9.1);
        assert!(near(from, 40.) && to > 40.);
        let (from, to) = path.soft_edge(9.9);
        assert!(near(to - from, FEATHER));
    }

    #[test]
    fn the_last_word_is_never_rushed() {
        let end = |end, next| words([0., 1.], end, next).0.last().unwrap().time;
        let usual = 3. * PACE;
        assert!(near(end(Some(1.01), 5.), 1. + usual));
        assert!(near(end(None, 5.), 1. + usual));
        assert!(near(end(None, 1.1), 1.1));
        assert!(near(end(Some(2.5), 5.), 2.5));
    }

    #[test]
    fn letters_rise_at_the_edge_and_sink_behind_it() {
        let sweep = |elapsed| Sweep {
            elapsed,
            stops: vec![Stop::new(0., 0, USUAL_PACE), Stop::new(2., 30, USUAL_PACE)],
        };
        let path = sweep(0.).path(300., |at| at as f32 * 10.);
        let height = |elapsed, x| path.height(elapsed, x);
        let per_sec = (300. + FEATHER) / 2.;
        let edge = per_sec;
        // Ahead of the edge, nothing has moved. Long behind it, it's all over.
        assert!(near(height(1., edge), 0.));
        assert_eq!(height(1., edge + 20.), 0.);
        assert_eq!(height(1., edge - (RISE + SINK) * per_sec - 1.), 0.);
        let top = edge - RISE * per_sec;
        assert!(near(height(1., top), 1.));
        assert!(top > edge - FEATHER);
        assert!(height(1., top + 10.) < 1. && height(1., top - 10.) < 1.);
        assert_eq!(height(-1., 0.), 0.);

        // The last letter moves on for a bit after the wipe is done.
        assert!(sweep(2. + RISE).moving() && height(2. + RISE, 300.) > 0.);
        assert!(!sweep(2. + RISE + SINK).moving());
        assert_eq!(height(2. + RISE + SINK, 300.), 0.);
    }
    #[test]
    fn letters_move_as_slowly_as_they_are_sung() {
        // Half a second for "Hey " and then three letters over 0.6s, at 0.2s each.
        let path = words([0., 0.5], Some(1.1), 5.);
        let (hey, you) = (path.passes(0.).1, path.passes(40.).1);
        assert!(near(hey, 0.5 / 3. / USUAL_PACE) && near(you, 0.2 / USUAL_PACE));
        // At the top later than usual, and still up when others are back down.
        assert!(near(path.height(0.5 + RISE * you, 40.), 1.));
        assert!(path.height(0.5 + RISE + SINK, 40.) > 0.5);
        // Held for ages, it still comes back down.
        let held = words([0., 1.], Some(9.), 12.);
        assert_eq!(held.passes(40.).1, TEMPO.1);
        // The soft edge is as wide as ever, as it isn't waiting.
        let (from, to) = held.soft_edge(5.);
        assert!(near(to - from, FEATHER));

        // So do those of a stretched line, by as much as it's stretched.
        let tempo = |gap| {
            let line = line(0., "x".repeat(20));
            sweep(secs(0.), &line, Some(secs(gap)), USUAL_PACE, true).stops[1].tempo
        };
        let usual = CAP_BASE + 20. * USUAL_PACE;
        assert!(near(tempo(usual / GAP_FRACTION), 1.));
        assert!(near(tempo(2. * usual / GAP_FRACTION), 2.));
        // Not if it's a break.
        assert!(near(tempo(20.), 1.));
    }

    #[test]
    fn progress_runs_at_singing_pace_from_line_start() {
        // 10 letters: cap is 0.4 + 0.75 = 1.15s, shorter than the gap.
        assert_eq!(
            progress(secs(10.), secs(10.), Some(secs(14.)), 10, PACE),
            0.
        );
        let p = progress(secs(10. + 0.575), secs(10.), Some(secs(14.)), 10, PACE);
        assert!((p - 0.5).abs() < 1e-3, "{p}");
        assert_eq!(
            progress(secs(11.2), secs(10.), Some(secs(14.)), 10, PACE),
            1.
        );
        // Before the line starts (e.g. just seeked): nothing lit.
        assert_eq!(progress(secs(9.), secs(10.), Some(secs(14.)), 10, PACE), 0.);
        // The last line (nothing after it) uses the cap too.
        assert_eq!(progress(secs(12.), secs(10.), None, 10, PACE), 1.);
    }

    #[test]
    fn quick_lines_finish_before_the_next_starts() {
        // 40 letters would take 3.4s, but the next line is 2s away:
        // done by 1.8s.
        let p = progress(secs(1.8), secs(0.), Some(secs(2.)), 40, PACE);
        assert_eq!(p, 1.);
        let p = progress(secs(0.9), secs(0.), Some(secs(2.)), 40, PACE);
        assert!((p - 0.5).abs() < 1e-3, "{p}");
        // But never absurdly fast.
        assert!(progress(secs(0.1), secs(0.), Some(secs(0.05)), 10, PACE) < 1.);
    }

    #[test]
    fn slow_lines_are_stretched_unless_a_break_follows() {
        // 20 letters usually take 1.9s.
        assert!(near(span(Some(4.), 20, false), 1.9));
        assert!(near(span(Some(4.), 20, true), 3.6));
        assert!(near(span(Some(1.5), 20, true), 1.35));
        // Over three times as long is a break.
        assert!(near(span(Some(6.3), 20, true), 5.67));
        assert!(near(span(Some(6.4), 20, true), 1.9));
        // So is over five seconds more, for a long line that usually takes 4.9s.
        assert!(near(span(Some(10.9), 60, true), 9.81));
        assert!(near(span(Some(11.2), 60, true), 4.9));
        // Nothing to go by for the last line.
        assert!(near(span(None, 20, true), 1.9));
    }
    #[test]
    fn rows_of_a_long_lyric_fade_one_at_a_time() {
        let fade = EdgeFade {
            view: Bounds::new(point(px(0.), px(100.)), size(px(800.), px(600.))),
            height: 56.,
        };
        // Two rows of 40, the second cut by the bottom of the view.
        let row = |row| fade.row_opacity(px(590.), px(40.), row);
        assert_eq!(row(0), 1.);
        assert_eq!(row(1), edge_opacity(530., 570., 600., 56.));
        assert_eq!(fade.row_opacity(px(630.), px(40.), 1), 0.);
        assert!(fade.row_opacity(px(630.), px(40.), 0) > 0.);
    }

    #[test]
    fn the_soft_edge_is_outside_the_text_at_the_start_and_end() {
        let path = Sweep::steady(0., 2., 10).path(300., |at| at as f32 * 30.);
        assert!(path.soft_edge(0.).1 <= 0.);
        assert!(near(path.soft_edge(2.).0, 300.) && near(path.soft_edge(9.).0, 300.));
    }

    #[test]
    fn strips_cover_a_row_and_only_get_dimmer() {
        for edge in [
            (-28., 0.),
            (-5., 23.),
            (40., 68.),
            (90., 118.),
            (130., 158.),
        ] {
            let strips = strips((20., 100.), edge);
            assert_eq!(strips.first().unwrap().0, 20.);
            assert_eq!(strips.last().unwrap().1, 100.);
            for pair in strips.windows(2) {
                assert!((pair[0].1 - pair[1].0).abs() < 1e-3 && pair[0].2 > pair[1].2);
            }
        }
        // All before the edge, and all behind it.
        assert_eq!(strips((20., 100.), (-28., 0.)), [(20., 100., 0.)]);
        assert_eq!(strips((20., 100.), (110., 138.)), [(20., 100., 1.)]);
    }
}
