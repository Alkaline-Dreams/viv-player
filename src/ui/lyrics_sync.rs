//! Lyrics timing for one song: a small panel on the Lyrics page, so the
//! effect shows on the lines behind it while the song plays.

use std::path::PathBuf;

use gpui::{AnyElement, Context, Div, Hsla, MouseButton, div, prelude::*, px, rgb};

use crate::{
    app::MusicPlayer,
    lyrics::{Lyrics, sync::LyricsSync},
    settings::{Settings, palette},
    theme::{CORNER, MUTED, PANEL, TEXT, TRACK_BG, scaled, with_alpha},
    ui::settings_view::{PACE_FACTOR, offset_label, pill},
};

impl MusicPlayer {
    fn lyrics_song(&self) -> Option<PathBuf> {
        Some(self.tracks.get(self.current?)?.path.clone())
    }

    /// The playing song's own lyrics settings.
    pub(crate) fn lyrics_sync(&self) -> LyricsSync {
        self.current
            .and_then(|ix| self.tracks.get(ix))
            .and_then(|t| self.library_store.lyrics_sync.get(&t.path))
            .copied()
            .unwrap_or_default()
    }

    fn change_lyrics_sync(
        &mut self,
        change: impl FnOnce(&mut LyricsSync, &Settings),
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.lyrics_song() else {
            return;
        };
        let mut sync = self.lyrics_sync();
        change(&mut sync, &self.settings);
        if sync == LyricsSync::default() {
            self.library_store.lyrics_sync.remove(&path);
        } else {
            self.library_store.lyrics_sync.insert(path, sync);
        }
        self.mark_library_dirty();
        self.update_lyric_line();
        cx.notify();
    }

    /// The button that opens the panel, shown for synced lyrics.
    pub(crate) fn render_lyrics_sync_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !matches!(self.lyrics(), Some(Lyrics::Synced(_))) {
            return None;
        }
        let changed = self.lyrics_sync() != LyricsSync::default();
        let lit = self.lyrics_sync_open || changed;
        Some(
            div()
                .id("lyrics-sync-open")
                .px_2p5()
                .py_0p5()
                .rounded(px(CORNER))
                .cursor_pointer()
                .bg(with_alpha(
                    0x000000,
                    if self.lyrics_sync_open { 0.45 } else { 0.25 },
                ))
                .hover(|s| s.bg(with_alpha(0x000000, 0.5)))
                .text_color(if lit {
                    Hsla::from(rgb(palette().hover))
                } else {
                    with_alpha(TEXT, 0.8)
                })
                .child("Sync")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.lyrics_sync_open = !this.lyrics_sync_open;
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    pub(crate) fn render_lyrics_sync_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.lyrics_sync_open || !matches!(self.lyrics(), Some(Lyrics::Synced(_))) {
            return None;
        }
        let title = self.tracks.get(self.current?)?.title.clone();
        let sync = self.lyrics_sync();
        let s = &self.settings;
        let karaoke_on = sync.karaoke(s);

        let nudge = |id: &'static str, label: &'static str, ms: i32, cx: &mut Context<Self>| {
            pill(id, label, false).on_click(
                cx.listener(move |this, _, _, cx| this.change_lyrics_sync(|l, _| l.nudge(ms), cx)),
            )
        };
        let timing = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_1()
            .child(nudge("sync-later-5", "−0.5", -500, cx))
            .child(nudge("sync-later-1", "−0.1", -100, cx))
            .child(
                div()
                    .flex_1()
                    .text_center()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(match sync.offset_ms {
                        0 => "0 s".to_string(),
                        ms => format!("{:+.1} s", ms as f32 / 1000.),
                    }),
            )
            .child(nudge("sync-earlier-1", "+0.1", 100, cx))
            .child(nudge("sync-earlier-5", "+0.5", 500, cx));
        let timing_hint = match s.lyrics_offset_ms {
            0 => "− if the lyrics are early, + if they're late.".to_string(),
            ms => format!("On top of {} in Settings.", offset_label(ms)),
        };

        let choice =
            |id: &'static str, label: &'static str, value: Option<bool>, cx: &mut Context<Self>| {
                pill(id, label, sync.karaoke == value).on_click(cx.listener(
                    move |this, _, _, cx| this.change_lyrics_sync(|l, _| l.karaoke = value, cx),
                ))
            };
        let wipe = div()
            .flex()
            .gap_1()
            .child(choice("sync-wipe-default", "Default", None, cx))
            .child(choice("sync-wipe-on", "On", Some(true), cx))
            .child(choice("sync-wipe-off", "Off", Some(false), cx));

        let speed_step =
            |id: &'static str, label: &'static str, factor: f32, cx: &mut Context<Self>| {
                pill(id, label, false)
                    .w(px(scaled(44.)))
                    .when(karaoke_on, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.change_lyrics_sync(|l, s| l.scale_pace(factor, s), cx);
                        }))
                    })
            };
        let speed = div()
            .flex()
            .items_center()
            .gap_1()
            .when(!karaoke_on, |d| d.opacity(0.4))
            .child(speed_step("sync-slower", "\u{2212}", PACE_FACTOR, cx))
            .child(
                div()
                    .flex_1()
                    .text_center()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .child(format!("{:.0} letters/s", 1. / sync.pace(s))),
            )
            .child(speed_step("sync-faster", "+", 1. / PACE_FACTOR, cx));

        let footer = div()
            .flex()
            .items_center()
            .justify_between()
            .pt_1()
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child("Only for this song"),
            )
            .when(sync != LyricsSync::default(), |d| {
                d.child(pill("sync-reset", "Reset", false).on_click(cx.listener(
                    |this, _, _, cx| this.change_lyrics_sync(|l, _| *l = LyricsSync::default(), cx),
                )))
            });

        let group = |label: &'static str| -> Div {
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(div().text_xs().text_color(rgb(MUTED)).child(label))
        };
        Some(
            div()
                .id("lyrics-sync-panel")
                .occlude()
                .absolute()
                .top(px(scaled(44.)))
                .right(px(scaled(16.)))
                .w(px(scaled(400.)))
                .p_4()
                .flex()
                .flex_col()
                .gap_3()
                .bg(rgb(PANEL))
                .border_1()
                .border_color(Hsla::from(rgb(TRACK_BG)))
                .rounded(px(CORNER))
                .shadow_lg()
                .text_color(rgb(TEXT))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_3()
                        .child(
                            div()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child("Lyrics sync"),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_xs()
                                        .text_color(rgb(MUTED))
                                        .child(title),
                                ),
                        )
                        .child(
                            pill("sync-done", "Done", false)
                                .flex_none()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.lyrics_sync_open = false;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    group("Timing, in seconds")
                        .child(timing)
                        .child(div().text_xs().text_color(rgb(MUTED)).child(timing_hint)),
                )
                .child(group("Karaoke wipe").child(wipe))
                .child(group("Wipe speed").child(speed))
                .child(footer)
                .into_any_element(),
        )
    }
}
