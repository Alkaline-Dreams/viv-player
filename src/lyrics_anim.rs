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

use gpui::{ScrollHandle, point, px};

/// How quickly highlights cross-fade (per second; ~95% after 330ms).
const FADE_RATE: f32 = 9.0;
/// Spring stiffness for scrolling (rad/s; settles in roughly 0.5s).
const SCROLL_OMEGA: f32 = 9.5;
/// Where the current line sits, as a fraction of the view height.
pub const ANCHOR: f32 = 0.4;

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
    /// Jump instead of animating on the next frame (view opened, new track).
    snap: bool,
    last_frame: Option<Instant>,
}

impl LyricsAnim {
    pub fn new() -> Self {
        Self {
            scroll: ScrollHandle::new(),
            current: None,
            emphasis: Vec::new(),
            scroll_y: 0.,
            scroll_velocity: 0.,
            scroll_target: None,
            target_line: None,
            snap: true,
            last_frame: None,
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
        self.target_line = None;
    }

    /// Stop the follow-scroll (the user is scrolling by hand). It resumes
    /// from wherever the view is when the next line starts.
    pub fn release_scroll(&mut self) {
        self.scroll_target = None;
        self.scroll_velocity = 0.;
    }

    pub fn current(&self) -> Option<usize> {
        self.current
    }

    /// Set the highlighted line. Returns true if it changed.
    pub fn set_line(&mut self, line: Option<usize>, line_count: usize) -> bool {
        self.emphasis.resize(line_count, 0.);
        let changed = line != self.current;
        self.current = line;
        changed
    }

    pub fn emphasis(&self, ix: usize) -> f32 {
        self.emphasis.get(ix).copied().unwrap_or(0.)
    }

    /// Advance one frame. Returns true while anything is still moving, in
    /// which case the caller should request another animation frame.
    pub fn step(&mut self) -> bool {
        let now = Instant::now();
        // After an idle period, start from a nominal 60fps frame.
        let dt = self
            .last_frame
            .map(|t| (now - t).as_secs_f32())
            .unwrap_or(1. / 60.)
            .min(0.1);
        let snap = self.snap;
        let mut busy = false;

        // ---- highlight cross-fade ----
        let k = if snap { 1. } else { 1. - (-FADE_RATE * dt).exp() };
        for (i, e) in self.emphasis.iter_mut().enumerate() {
            let target = if self.current == Some(i) { 1. } else { 0. };
            *e += (target - *e) * k;
            if (target - *e).abs() < 0.003 {
                *e = target;
            } else {
                busy = true;
            }
        }

        // ---- retarget the scroll when the line changes ----
        if let Some(line) = self.current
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
        }

        self.last_frame = busy.then_some(now);
        busy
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
        let item_center =
            f32::from(item.top() - viewport.top()) + f32::from(item.size.height) / 2.;
        Some((item_center - view_h * ANCHOR).max(0.))
    }
}
