//! Messages that pop up at the top of the window. They go away by themselves,
//! or with a click.

use std::time::{Duration, Instant};

use gpui::{
    Context, Div, Entity, MouseButton, Stateful, Task, Window, deferred, div, prelude::*, px, rgb,
};

use crate::{
    app::{MusicPlayer, notices::Notice},
    settings::palette,
    theme::{CORNER, ERROR, PANEL, TEXT, TRACK_BG, scaled},
    ui::icons::{Icon, icon},
};

/// How long one takes to come and go.
const FADE: Duration = Duration::from_millis(160);
/// How long one stays at least once the pointer leaves it.
const AFTER_HOVER: Duration = Duration::from_millis(1500);
/// The most there are at once.
const MOST: usize = 3;

/// Enough time to notice and read it.
fn reading_time(text: &str) -> Duration {
    let characters = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
    (Duration::from_secs(3) + Duration::from_millis(60).saturating_mul(characters))
        .min(Duration::from_secs(12))
}

struct Shown {
    id: usize,
    notice: Notice,
    since: Instant,
    /// When it starts to go away, unless the pointer is on it.
    until: Instant,
    hovered: bool,
}

impl Shown {
    fn leaving(&self, now: Instant) -> bool {
        !self.hovered && now >= self.until
    }

    fn gone(&self, now: Instant) -> bool {
        self.leaving(now) && now >= self.until + FADE
    }

    /// From 0 to 1.
    fn visibility(&self, now: Instant) -> f32 {
        let part = |since: Instant| {
            (now.saturating_duration_since(since).as_secs_f32() / FADE.as_secs_f32()).min(1.)
        };
        let t = if self.leaving(now) {
            1. - part(self.until)
        } else {
            part(self.since)
        };
        1. - (1. - t).powi(3)
    }

    fn moving(&self, now: Instant) -> bool {
        self.leaving(now) || now < self.since + FADE
    }
}

fn add(shown: &mut Vec<Shown>, notice: Notice, id: usize, now: Instant) {
    let until = now + reading_time(&notice.text);
    if let Some(same) = shown
        .iter_mut()
        .find(|s| s.notice == notice && !s.leaving(now))
    {
        same.until = until;
        return;
    }
    if shown.len() == MOST {
        shown.remove(0);
    }
    shown.push(Shown {
        id,
        notice,
        since: now,
        until,
        hovered: false,
    });
}

/// Drawn apart from the player, so that they can fade without it.
pub(crate) struct NoticeLayer {
    player: Entity<MusicPlayer>,
    shown: Vec<Shown>,
    next_id: usize,
    /// Draws them again once the first one has to go.
    wake: Option<(Instant, Task<()>)>,
}

impl NoticeLayer {
    pub(crate) fn new(player: &Entity<MusicPlayer>, cx: &mut Context<Self>) -> Self {
        cx.observe(player, |this, player, cx| {
            if !player.read(cx).notices.is_empty() {
                let new = player.update(cx, |player, _| player.notices.take());
                this.show(new, cx);
            }
        })
        .detach();
        let mut layer = Self {
            player: player.clone(),
            shown: Vec::new(),
            next_id: 0,
            wake: None,
        };
        // From while the player was starting.
        let waiting = player.update(cx, |player, _| player.notices.take());
        layer.show(waiting, cx);
        layer
    }

    fn show(&mut self, notices: Vec<Notice>, cx: &mut Context<Self>) {
        let now = Instant::now();
        for notice in notices {
            add(&mut self.shown, notice, self.next_id, now);
            self.next_id += 1;
        }
        cx.notify();
    }

    fn with_shown(&mut self, id: usize, cx: &mut Context<Self>, change: impl FnOnce(&mut Shown)) {
        if let Some(shown) = self.shown.iter_mut().find(|s| s.id == id) {
            change(shown);
            cx.notify();
        }
    }

    fn render_notice(&self, shown: &Shown, now: Instant, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = shown.id;
        let visibility = shown.visibility(now);
        let (glyph, color) = if shown.notice.problem {
            (Icon::Alert, ERROR)
        } else {
            (Icon::Check, palette().accent)
        };
        div()
            .id(("notice", id))
            .occlude()
            .relative()
            .top(px(-scaled(12.) * (1. - visibility)))
            .opacity(visibility)
            .max_w(px(scaled(560.)))
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(px(CORNER))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(TRACK_BG))
            .shadow_lg()
            .cursor_pointer()
            .text_sm()
            .text_color(rgb(TEXT))
            .child(icon(glyph, scaled(18.), color))
            .child(div().min_w_0().child(shown.notice.text.clone()))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                let now = Instant::now();
                this.with_shown(id, cx, |shown| {
                    if !shown.leaving(now) {
                        shown.hovered = *hovered;
                        shown.until = shown.until.max(now + AFTER_HOVER);
                    }
                });
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.with_shown(id, cx, |shown| {
                    shown.hovered = false;
                    shown.until = shown.until.min(Instant::now());
                });
            }))
    }
}

impl Render for NoticeLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        self.shown.retain(|shown| !shown.gone(now));
        let next = self
            .shown
            .iter()
            .filter(|s| !s.hovered && !s.leaving(now))
            .map(|s| s.until)
            .min();
        if self.shown.iter().any(|s| s.moving(now)) {
            window.request_animation_frame();
        }
        if self.wake.as_ref().map(|(at, _)| *at) != next {
            self.wake = next.map(|at| {
                let timer = cx.background_executor().timer(at - now);
                let task = cx.spawn(async move |this, cx| {
                    timer.await;
                    this.update(cx, |_, cx| cx.notify()).ok();
                });
                (at, task)
            });
        }

        let layer = div().absolute().top_0().left_0().w_full();
        if self.shown.is_empty() {
            return layer;
        }
        let notices: Vec<_> = self
            .shown
            .iter()
            .map(|shown| self.render_notice(shown, now, cx))
            .collect();
        let insets = window.insets().effective();
        // Level with the buttons in the top bar, if there is one.
        let top = if self.player.read(cx).full_view.open {
            12.
        } else {
            5.
        };
        // Over the dialogs too.
        layer.child(
            deferred(
                div()
                    .absolute()
                    .top(px(scaled(top)) + insets.top)
                    .left(insets.left)
                    .right(insets.right)
                    .px_4()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .children(notices),
            )
            .with_priority(4),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notice(text: &'static str) -> Notice {
        Notice {
            text: text.into(),
            problem: true,
        }
    }

    #[test]
    fn goes_away_by_itself_but_not_under_the_pointer() {
        let start = Instant::now();
        let mut shown = Vec::new();
        add(
            &mut shown,
            notice("Only M3U playlists can be imported."),
            0,
            start,
        );
        let one = &mut shown[0];
        assert_eq!(one.until - start, Duration::from_millis(5100));
        assert!(!one.gone(one.until));
        assert!(one.gone(one.until + FADE));
        one.hovered = true;
        assert!(!one.gone(one.until + FADE));
        assert_eq!(one.visibility(one.until + FADE), 1.);
    }

    #[test]
    fn says_the_same_thing_once_and_a_few_things_at_most() {
        let start = Instant::now();
        let later = start + Duration::from_secs(1);
        let mut shown = Vec::new();
        add(&mut shown, notice("One"), 0, start);
        add(&mut shown, notice("One"), 1, later);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].until, later + reading_time("One"));
        for (id, text) in [(2, "Two"), (3, "Three"), (4, "Four")] {
            add(&mut shown, notice(text), id, later);
        }
        assert_eq!(shown.iter().map(|s| s.id).collect::<Vec<_>>(), [2, 3, 4]);
    }
}
