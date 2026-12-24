//! The window, in layers that are drawn again apart from each other: the
//! lyrics' moving background at the bottom, then the player, then the lyric
//! being sung, the bars beside the playing song, and messages. The player is
//! the costly one to draw, so it's reused as it was last drawn until it
//! changes; the others move without it.

use gpui::{Context, Entity, StyleRefinement, WeakEntity, Window, div, prelude::*, relative, rgb};

use crate::{
    app::MusicPlayer,
    theme::BG,
    ui::{lyrics_wipe::WipeLayer, notices::NoticeLayer, playing_bars::PlayingBars},
};

/// Draws the lyrics' background where the player leaves room for it.
pub(crate) struct BackdropLayer {
    player: WeakEntity<MusicPlayer>,
}

impl Render for BackdropLayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.player
            .update(cx, |player, _| {
                player.step_backdrop(window);
                if player.lyrics_on_screen() {
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(player.backdrop_opacity())
                        .child(player.lyrics_bg.render())
                        .into_any_element()
                } else {
                    player.lyrics_bg.render_idle()
                }
            })
            .unwrap_or_else(|_| div().into_any_element())
    }
}

/// The window's view.
pub(crate) struct Shell {
    backdrop: Entity<BackdropLayer>,
    player: Entity<MusicPlayer>,
    wipe: Entity<WipeLayer>,
    bars: Entity<PlayingBars>,
    notices: Entity<NoticeLayer>,
}

impl Shell {
    pub(crate) fn new(
        player: Entity<MusicPlayer>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let backdrop = cx.new(|_| BackdropLayer {
            player: player.downgrade(),
        });
        let line = player.read(cx).wiped_line.clone();
        let wipe = cx.new(|_| WipeLayer::new(player.downgrade(), line));
        let spot = player.update(cx, |player, _| {
            player.backdrop_layer = Some(backdrop.downgrade());
            player.wipe_layer = Some(wipe.downgrade());
            player.playing_bars.clone()
        });
        let bars = cx.new(|cx| PlayingBars::new(spot, window, cx));
        let notices = cx.new(|cx| NoticeLayer::new(&player, cx));
        Self {
            backdrop,
            player,
            wipe,
            bars,
            notices,
        }
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut fill_window = StyleRefinement::default();
        fill_window.size.width = Some(relative(1.).into());
        fill_window.size.height = Some(relative(1.).into());
        div()
            .relative()
            .size_full()
            .bg(rgb(BG))
            .child(self.backdrop.clone())
            .child(self.player.clone().cached(fill_window))
            .child(self.wipe.clone())
            .child(self.bars.clone())
            .child(self.notices.clone())
    }
}
