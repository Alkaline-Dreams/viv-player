//! The bars that move beside the playing song. They're drawn over the rest of
//! the window, in a view of their own, so that moving them redraws nothing
//! else: the rest of the window is reused as it was last drawn. See
//! [`super::layers`].

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    Bounds, ContentMask, Context, Pixels, Window, canvas, fill, point, prelude::*, px, size,
};

use crate::{
    theme::{lerp, with_alpha},
    ui::widgets::eq_bar_level,
};

/// How often the bars move.
const FRAME: Duration = Duration::from_millis(33);
/// How often to look for them while there are none on screen.
const LOOK: Duration = Duration::from_millis(200);
/// The tallest and shortest a bar gets, how wide they are and how far apart.
pub(crate) const BAR_MAX_H: f32 = 10.5;
const BAR_MIN_H: f32 = 2.5;
const BAR_W: f32 = 3.;
const BAR_GAP: f32 = 3.;
/// Three bars side by side.
pub(crate) const BARS_W: f32 = BAR_W * 3. + BAR_GAP * 2.;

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

pub(crate) type SharedSpot = Rc<RefCell<BarsSpot>>;

/// Draws the bars, and moves them while there are some.
pub(crate) struct PlayingBars {
    spot: SharedSpot,
    started: Instant,
    /// Last time `render` actually ran; lets the timer slow down when minimized.
    last_render: Instant,
}

impl PlayingBars {
    pub(crate) fn new(spot: SharedSpot, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                let active = this
                    .update(cx, |this, cx| {
                        let shown = this.spot.borrow().marker.is_some();
                        if shown {
                            cx.notify();
                        }
                        shown && this.last_render.elapsed() < Duration::from_millis(250)
                    })
                    .is_ok_and(|active| active);
                if this.upgrade().is_none() {
                    break;
                }
                let wait = if active { FRAME } else { LOOK };
                cx.background_executor().timer(wait).await;
            }
        })
        .detach();
        let now = Instant::now();
        Self {
            spot,
            started: now,
            last_render: now,
        }
    }
}

impl Render for PlayingBars {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.last_render = Instant::now();
        let spot = self.spot.clone();
        let t = self.started.elapsed().as_secs_f32();
        canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                let spot = *spot.borrow();
                let (Some(marker), Some(visible)) = (spot.marker, spot.visible) else {
                    return;
                };
                if spot
                    .row
                    .is_some_and(|row| row.intersect(&visible).contains(&window.mouse_position()))
                {
                    return;
                }
                let color = with_alpha(spot.color, 0.85);
                let left = marker.center().x - px(BARS_W / 2.);
                window.with_content_mask(Some(ContentMask { bounds: visible }), |window| {
                    for i in 0..6 {
                        let h = lerp(BAR_MIN_H, BAR_MAX_H, eq_bar_level(t, i));
                        // The first three grow up from above the icon, the
                        // others down from below it.
                        let top = if i < 3 {
                            marker.top() + px(BAR_MAX_H - h)
                        } else {
                            marker.bottom() - px(BAR_MAX_H)
                        };
                        let x = left + px((BAR_W + BAR_GAP) * (i % 3) as f32);
                        let bar = Bounds::new(point(x, top), size(px(BAR_W), px(h)));
                        window.paint_quad(fill(bar, color).corner_radii(px(BAR_W / 2.)));
                    }
                });
            },
        )
        .absolute()
        .inset_0()
        .size_full()
    }
}
