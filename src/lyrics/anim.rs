//! Animation state for the synced lyrics view.
//!
//! Everything is integrated per frame rather than played as fixed-length
//! tweens, so a line change (or a seek) in the middle of a transition just
//! changes the target and the motion carries on smoothly:
//!
//! * each line's highlight eases exponentially toward 1 (current) or 0;
//! * the scroll position follows a critically damped spring, which starts
//!   gently, never overshoots and keeps its velocity when retargeted.

use std::time::Instant;

use gpui::{Bounds, Pixels, ScrollHandle, point, px};

/// How quickly highlights cross-fade (per second; ~95% after 330ms).
const FADE_RATE: f32 = 9.0;
/// Spring stiffness for scrolling (rad/s; settles in roughly 0.5s).
const SCROLL_OMEGA: f32 = 9.5;
/// Where the current line sits, as a fraction of the view height.
pub const ANCHOR: f32 = 0.4;

/// Opacity of a line spanning `top..bottom` in a view `view_h` tall (both
/// measured from the view's top edge). It drops to 0 over `fade` pixels, slowly
/// at first, so a line is invisible by the time the view's edge would cut
/// through it and the one before it is only a little see-through.
pub fn edge_opacity(top: f32, bottom: f32, view_h: f32, fade: f32) -> f32 {
    // A line too tall to clear both edges would never be readable: give it
    // only the room it has, down to no fade at all.
    let fade = fade.min((view_h - (bottom - top)) / 2.);
    if fade <= 0. {
        return 1.;
    }
    let t = (top.min(view_h - bottom) / fade).clamp(0., 1.);
    t * (2. - t)
}

pub struct LyricsAnim {
    pub scroll: ScrollHandle,
    /// The highlighted line.
    current: Option<usize>,
    /// Per-line highlight amount, 0..=1.
    emphasis: Vec<f32>,
    /// Animated scroll distance from the top (positive = scrolled down).
    scroll_y: f32,
    scroll_velocity: f32,
    scroll_target: Option<f32>,
    /// The line the scroll target was computed for.
    target_line: Option<usize>,
    /// Viewport height last laid out with anchor padding; changes wait one
    /// frame so `bounds_for_item` reflects the new padding before snapping.
    padded_view_h: f32,
    /// Jump instead of animating on the next frame (view opened, new track).
    snap: bool,
    last_frame: Option<Instant>,
    /// Something changed that the next frame has to act on.
    changed: bool,
}

impl LyricsAnim {
    /// How visible line `ix` is at the current scroll position, given the
    /// fade at the top and bottom of what's seen of the view.
    pub fn line_opacity(&self, ix: usize, view: Bounds<Pixels>, fade: f32) -> f32 {
        let Some(line) = self.scroll.bounds_for_item(ix) else {
            return 1.; // not laid out yet
        };
        let top = f32::from(line.top() - view.top() + self.scroll.offset().y);
        let height = f32::from(line.size.height);
        edge_opacity(top, top + height, f32::from(view.size.height), fade)
    }
    pub fn new() -> Self {
        Self {
            scroll: ScrollHandle::new(),
            current: None,
            emphasis: Vec::new(),
            scroll_y: 0.,
            scroll_velocity: 0.,
            scroll_target: None,
            target_line: None,
            padded_view_h: 0.,
            snap: true,
            last_frame: None,
            changed: true,
        }
    }

    /// Forget everything; used when the track changes.
    pub fn reset(&mut self) {
        let scroll = self.scroll.clone();
        *self = Self::new();
        self.scroll = scroll;
        self.scroll.set_offset(point(px(0.), px(0.)));
    }

    /// Show the current state immediately on the next frame, without
    /// animating (e.g. when the lyrics view is opened).
    pub fn snap_next_frame(&mut self) {
        self.snap = true;
        self.changed = true;
        self.target_line = None;
        self.padded_view_h = 0.;
    }

    /// Re-anchor the current line after a layout change (e.g. text size).
    pub fn invalidate_layout(&mut self) {
        self.changed = true;
        self.target_line = None;
    }

    /// Stop the follow-scroll (the user is scrolling by hand). It resumes
    /// from wherever the view is when the next line starts.
    pub fn release_scroll(&mut self) {
        self.scroll_target = None;
        self.scroll_velocity = 0.;
    }

    /// Whether the lines are where they belong. Just after opening they have to
    /// be laid out once first, to know how far to scroll.
    pub fn placed(&self) -> bool {
        self.padded_view_h > 0. && !(self.snap && self.current.is_some())
    }

    pub fn current(&self) -> Option<usize> {
        self.current
    }

    /// The topmost line that can be seen.
    pub fn first_in_view(&self) -> usize {
        let top = self.scroll.bounds().top() - self.scroll.offset().y;
        (0..)
            .map_while(|ix| self.scroll.bounds_for_item(ix))
            .position(|line| line.bottom() > top)
            .unwrap_or(0)
    }

    /// Set the highlighted line. Returns true if it changed.
    pub fn set_line(&mut self, line: Option<usize>, line_count: usize) -> bool {
        self.emphasis.resize(line_count, 0.);
        let changed = line != self.current;
        self.current = line;
        self.changed |= changed;
        changed
    }

    /// Whether the lines are on their way somewhere, so every frame counts.
    pub fn moving(&self) -> bool {
        self.changed || self.last_frame.is_some()
    }

    pub fn emphasis(&self, ix: usize) -> f32 {
        self.emphasis.get(ix).copied().unwrap_or(0.)
    }

