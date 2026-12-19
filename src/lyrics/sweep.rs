//! The karaoke-style wipe across the current lyric line.
//!
//! The line is drawn twice: dim underneath, bright on top. The bright copy
//! is clipped to a rectangle whose edge moves pixel by pixel through the
//! text, row after row when the line wraps, so letters light up gradually
//! rather than one at a time. A few semi-transparent bands just ahead of
//! the edge make it soft.
//!
//! Timing: LRC files only say when each line starts, so the wipe runs at a
//! typical singing pace from the line's start, finishing a little before
//! the next line (singers rarely sing right up to it). After that the line
//! holds fully lit.

use std::time::Duration;

use gpui::{
    App, Bounds, ContentMask, Hsla, Pixels, SharedString, TextAlign, TextRun, Window, WrappedLine,
    point, px, size,
};

use super::anim::edge_opacity;

/// Width of the soft leading edge, in pixels, and how many bands draw it.
const FEATHER: f32 = 28.0;
const FEATHER_BANDS: usize = 7;
/// Longest a line's wipe may take: a short lead-in plus a per-letter
/// allowance (the user's pace setting; ~0.075s is normal singing speed).
const CAP_BASE: f32 = 0.4;
/// Finish this fraction of the way to the next line's start.
const GAP_FRACTION: f32 = 0.9;
/// Never wipe faster than this, even for lines only a moment apart.
const MIN_DURATION: f32 = 0.25;

/// How far through its wipe a line is, 0..=1.
///
/// `start`: when the line begins. `next`: when the following line begins
/// (or the track ends), if known. `chars`: letters in the line.
/// `per_char`: seconds per letter at the pace the user picked.
pub fn progress(
    pos: Duration,
    start: Duration,
    next: Option<Duration>,
    chars: usize,
    per_char: f32,
) -> f32 {
    let cap = CAP_BASE + chars as f32 * per_char;
    let span = next
        .and_then(|n| n.checked_sub(start))
        .map_or(cap, |gap| (gap.as_secs_f32() * GAP_FRACTION).min(cap))
        .max(MIN_DURATION);
    let elapsed = pos.saturating_sub(start).as_secs_f32();
    (elapsed / span).clamp(0., 1.)
}

/// One piece of a wipe band: on wrapped row `row`, from `x0` to `x1`.
#[derive(Debug, PartialEq)]
pub struct Span {
    pub row: usize,
    pub x0: f32,
    pub x1: f32,
}

/// Map the stretch `from..to` of the text — measured in pixels along the
/// text as if all its wrapped rows were laid end to end — onto rows.
pub fn spans(row_widths: &[f32], from: f32, to: f32) -> Vec<Span> {
    let mut out = Vec::new();
    let mut offset = 0.;
    for (row, &width) in row_widths.iter().enumerate() {
        let x0 = (from - offset).clamp(0., width);
        let x1 = (to - offset).clamp(0., width);
        if x1 > x0 {
            out.push(Span { row, x0, x1 });
        }
        offset += width;
    }
    out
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

/// Paint the lit part of `text` inside `bounds`, on top of the dim copy
/// that `paint_faded` already drew there.
///
/// `unlit`/`lit` are the colours of the dim copy and of fully lit text.
/// Uses the text style inherited from the enclosing element, so the
/// shaping (and wrapping) matches the dim copy exactly.
pub fn paint_lit(
    text: &SharedString,
    progress: f32,
    (unlit, lit): (Hsla, Hsla),
    fade: EdgeFade,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    if text.is_empty() || progress <= 0. {
        return;
    }
    let line_height = window.text_style().line_height_in_pixels(window.rem_size());

    // Measure the wrapped rows once.
    let Some(layout) = shape(text, lit, bounds.size.width, window) else {
        return;
    };
    let row_widths = row_widths(&layout);
    let total: f32 = row_widths.iter().sum();

    for (from, to, strength) in bands(total, progress) {
        for span in spans(&row_widths, from, to) {
            // The bright copy is drawn over the dim one, so pick its alpha such
            // that the two together come out at the wanted brightness.
            let opacity = fade.row_opacity(bounds.top(), line_height, span.row);
            let dim = unlit.a * opacity;
            let target = (unlit.a + (lit.a - unlit.a) * strength) * opacity;
            let alpha = ((target - dim) / (1. - dim).max(1e-3)).clamp(0., 1.);
            if alpha <= 0. {
                continue;
            }
            // Reuse the line measured above when the alpha matches (the common
            // case for the solid band once the line is fully highlighted).
            let shaped;
            let line = if (alpha - lit.a).abs() < 1e-3 {
                &layout
            } else {
                let Some(l) = shape(text, Hsla { a: alpha, ..lit }, bounds.size.width, window)
                else {
                    continue;
                };
                shaped = l;
                &shaped
            };
            let clip = Bounds::new(
                point(
                    bounds.origin.x + px(span.x0),
                    bounds.origin.y + line_height * span.row as f32,
                ),
                size(px(span.x1 - span.x0), line_height),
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
}

/// Width of each wrapped row of a shaped line, in pixels.
fn row_widths(line: &WrappedLine) -> Vec<f32> {
    let layout = &line.unwrapped_layout;
    // Each wrap boundary is the glyph that starts the next row.
    let ends = line
        .wrap_boundaries
        .iter()
        .map(|b| layout.runs[b.run_ix].glyphs[b.glyph_ix].index)
        .chain([line.len()]);
    let mut start = 0;
    ends.map(|end| {
        let width = layout.x_for_index(end) - layout.x_for_index(start);
        start = end;
        f32::from(width).max(0.)
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACE: f32 = 0.075;

    fn secs(s: f32) -> Duration {
        Duration::from_secs_f32(s)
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
    fn spans_follow_wrapped_rows() {
        let rows = [100., 80., 50.];
        assert_eq!(
            spans(&rows, 0., 60.),
            vec![Span {
                row: 0,
                x0: 0.,
                x1: 60.
            }]
        );
        // Crossing from the first row onto the second.
        assert_eq!(
            spans(&rows, 90., 120.),
            vec![
                Span {
                    row: 0,
                    x0: 90.,
                    x1: 100.
                },
                Span {
                    row: 1,
                    x0: 0.,
                    x1: 20.
                }
            ]
        );
        // Everything.
        assert_eq!(spans(&rows, 0., 1000.).len(), 3);
        // Before the start or past the end: nothing.
        assert!(spans(&rows, -50., 0.).is_empty());
        assert!(spans(&rows, 230., 300.).is_empty());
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
