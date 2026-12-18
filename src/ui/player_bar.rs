//! The bar along the bottom: cover, transport buttons, seek and volume.

use gpui::{
    Context, Hsla, MouseButton, MouseDownEvent, ObjectFit, ScrollEvent, SharedString, div,
    prelude::*, px, rgb,
};

use crate::{
    app::{
        MusicPlayer,
        state::{NavView, SliderKind},
    },
    audio::playback::Repeat,
    format::format_time,
    library,
    settings::palette,
    theme::{BUTTON, DIM, MUTED, PANEL, TEXT, TRACK_BG, scaled, ui_scale},
    ui::{
        decoded_images,
        icons::{Icon, icon},
        widgets::{TextTooltip, mode_button, round_button, slider},
    },
};

const ART_SIZE: f32 = 64.;

impl MusicPlayer {
    fn render_album_art(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current_track = self.current.and_then(|ix| self.tracks.get(ix));
        let jump_album = current_track
            .and_then(|t| self.library_by_path.get(&t.path))
            .map(|&ix| &self.library_tracks[ix])
            .filter(|lt| lt.album.is_some())
            .map(library::album_key_for);
        let art = self
            .meta
            .as_ref()
            .and_then(|m| m.art.clone())
            .or_else(|| current_track.and_then(|t| t.thumb.clone()));

        let art_px = (ART_SIZE * ui_scale()).round();
        let frame = div()
            .id("now-playing-art")
            .flex_none()
            .size(px(art_px))
            .rounded_lg()
            .overflow_hidden()
            .when_some(jump_album, |d, ak| {
                d.cursor_pointer()
                    .tooltip(|_, cx| cx.new(|_| TextTooltip("Go to album".into())).into())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.navigate(NavView::AlbumDetail(ak.clone()), cx);
                    }))
            });

        match art {
            Some(cover) => frame.child(
                decoded_images::art(cover)
                    .size_full()
                    .rounded_lg()
                    .object_fit(ObjectFit::Cover),
            ),
            None => frame
                .bg(rgb(TRACK_BG))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::Music, 26., MUTED)),
        }
    }

    /// Single-deck modern bottom player bar:
    /// Left: Cover art + Title + separately clickable Artist & Album + Heart
    /// Center: Transport controls stacked cleanly over the Seek slider
    /// Right: Info / Lyrics / Queue toggles + Mute & scroll-wheel Volume slider
    pub(crate) fn render_player_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let track = self.current.and_then(|ix| self.tracks.get(ix));
        let title: SharedString = track
            .map(|t| t.title.clone())
            .unwrap_or_else(|| "Nothing playing".into());
        let is_fav = track.is_some_and(|t| self.library_store.favorites.contains(&t.path));

        let lib_entry = track
            .and_then(|t| self.library_by_path.get(&t.path))
            .map(|&ix| &self.library_tracks[ix]);
        let artist_text = track.and_then(|t| t.artist.clone());
        let album_text = track.and_then(|t| t.album.clone());
        let jump_artist = lib_entry
            .filter(|lt| lt.artist.is_some())
            .map(library::artist_key_for);
        let jump_album = lib_entry
            .filter(|lt| lt.album.is_some())
            .map(library::album_key_for);

        let fraction = match (self.seek_preview, self.duration) {
            (Some(preview), _) => preview,
            (None, Some(d)) if !d.is_zero() => {
                (self.position.as_secs_f32() / d.as_secs_f32()).min(1.0)
            }
            _ => 0.0,
        };
        let shown_position = match (self.seek_preview, self.duration) {
            (Some(preview), Some(d)) => d.mul_f32(preview),
            _ => self.position,
        };
        let left_time = match (self.seek_hover, self.duration, self.dragging) {
            (Some(hover_f), Some(d), None) if self.can_seek() => format_time(d.mul_f32(hover_f)),
            _ => format_time(shown_position),
        };
        let hovering_seek = self.seek_hover.is_some() && self.dragging.is_none() && self.can_seek();
        let right_time = match self.duration {
            Some(d) if self.settings.show_remaining_time => {
                format!("-{}", format_time(d.saturating_sub(shown_position)))
            }
            Some(d) => format_time(d),
            None => "--:--".into(),
        };

        let seek_bar = slider(
            "seek",
            fraction,
            5.,
            self.can_seek(),
            self.dragging == Some(SliderKind::Seek) || self.seek_hover.is_some(),
            self.seek_bounds.clone(),
        )
        .flex_1()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.begin_drag(SliderKind::Seek, ev.position, cx);
            }),
        );

        // ---- Left: Now Playing ----
        let subtitle_row = div()
            .flex()
            .items_center()
            .gap_1p5()
            .min_w_0()
            .text_xs()
            .text_color(rgb(MUTED))
            .when_some(artist_text.clone(), |d, artist| {
                d.child(
                    div()
                        .id("np-artist")
                        .truncate()
                        .when_some(jump_artist, |el, ark| {
                            el.cursor_pointer()
                                .hover(|s| s.text_color(rgb(TEXT)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(NavView::ArtistDetail(ark.clone()), cx);
                                }))
                        })
                        .child(artist),
                )
            })
            .when(artist_text.is_some() && album_text.is_some(), |d| {
                d.child(div().flex_none().text_color(rgb(DIM)).child("·"))
            })
            .when_some(album_text, |d, album| {
                d.child(
                    div()
                        .id("np-album")
                        .truncate()
                        .when_some(jump_album, |el, ak| {
                            el.cursor_pointer()
                                .hover(|s| s.text_color(rgb(TEXT)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(NavView::AlbumDetail(ak.clone()), cx);
                                }))
                        })
                        .child(album),
                )
            });

        let left_cluster = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_3()
            .child(self.render_album_art(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(title),
                            )
                            .when(track.is_some(), |d| {
                                d.child(
                                    div()
                                        .id("now-playing-fav")
                                        .size(px(28.))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_full()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rgb(BUTTON)))
                                        .tooltip(|_, cx| {
                                            cx.new(|_| TextTooltip("Favorite (F)".into())).into()
                                        })
                                        .child(icon(
                                            if is_fav {
                                                Icon::HeartFilled
                                            } else {
                                                Icon::Heart
                                            },
                                            16.,
                                            if is_fav { p.accent } else { MUTED },
                                        ))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_favorite_current(cx);
                                        })),
                                )
                            }),
                    )
                    .child(subtitle_row),
            );

        // ---- Center: Transport + Seek ----
        let play_icon = if self.is_playing() {
            Icon::Pause
        } else {
            Icon::Play
        };
        let center_cluster = div()
            .flex_1()
            .max_w(px(600.))
            .min_w(px(280.))
            .px_3()
            .flex()
            .flex_col()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        mode_button("shuffle", Icon::Shuffle, self.shuffle)
                            .tooltip(|_, cx| cx.new(|_| TextTooltip("Shuffle (S)".into())).into())
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_shuffle(cx))),
                    )
                    .child(
                        round_button("prev", Icon::Prev, 38., 18., PANEL, BUTTON, TEXT)
                            .tooltip(|_, cx| cx.new(|_| TextTooltip("Previous (←)".into())).into())
                            .on_click(cx.listener(|this, _, _, cx| this.prev(cx))),
                    )
                    .child(
                        round_button("play", play_icon, 46., 21., p.accent, p.hover, 0xffffff)
                            .tooltip(|_, cx| {
                                cx.new(|_| TextTooltip("Play / Pause (Space)".into()))
                                    .into()
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_play(cx))),
                    )
                    .child(
                        round_button("next", Icon::Next, 38., 18., PANEL, BUTTON, TEXT)
                            .tooltip(|_, cx| cx.new(|_| TextTooltip("Next (→)".into())).into())
                            .on_click(cx.listener(|this, _, _, cx| this.next(cx))),
                    )
                    .child(
                        mode_button(
                            "repeat",
                            if self.repeat == Repeat::One {
                                Icon::RepeatOne
                            } else {
                                Icon::Repeat
                            },
                            self.repeat != Repeat::Off,
                        )
                        .tooltip(|_, cx| cx.new(|_| TextTooltip("Repeat (R)".into())).into())
                        .on_click(cx.listener(|this, _, _, cx| this.cycle_repeat(cx))),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .w(px(scaled(46.)))
                            .whitespace_nowrap()
                            .flex_none()
                            .text_right()
                            .text_xs()
                            .text_color(rgb(if hovering_seek { p.accent } else { MUTED }))
                            .child(left_time),
                    )
                    .child(seek_bar)
                    .child(
                        div()
                            .id("toggle-remaining-time")
                            .w(px(scaled(46.)))
                            .whitespace_nowrap()
                            .flex_none()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .cursor_pointer()
                            .hover(|s| s.text_color(rgb(TEXT)))
                            .child(right_time)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.show_remaining_time =
                                    !this.settings.show_remaining_time;
                                cx.notify();
                            })),
                    ),
            );

        // ---- Right: View Toggles & Volume ----
        let volume = self.volume();
        let volume_icon = if volume <= 0.0 {
            Icon::VolumeMute
        } else if volume < 0.5 {
            Icon::VolumeLow
        } else {
            Icon::VolumeHigh
        };
        let volume_bar = slider(
            "volume",
            volume,
            5.,
            self.engine.is_some(),
            self.dragging == Some(SliderKind::Volume),
            self.volume_bounds.clone(),
        )
        .w(px(110.))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.begin_drag(SliderKind::Volume, ev.position, cx);
            }),
        );

        let util_btn = |id: &'static str,
                        glyph: Icon,
                        tip: &'static str,
                        on: bool,
                        dot: bool,
                        enabled: bool| {
            let fg = if on {
                p.accent
            } else if enabled {
                MUTED
            } else {
                DIM
            };
            div()
                .id(id)
                .relative()
                .size(px(36.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_lg()
                .when(on, |d| d.bg(rgb(p.row_active)))
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(move |s| s.bg(rgb(if on { p.soft_hover } else { BUTTON })))
                })
                .tooltip(move |_, cx| cx.new(|_| TextTooltip(tip.into())).into())
                .child(icon(glyph, 18., fg))
                .when(dot && !on, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(5.))
                            .right(px(5.))
                            .size(px(5.))
                            .rounded_full()
                            .bg(rgb(p.accent)),
                    )
                })
        };

        let queue_tip: &'static str = "Playback Queue (Q)";
        let right_cluster = div()
            .id("volume-wheel-zone")
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_end()
            .gap_1p5()
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let dy = f32::from(ev.delta.pixel_delta(px(20.)).y);
                if dy.abs() > 0.1 {
                    let step = if dy > 0. { 0.05 } else { -0.05 };
                    this.set_volume(this.volume() + step, cx);
                }
            }))
            .child(
                util_btn(
                    "now-playing-info",
                    Icon::Info,
                    "Track Info (I)",
                    self.info_modal.is_some(),
                    false,
                    track.is_some(),
                )
                .when(track.is_some(), |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.toggle_track_info_current(cx)))
                }),
            )
            .child(
                util_btn(
                    "lyrics-toggle",
                    Icon::Lyrics,
                    "Lyrics (L)",
                    self.nav == NavView::Lyrics,
                    self.lyrics().is_some(),
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_lyrics(cx))),
            )
            .child(
                util_btn(
                    "queue-toggle",
                    Icon::Queue,
                    queue_tip,
                    self.nav == NavView::Queue,
                    !self.up_next_queue.is_empty(),
                    true,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_queue(cx))),
            )
            .child(div().w(px(1.)).h(px(20.)).mx_1().bg(rgb(TRACK_BG)))
            .child(
                round_button("mute", volume_icon, 34., 18., PANEL, BUTTON, MUTED)
                    .tooltip(move |_, cx| {
                        let pct = (volume * 100.).round() as u32;
                        cx.new(|_| TextTooltip(format!("Volume {pct}% · Mute (M)").into()))
                            .into()
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_mute(cx))),
            )
            .child(volume_bar)
            .child(
                div()
                    // Wide enough for "100%" at any window size.
                    .w(px(scaled(46.)))
                    .flex_none()
                    .whitespace_nowrap()
                    .text_right()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(format!("{}%", (volume * 100.).round() as u32)),
            );

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .py_2p5()
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .child(left_cluster)
            .child(center_cluster)
            .child(right_cluster)
    }
}
