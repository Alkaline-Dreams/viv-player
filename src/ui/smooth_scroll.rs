//! Smooth mouse-wheel scrolling for GPUI scroll containers.
//!
//! GPUI moves a scroll container by a whole step per wheel notch. Our own
//! `on_scroll` listener runs just after GPUI's (same element, bubble phase,
//! registered earlier so called later), so it can see where GPUI put the
//! view, put it back, and glide there instead. Further notches mid-glide
//! push the destination further, keeping the motion's momentum.
//!
//! Touchpads and other precise devices already send small, smooth deltas;
//! those pass straight through untouched.

use std::time::Instant;

use gpui::{ScrollHandle, point, px};

/// Spring stiffness for wheel scrolling (rad/s): settles in about 0.25s.
const WHEEL_OMEGA: f32 = 20.0;

/// One step of a critically damped spring pulling `pos` toward `target`:
/// it starts gently, never overshoots, and keeps its velocity when the
/// target moves. Integrated in small substeps for stability.
pub fn spring_step(pos: &mut f32, vel: &mut f32, target: f32, omega: f32, dt: f32) {
    let mut remaining = dt;
    while remaining > 0. {
        let h = remaining.min(1. / 240.);
        let accel = -2. * omega * *vel - omega * omega * (*pos - target);
        *vel += accel * h;
        *pos += *vel * h;
        remaining -= h;
    }
}

/// Close enough to call the motion finished.
pub fn settled(pos: f32, vel: f32, target: f32) -> bool {
    (pos - target).abs() < 0.25 && vel.abs() < 4.
}

/// Smooth wheel scrolling for one scroll container, up and down or, made with
/// [`SmoothScroll::across`], side to side.
pub struct SmoothScroll {
    pub handle: ScrollHandle,
    sideways: bool,
    /// Scroll distance currently shown (positive = scrolled down or right).
    shown: f32,
    velocity: f32,
    target: Option<f32>,
    last_frame: Option<Instant>,
}

impl SmoothScroll {
    pub fn new(handle: ScrollHandle) -> Self {
        Self {
            handle,
            sideways: false,
            shown: 0.,
            velocity: 0.,
            target: None,
            last_frame: None,
        }
    }

    /// For a container that scrolls side to side.
    pub fn across(handle: ScrollHandle) -> Self {
        Self {
            sideways: true,
            ..Self::new(handle)
        }
    }

    fn along(&self, at: gpui::Point<gpui::Pixels>) -> f32 {
        f32::from(if self.sideways { at.x } else { at.y })
    }

    fn actual(&self) -> f32 {
        -self.along(self.handle.offset())
    }

    fn show(&self, to: f32) {
        let at = self.handle.offset();
        self.handle.set_offset(if self.sideways {
            point(px(-to), at.y)
        } else {
            point(at.x, px(-to))
        });
    }

    /// Scroll just enough to have all from `top` to `bottom` in view, where it
    /// was last drawn in the window.
    pub fn bring_into_view(&mut self, top: f32, bottom: f32) {
        let view = self.handle.bounds();
        let (view_top, view_bottom) = (f32::from(view.top()), f32::from(view.bottom()));
        let by = if top < view_top {
            view_top - top
        } else if bottom > view_bottom {
            view_bottom - bottom
        } else {
            return;
        };
        let at = self.handle.offset();
        let y = (f32::from(at.y) + by).clamp(-f32::from(self.handle.max_offset().y), 0.);
        self.handle.set_offset(point(at.x, px(y)));
        self.sync();
    }

    /// Adopt the container's current offset and drop any wheel glide in
    /// progress. Call after programmatic scrolling (e.g. lyrics follow or
    /// drag auto-scroll) so wheel smoothing never overwrites it.
    pub fn sync(&mut self) {
        self.shown = self.actual();
        self.velocity = 0.;
        self.target = None;
        self.last_frame = None;
    }

    /// Call from the container's `on_scroll` listener, after GPUI has
    /// applied the event. Returns true if an animation was started.
    pub fn on_scroll(&mut self, precise: bool) -> bool {
        let actual = self.actual();
        if precise {
            // Already smooth: take it as is and drop any glide in progress.
            self.shown = actual;
            self.velocity = 0.;
            self.target = None;
            return false;
        }
        let step = actual - self.shown;
        let max = self.along(self.handle.max_offset()).max(0.);
        let target = (self.target.unwrap_or(self.shown) + step).clamp(0., max);
        self.target = Some(target);
        // Undo GPUI's jump; `step` animates the rest of the way.
        self.show(self.shown);
        true
    }

    /// Advance one frame. Returns true while still gliding.
    pub fn step(&mut self) -> bool {
        let actual = self.actual();
        if (actual - self.shown).abs() > 0.5 {
            // Moved by something else (drag auto-scroll, layout clamping, a
            // touchpad): follow it rather than fight it.
            self.shown = actual;
            self.velocity = 0.;
            self.target = None;
        }
        let Some(target) = self.target else {
            self.last_frame = None;
            return false;
        };

        let now = Instant::now();
        let dt = self
            .last_frame
            .map_or(1. / 60., |t| now.duration_since(t).as_secs_f32().min(0.05));
        self.last_frame = Some(now);

        spring_step(&mut self.shown, &mut self.velocity, target, WHEEL_OMEGA, dt);
        let done = settled(self.shown, self.velocity, target);
        if done {
            self.shown = target;
            self.velocity = 0.;
            self.target = None;
            self.last_frame = None;
        }
        self.show(self.shown);
        !done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run the spring at 60fps until it settles; return the frames taken
    /// and the furthest it got.
    fn run(from: f32, target: f32, omega: f32) -> (usize, f32) {
        let (mut pos, mut vel) = (from, 0.);
        let mut furthest = from;
        for frame in 1..1000 {
            spring_step(&mut pos, &mut vel, target, omega, 1. / 60.);
            furthest = if target > from {
                furthest.max(pos)
            } else {
                furthest.min(pos)
            };
            if settled(pos, vel, target) {
                return (frame, furthest);
            }
        }
        panic!("spring never settled");
    }

    #[test]
    fn wheel_spring_settles_quickly_without_overshoot() {
        let (frames, furthest) = run(0., 120., WHEEL_OMEGA);
        assert!(frames < 30, "took {frames} frames");
        assert!(furthest <= 120. + 0.25, "overshot to {furthest}");
        let (_, furthest) = run(500., 380., WHEEL_OMEGA);
        assert!(furthest >= 380. - 0.25, "overshot to {furthest}");
    }

    #[test]
    fn spring_keeps_momentum_when_target_moves() {
        let (mut pos, mut vel) = (0., 0.);
        for _ in 0..5 {
            spring_step(&mut pos, &mut vel, 100., WHEEL_OMEGA, 1. / 60.);
        }
        let moving = vel;
        assert!(moving > 0.);
        // A second notch mid-glide: still heading the same way, no stall.
        spring_step(&mut pos, &mut vel, 200., WHEEL_OMEGA, 1. / 60.);
        assert!(vel > moving * 0.5);
    }

    #[test]
    fn spring_is_frame_rate_independent() {
        let (mut a, mut va) = (0., 0.);
        let (mut b, mut vb) = (0., 0.);
        for _ in 0..30 {
            spring_step(&mut a, &mut va, 100., WHEEL_OMEGA, 1. / 60.);
        }
        for _ in 0..72 {
            spring_step(&mut b, &mut vb, 100., WHEEL_OMEGA, 1. / 144.);
        }
        assert!((a - b).abs() < 1., "60fps {a} vs 144fps {b}");
    }
}