    /// Advance one frame.
    pub fn step(&mut self) -> bool {
        self.changed = false;
        let now = Instant::now();
        // After an idle period, start from a nominal 60fps frame.
        let dt = self
            .last_frame
            .map(|t| (now - t).as_secs_f32())
            .unwrap_or(1. / 60.)
            .min(0.1);
        let snap = self.snap;
        let mut busy = false;
        let mut scrolled = false;

        // ---- highlight cross-fade ----
        let k = if snap {
            1.
        } else {
            1. - (-FADE_RATE * dt).exp()
        };
        for (i, e) in self.emphasis.iter_mut().enumerate() {
            let target = if self.current == Some(i) { 1. } else { 0. };
            *e += (target - *e) * k;
            if (target - *e).abs() < 0.003 {
                *e = target;
            } else {
                busy = true;
            }
        }

        // ---- retarget the scroll when the line or viewport changes ----
        let view_h = f32::from(self.scroll.bounds().size.height);
        let padding_pending = view_h > 0. && (view_h - self.padded_view_h).abs() > 0.5;
        if padding_pending {
            // `render_lyrics` is about to apply the new anchor padding for
            // `view_h`; wait one frame so item bounds include that padding.
            self.padded_view_h = view_h;
            self.target_line = None;
            self.scroll_target = None;
            if self.current.is_some() {
                busy = true;
            }
        } else if let Some(line) = self.current
            && self.target_line != Some(line)
            && let Some(target) = self.target_for(line)
        {
            if self.scroll_target.is_none() {
                // Start from wherever the view actually is, in case the
                // user scrolled by hand since the last animation.
                self.scroll_y = -f32::from(self.scroll.offset().y);
                self.scroll_velocity = 0.;
            }
            self.target_line = Some(line);
            self.scroll_target = Some(target);
            // The jump has somewhere to go now, so it can be used up.
            self.snap = false;
        } else if snap && self.current.is_some() && self.target_line.is_none() {
            // No layout yet: keep the snap pending and ask for another frame.
            busy = true;
        }

        // ---- critically damped spring toward the target ----
        if self.current.is_none() {
            // Nothing to show yet (before the first line): don't hold a snap.
            self.snap = false;
        }
        if let Some(target) = self.scroll_target {
            if snap {
                self.scroll_y = target;
                self.scroll_velocity = 0.;
            } else {
                // Small fixed substeps keep the integration stable.
                let mut remaining = dt;
                while remaining > 0. {
                    let h = remaining.min(1. / 240.);
                    let accel = -2. * SCROLL_OMEGA * self.scroll_velocity
                        - SCROLL_OMEGA * SCROLL_OMEGA * (self.scroll_y - target);
                    self.scroll_velocity += accel * h;
                    self.scroll_y += self.scroll_velocity * h;
                    remaining -= h;
                }
            }
            if (self.scroll_y - target).abs() < 0.25 && self.scroll_velocity.abs() < 4. {
                self.scroll_y = target;
                self.scroll_velocity = 0.;
                self.scroll_target = None;
            } else {
                busy = true;
            }
            self.scroll.set_offset(point(px(0.), px(-self.scroll_y)));
            scrolled = true;
        }

        self.last_frame = busy.then_some(now);
        scrolled
    }

    /// Scroll distance that puts `line` at the anchor, from the previous
    /// frame's layout (None until the view has been laid out once).
    fn target_for(&self, line: usize) -> Option<f32> {
        let viewport = self.scroll.bounds();
        let item = self.scroll.bounds_for_item(line)?;
        let view_h = f32::from(viewport.size.height);
        if view_h <= 0. {
            return None;
        }
        // Child bounds are unscrolled layout positions.
        let item_center = f32::from(item.top() - viewport.top()) + f32::from(item.size.height) / 2.;
        let max = f32::from(self.scroll.max_offset().y).max(0.);
        Some((item_center - view_h * ANCHOR).clamp(0., max))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_fade_out_before_the_edge_cuts_them() {
        let at = |top: f32| edge_opacity(top, top + 40., 600., 56.);
        // Clear of both edges: untouched.
        assert_eq!(at(56.), 1.);
        assert_eq!(at(300.), 1.);
        assert_eq!(at(600. - 40. - 56.), 1.);
        // Touching or past an edge: gone.
        assert_eq!(at(0.), 0.);
        assert_eq!(at(-20.), 0.);
        assert_eq!(at(560.), 0.);
        assert_eq!(at(700.), 0.);
        // In between it falls steadily, the same at both ends.
        assert!(at(14.) < at(28.) && at(28.) < at(42.));
        assert!((at(28.) - at(600. - 40. - 28.)).abs() < 1e-6);
    }

    #[test]
    fn a_new_line_moves_until_its_faded_in() {
        let mut anim = LyricsAnim::new();
        anim.step();
        assert!(!anim.moving());
        anim.set_line(Some(1), 3);
        assert!(anim.moving());
        anim.snap = false;
        anim.step();
        assert!(anim.moving() && anim.emphasis(1) < 1.);
        for _ in 0..200 {
            anim.last_frame = anim
                .last_frame
                .map(|t| t - std::time::Duration::from_millis(16));
            anim.step();
        }
        assert!(!anim.moving() && anim.emphasis(1) == 1.);
    }

    #[test]
    fn a_line_taller_than_the_view_stays_visible() {
        assert_eq!(edge_opacity(-100., 900., 600., 56.), 1.);
    }
}
