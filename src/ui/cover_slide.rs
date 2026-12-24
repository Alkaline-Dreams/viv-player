//! The playing song's cover on its way from the player bar to its large place in
//! the sidebar, or back. The sidebar's buttons slide along above it.

use std::time::{Duration, Instant};

use gpui::{Context, Div, ObjectFit, Window, div, prelude::*, px, rgb};

use crate::{
    app::MusicPlayer,
    theme::{BASE_REM, CORNER, DIM, TRACK_BG, lerp, ui_scale, with_alpha},
    ui::{
        cover_shadow::{Spot, shadow_at},
        decoded_images,
        icons::{Icon, icon},
    },
};

const TIME: Duration = Duration::from_millis(320);

/// How far along it is `since` it began, from 0 to 1: quick at first, then
/// settling. `None` once it's there.
fn progress(since: Duration) -> Option<f32> {
    let t = since.as_secs_f32() / TIME.as_secs_f32();
    (t < 1.).then(|| 1. - (1. - t).powi(4))
}

/// Something in the window's rem size, in pixels.
fn rem(amount: f32) -> f32 {
    amount * BASE_REM * ui_scale()
}

/// Where the cover is, as seen from the top left of the player bar, under its line.
struct Place {
    left: f32,
    top: f32,
    side: f32,
}

/// `large` is how much of the way to its large place it is. The player bar is
/// `bar_height` tall without its line.
fn place(large: f32, small_side: f32, large_side: f32, bar_height: f32) -> Place {
    // The line, and the padding of the sidebar.
    let up = 1. + rem(0.75);
    Place {
        left: lerp(rem(1.), rem(0.75), large),
        // The small one is in the middle of the bar.
        top: lerp((bar_height - small_side) / 2., -up - large_side, large),
        side: lerp(small_side, large_side, large),
    }
}

impl MusicPlayer {
    /// Make the playing song's cover large or small, by moving it there.
    pub(crate) fn set_large_cover(&mut self, large: bool, cx: &mut Context<Self>) {
        self.settings.large_cover = large;
        self.cover_slide = Some(Instant::now());
        cx.notify();
    }

    /// Stop when it's there, or when the cover has no business in the sidebar
    /// anymore.
    pub(crate) fn step_cover_slide(&mut self, window: &Window) {
        let Some(since) = self.cover_slide else {
            return;
        };
        let possible =
            self.large_cover_possible() && !self.full_view.open && !self.page_shows_cover();
        if possible && progress(since.elapsed()).is_some() {
            window.request_animation_frame();
        } else {
            self.cover_slide = None;
        }
    }

    /// How large the cover is while it's moving, from 0 in the player bar to 1
    /// in the sidebar.
    pub(crate) fn cover_sliding(&self) -> Option<f32> {
        let done = progress(self.cover_slide?.elapsed()).unwrap_or(1.);
        Some(if self.settings.large_cover {
            done
        } else {
            1. - done
        })
    }

    /// What's below the sidebar's buttons, as a margin that also takes up the
    /// sidebar's padding: nothing, up to the cover with the room around it.
    pub(super) fn cover_room(&self, large: f32) -> f32 {
        // The line under the buttons starts out behind the player bar's.
        lerp(rem(-0.75) - 1., rem(0.75) + self.large_cover_side(), large)
    }

    /// The room the small cover takes up beside the song's name, which closes as
    /// the cover leaves.
    pub(super) fn cover_gap(large: f32, small_side: f32) -> Div {
        let gap = rem(0.75);
        div()
            .flex_none()
            .w(px((small_side + gap) * (1. - large)))
            .mr(px(-gap))
    }

    fn sliding_place(&self, large: f32, small_side: f32) -> Place {
        let bar_height = f32::from(self.player_bar_bounds.get().size.height);
        place(large, small_side, self.large_cover_side(), bar_height)
    }

    /// Only the shadow of the moving cover. It still needs to be put at its height.
    fn sliding_shadow(&self, at: &Place) -> Div {
        div()
            .absolute()
            .left(px(at.left))
            .size(px(at.side))
            .child(shadow_at(
                self.shadow_cover().as_ref(),
                Spot::square(at.side),
                at.side,
                false,
            ))
    }

    /// The moving cover's shadow on the sidebar, for the sidebar. The player bar
    /// goes over it, as it does over that of the large cover.
    pub(super) fn sliding_shadow_behind_bar(&self, large: f32, small_side: f32) -> Div {
        let at = self.sliding_place(large, small_side);
        // The sidebar ends where the player bar's line is.
        self.sliding_shadow(&at).bottom(px(-1. - at.top - at.side))
    }

    /// The moving cover's shadow on the player bar, which is gone by the time
    /// the cover is in the sidebar.
    pub(super) fn sliding_shadow_on_bar(&self, large: f32, small_side: f32) -> Div {
        let at = self.sliding_place(large, small_side);
        div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .child(self.sliding_shadow(&at).top(px(at.top)).opacity(1. - large))
    }

    /// The moving cover, for the player bar. It goes over the song's name and
    /// the sidebar.
    pub(super) fn render_sliding_cover(&self, large: f32, small_side: f32) -> Div {
        let large_side = self.large_cover_side();
        let at = self.sliding_place(large, small_side);
        let fill = |image: gpui::Img| {
            image
                .size_full()
                .rounded(px(CORNER))
                .object_fit(ObjectFit::Cover)
        };
        let layer = || div().absolute().inset_0();
        let cover = div()
            .absolute()
            .left(px(at.left))
            .top(px(at.top))
            .size(px(at.side))
            .rounded(px(CORNER))
            .overflow_hidden()
            // Not for what's under it.
            .occlude();
        let small = self.small_cover();
        if small.is_none() && self.tints.cover.is_none() {
            cover
                .bg(with_alpha(0x000000, 0.25))
                .child(layer().bg(rgb(TRACK_BG)).opacity(1. - large))
                .child(layer().flex().items_center().justify_center().child(icon(
                    Icon::Music,
                    (at.side * 0.28).round(),
                    DIM,
                )))
        } else {
            // The small one is sharp at first and there right away. The large one
            // takes over once it's being stretched.
            let stretched = ((at.side / small_side - 1.) / 0.8).clamp(0., 1.);
            cover
                .children(
                    small.map(|image| {
                        layer().child(fill(decoded_images::art_at(image, small_side)))
                    }),
                )
                .children(self.tints.cover.clone().map(|image| {
                    layer()
                        .opacity(stretched)
                        .child(fill(decoded_images::large_art_at(image, large_side, false)))
                }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_slows_down_until_it_is_there() {
        assert_eq!(progress(Duration::ZERO), Some(0.));
        let quarter = progress(TIME / 4).unwrap();
        let half = progress(TIME / 2).unwrap();
        assert!(quarter > 0.5 && half > quarter && half < 1.);
        assert!(half - quarter < quarter);
        assert_eq!(progress(TIME), None);
    }

    #[test]
    fn it_goes_from_the_player_bar_to_just_above_it() {
        let start = place(0., 64., 300., 98.);
        assert_eq!((start.top, start.side), (17., 64.));
        let there = place(1., 64., 300., 98.);
        assert_eq!(there.side, 300.);
        // It has the sidebar's padding on the left and below, down to the line.
        assert_eq!(there.left, rem(0.75));
        assert!((there.top + there.side - (-1. - rem(0.75))).abs() < 0.01);
    }
}
