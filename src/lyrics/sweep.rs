//! The karaoke-style wipe across the current lyric line.
//!
//! An edge moves pixel by pixel through the text, row after row when the line
//! wraps, so letters light up gradually rather than one at a time. A letter it's
//! passing is drawn in slices, bright behind the edge and dim ahead of it, with
//! a few in between to make it soft. Letters rise a little as it reaches them and
//! sink back behind it. Those ahead of it stay still.
//!
//! Timing: LRC files only say when each line starts, so the wipe runs at a
//! typical singing pace from the line's start, finishing a little before
//! the next line (singers rarely sing right up to it). A line that has somewhat
//! longer than that is likely sung slowly, so its wipe can be stretched to fit.
//! One with far longer is followed by a musical break, and keeps the usual pace.
//! After the wipe the line holds fully lit.

use std::time::Duration;

use gpui::{
    App, Bounds, ContentMask, Hsla, Pixels, SharedString, TextAlign, TextRun, Window, WrapBoundary,
    WrappedLine, point, px, size,
};

use super::anim::edge_opacity;

/// Width of the soft leading edge, in pixels, and how many bands draw it.
const FEATHER: f32 = 28.0;
const FEATHER_BANDS: usize = 4;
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

/// How long a letter takes to rise once the edge reaches it, in seconds. Quick
/// enough to be at the top while the soft edge is still passing.
const RISE: f32 = 0.12;
/// How long it then takes to sink back.
const SINK: f32 = 0.45;
/// How far it rises, as a fraction of the text size.
const LIFT: f32 = 0.06;

/// How far along the wipe of a line is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sweep {
    /// Seconds since the line started. Negative before that.
    elapsed: f32,
    /// Seconds the wipe takes.
    span: f32,
}

impl Sweep {
    /// How much of the line is lit, 0..=1.
    pub fn progress(self) -> f32 {
        (self.elapsed / self.span).clamp(0., 1.)
    }

    /// Letters are still being lit or on the move.
    pub fn moving(self) -> bool {
        self.elapsed > 0. && self.elapsed < self.span + RISE + SINK
    }

    /// How high a letter is, 0..=1, if it starts `start` px into a text `total`
    /// px long.
    fn height(self, start: f32, total: f32) -> f32 {
        let since = self.elapsed - self.span * start / (total + FEATHER);
        let t = if since < RISE {
            since / RISE
        } else {
            1. - (since - RISE) / SINK
        };
        let t = t.clamp(0., 1.);
        t * t * (3. - 2. * t)
    }
}

/// The wipe of a line at `pos` in the song.
///
/// `start`: when the line begins. `next`: when the following line begins
/// (or the track ends), if known. `chars`: letters in the line.
/// `per_char`: seconds per letter at the pace the user picked. `fit`: stretch it
/// if the line goes on for longer.
pub fn sweep(
    pos: Duration,
    start: Duration,
    next: Option<Duration>,
    chars: usize,
    per_char: f32,
    fit: bool,
) -> Sweep {
    let usual = CAP_BASE + chars as f32 * per_char;
    let longest = if fit {
        (usual * MAX_STRETCH).min(usual + MAX_EXTRA)
    } else {
        usual
    };
    let span = next
        .and_then(|n| n.checked_sub(start))
        .map(|gap| gap.as_secs_f32() * GAP_FRACTION)
        .filter(|time| *time <= longest)
        .unwrap_or(usual)
        .max(MIN_DURATION);
    let elapsed = pos.as_secs_f32() - start.as_secs_f32();
    Sweep { elapsed, span }
}

/// The bands to paint at wipe `progress` over text `total` px long:
/// `(from, to, strength)`, strength 1 for the fully lit part, fading
/// toward 0 across the soft edge.
pub fn bands(total: f32, progress: f32) -> Vec<(f32, f32, f32)> {
    // The edge travels far enough that at progress 1 even the faintest
    // band has passed the end of the text.
    let edge = progress.clamp(0., 1.) * (total + FEATHER);
    let solid_end = edge - FEATHER;
    let mut out = vec![(0., solid_end.max(0.), 1.)];
    let step = FEATHER / FEATHER_BANDS as f32;
    for j in 0..FEATHER_BANDS {
        let from = solid_end + j as f32 * step;
        let strength = 1. - (j as f32 + 0.5) / FEATHER_BANDS as f32;
        out.push((from.max(0.), (from + step).max(0.), strength));
    }
    out.retain(|(from, to, _)| to > from);
    out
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

/// Shape `text` in the inherited style, wrapped to `width`.
fn shape(
    text: &SharedString,
    color: Hsla,
    width: Pixels,
    window: &mut Window,
) -> Option<WrappedLine> {
    let style = window.text_style();
    let font_size = style.font_size.to_pixels(window.rem_size());
    let run = TextRun {
        color,
        ..style.to_run(text.len())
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
        let Some(line) = shape(text, style.color, bounds.size.width, window) else {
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

/// Like [`paint_faded`], but as far through its wipe as `sweep` says.
///
/// `unlit`/`lit` are the colors ahead of and behind the edge. Letters only
/// go up to `raise` of the full height.
pub fn paint_swept(
    text: &SharedString,
    sweep: Sweep,
    raise: f32,
    (unlit, lit): (Hsla, Hsla),
    fade: EdgeFade,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let line_height = window.text_style().line_height_in_pixels(window.rem_size());
    let Some(line) = shape(text, lit, bounds.size.width, window) else {
        return;
    };
    let layout = &line.unwrapped_layout;
    let total = f32::from(layout.width);
    let mut bands = bands(total, sweep.progress());
    let lit_end = bands.last().map_or(0., |(_, to, _)| *to);
    bands.push((lit_end, f32::INFINITY, 0.));

    let scale = window.scale_factor();
    let lift = f32::from(layout.font_size) * LIFT * scale * raise;
    let baseline = (line_height - layout.ascent - layout.descent) / 2. + layout.ascent;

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

    window.paint_layer(|window| {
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
            let origin = point(
                bounds.left() + glyph.position.x - row_start,
                bounds.top() + line_height * row as f32 + baseline + glyph.position.y,
            );
            let up = lift * sweep.height(start, total);
            let baseline_y = (f32::from(origin.y) * scale).round();
            let at = |up: f32| point(origin.x, px((baseline_y - up) / scale));
            if glyph.is_emoji {
                window
                    .paint_emoji(at(up.round()), font_id, glyph.id, layout.font_size)
                    .ok();
                continue;
            }
            let paint = |window: &mut Window, strength: f32| {
                let alpha = (unlit.a + (lit.a - unlit.a) * strength) * opacity;
                let (lower, upper) = between_pixels(alpha, up.fract());
                for (up, a) in [(up.floor(), lower), (up.floor() + 1., upper)] {
                    if a > 0. {
                        let color = Hsla { a, ..lit };
                        window
                            .paint_glyph(at(up), font_id, glyph.id, layout.font_size, color)
                            .ok();
                    }
                }
            };

            // Most letters are in one band as a whole.
            let whole = bands
                .iter()
                .find(|(from, to, _)| start >= *from && end <= *to);
            if let Some(&(_, _, strength)) = whole {
                paint(window, strength);
                continue;
            }
            // Slices meet at whole pixels, or they would overlap there. The outer
            // ones have room for letters that lean out of their space.
            let slice_x = |x: f32| {
                let x = f32::from(bounds.left() - row_start) + x.clamp(start, end);
                px((x * scale).round() / scale)
            };
            for &(from, to, strength) in &bands {
                if to <= start || from >= end {
                    continue;
                }
                let left = slice_x(from) - if from <= start { line_height } else { px(0.) };
                let right = slice_x(to) + if to >= end { line_height } else { px(0.) };
                if right <= left {
                    continue;
                }
                let clip = Bounds::new(
                    point(left, origin.y - line_height * 2.),
                    size(right - left, line_height * 4.),
                );
                window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                    paint(window, strength);
                });
            }
        }
    });
}

/// Letters can only be drawn at whole pixels, so one that's `part` of the way
/// from a pixel to the one above is drawn at both. These are the alphas for the
/// lower and the upper copy that make it look like one of `alpha`.
fn between_pixels(alpha: f32, part: f32) -> (f32, f32) {
    if part <= 0. {
        (alpha, 0.)
    } else if alpha < 0.99 {
        // Where they overlap, they add up to exactly `alpha`.
        let upper = alpha * part;
        ((alpha - upper) / (1. - upper), upper)
    } else {
        // One of them has to be opaque for that.
        let part = part * 2.;
        (alpha * (2. - part).min(1.), alpha * part.min(1.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACE: f32 = 0.075;

    fn secs(s: f32) -> Duration {
        Duration::from_secs_f32(s)
    }

    fn progress(
        pos: Duration,
        start: Duration,
        next: Option<Duration>,
        chars: usize,
        pace: f32,
    ) -> f32 {
        sweep(pos, start, next, chars, pace, false).progress()
    }

    #[test]
    fn letters_rise_at_the_edge_and_sink_behind_it() {
        let height = |elapsed, start| Sweep { elapsed, span: 2. }.height(start, 300.);
        let per_sec = (300. + FEATHER) / 2.;
        let edge = per_sec;
        // Ahead of the edge, nothing has moved. Long behind it, it's all over.
        assert_eq!(height(1., edge), 0.);
        assert_eq!(height(1., edge + 20.), 0.);
        assert_eq!(height(1., edge - (RISE + SINK) * per_sec - 1.), 0.);
        let top = edge - RISE * per_sec;
        assert!((height(1., top) - 1.).abs() < 1e-3);
        assert!(top > edge - FEATHER);
        assert!(height(1., top + 10.) < 1. && height(1., top - 10.) < 1.);
        assert_eq!(height(-1., 0.), 0.);

        // The last letter moves on for a bit after the wipe is done.
        let after = |secs| Sweep {
            elapsed: 2. + secs,
            span: 2.,
        };
        assert!(after(RISE).moving() && after(RISE).height(300., 300.) > 0.);
        assert!(!after(RISE + SINK).moving());
        assert_eq!(after(RISE + SINK).height(300., 300.), 0.);
    }

    #[test]
    fn a_letter_between_pixels_keeps_its_brightness() {
        for alpha in [0.24, 0.6, 0.95, 1.] {
            assert_eq!(between_pixels(alpha, 0.), (alpha, 0.));
            for part in [0.1, 0.5, 0.9] {
                let (lower, upper) = between_pixels(alpha, part);
                let both = upper + lower * (1. - upper);
                assert!((both - alpha).abs() < 1e-3, "{alpha} {part}: {both}");
            }
            let (lower, upper) = between_pixels(alpha, 0.9999);
            assert!(
                lower < 0.01 && (upper - alpha).abs() < 0.01,
                "{lower} {upper}"
            );
        }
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
        let span = |gap, fit| sweep(secs(0.), secs(0.), Some(secs(gap)), 20, PACE, fit).span;
        let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
        assert!(near(span(4., false), 1.9));
        assert!(near(span(4., true), 3.6));
        assert!(near(span(1.5, true), 1.35));
        // Over three times as long is a break.
        assert!(near(span(6.3, true), 5.67));
        assert!(near(span(6.4, true), 1.9));
        // So is over five seconds more, for a long line that usually takes 4.9s.
        let long = |gap| sweep(secs(0.), secs(0.), Some(secs(gap)), 60, PACE, true).span;
        assert!(near(long(10.9), 9.81));
        assert!(near(long(11.2), 4.9));
        // Nothing to go by for the last line.
        assert!(near(
            sweep(secs(0.), secs(0.), None, 20, PACE, true).span,
            1.9
        ));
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
    fn bands_light_nothing_at_start_everything_at_end() {
        assert!(bands(300., 0.).is_empty());
        let end = bands(300., 1.);
        // Fully lit across the whole text, and every faint band past it.
        assert_eq!(end[0], (0., 300., 1.));
        assert!(end[1..].iter().all(|(from, _, _)| *from >= 300.));
    }

    #[test]
    fn bands_fade_and_tile_without_gaps() {
        let bs = bands(300., 0.5);
        for w in bs.windows(2) {
            assert!((w[0].1 - w[1].0).abs() < 1e-3, "gap between {w:?}");
            assert!(w[0].2 > w[1].2, "strength should fall: {w:?}");
        }
        // Midway the soft edge sits around the middle of the text.
        let edge = bs.last().unwrap().1;
        assert!((edge - 164.).abs() < 1., "{edge}");
    }
}
