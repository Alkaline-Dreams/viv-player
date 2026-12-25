//! The bar along the bottom: cover, transport buttons, seek and volume.

use std::sync::Arc;

use gpui::{
    Bounds, Context, Corners, Div, Hsla, Image, MouseButton, MouseDownEvent, ObjectFit,
    ScrollEvent, SharedString, Stateful, canvas, div, fill, linear_color_stop, linear_gradient,
    point, prelude::*, px, relative, rgb, size,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ContextTarget, NavView, SliderKind},
    },
    audio::playback::Repeat,
    format::format_time,
    library,
    settings::palette,
    theme::{
        BASE_REM, BUTTON, CORNER, DIM, LINE_ALPHA, MUTED, PANEL, TEXT, TRACK_BG, button_hover,
        scaled, ui_scale, with_alpha,
    },
    ui::{
        cover_shadow::with_shadow,
        decoded_images,
        icons::{Icon, icon},
        widgets::{
            SLIDER_GRIP, SLIDER_HEIGHT, TextTooltip, icon_button, mode_button, repeat_look, slider,
            touch_grip,
        },
    },
};

const ART_SIZE: f32 = 64.;
/// About how tall the bar is.
pub(crate) const PLAYER_BAR_HEIGHT: f32 = 98.;
/// What the sidebar keeps for its lists and buttons when the cover is in it.
const SIDEBAR_LIST_ROOM: f32 = 440.;
/// How much of the song's color is where the bar and the sidebar meet.
pub(crate) const SONG_TINT: f32 = 0.6;

/// How wide the playing song's cover is in the player bar.
pub(super) fn small_cover_side() -> f32 {
    (ART_SIZE * ui_scale()).round()
}

impl MusicPlayer {
    /// How wide the playing song's cover is in the sidebar.
    pub(super) fn large_cover_side(&self) -> f32 {
        // The sidebar's padding and the line beside it.
        (self.sidebar_width() - 2. * (0.75 * BASE_REM * ui_scale()) - 1.).floor()
    }

    /// There's room for it under the playlists.
    pub(super) fn large_cover_possible(&self) -> bool {
        if self.compact_layout() {
            return false;
        }
        let sidebar = self.window_height - scaled(PLAYER_BAR_HEIGHT);
        self.current.is_some() && sidebar - self.large_cover_side() >= scaled(SIDEBAR_LIST_ROOM)
    }

    /// The cover is large, so it isn't in the bar. It can still be hidden: see
    /// [`Self::page_shows_cover`].
    pub(crate) fn large_cover_fits(&self) -> bool {
        self.settings.large_cover && self.large_cover_possible() && !self.full_view.open
    }

    /// The album of the playing song, if it's in the library.
    fn playing_album(&self) -> Option<library::AlbumKey> {
        self.current_track()
            .and_then(|t| self.library_by_path.get(&t.path))
            .map(|&ix| &self.library_tracks[ix])
            .filter(|lt| lt.album.is_some())
            .map(library::album_key_for)
    }

    /// The button on the cover that makes it large or small.
    fn cover_size_button(&self, large: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let (glyph, tip, size) = if large {
            (Icon::ArrowDown, "Smaller cover", 32.)
        } else {
            (Icon::ArrowUp, "Larger cover", 24.)
        };
        div()
            .id("cover-size")
            .absolute()
            .top(px(scaled(if large { 8. } else { 3. })))
            .right(px(scaled(if large { 8. } else { 3. })))
            .size(px(scaled(size)))
            .rounded(px(CORNER))
            .bg(with_alpha(PANEL, 0.9))
            .hover(|s| s.bg(rgb(BUTTON)))
            .flex()
            .items_center()
            .justify_center()
            .opacity(0.)
            .group_hover("playing-cover", |s| s.opacity(1.))
            .tooltip(move |_, cx| cx.new(|_| TextTooltip(tip.into())).into())
            .child(icon(glyph, size * 0.55, TEXT))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.set_large_cover(!large, cx);
            }))
    }

    /// The playing song's cover at the bottom of the sidebar.
    pub(crate) fn render_large_cover(&self, cx: &mut Context<Self>) -> Option<Div> {
        // Once on screen is enough.
        if !self.large_cover_fits() || self.page_shows_cover() || self.cover_sliding().is_some() {
            return None;
        }
        let side = self.large_cover_side();
        let frame = div()
            .id("playing-cover-large")
            .group("playing-cover")
            .relative()
            .flex_none()
            .size(px(side))
            .rounded(px(CORNER))
            .overflow_hidden()
            .when_some(self.playing_album(), |d, album| {
                d.cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.navigate(NavView::AlbumDetail(album.clone()), cx);
                    }))
            });
        let frame = match self.tints.cover.clone() {
            Some(cover) => frame.child(
                decoded_images::large_art_at(cover, side, self.tints.cover_just_opened())
                    .size_full()
                    .rounded(px(CORNER))
                    .object_fit(ObjectFit::Cover),
            ),
            None => frame
                .bg(with_alpha(0x000000, 0.25))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::Music, (side * 0.28).round(), DIM)),
        };
        let frame = frame.child(self.cover_size_button(true, cx));
        Some(with_shadow(frame, self.shadow_cover().as_ref(), side))
    }

    /// The image for the playing song's small cover.
    pub(super) fn small_cover(&self) -> Option<Arc<Image>> {
        self.meta
            .as_ref()
            .and_then(|m| m.art.clone())
            .or_else(|| self.current_track()?.thumb.clone())
    }

    /// The one that gives the large cover its shadow. The shape is the same, and
    /// the shadow stays the same one while the cover moves.
    pub(super) fn shadow_cover(&self) -> Option<Arc<Image>> {
        self.small_cover().or_else(|| self.tints.cover.clone())
    }

    fn render_album_art(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let jump_album = self.playing_album();
        let art = self.small_cover();

        let art_px = small_cover_side();
        let frame = div()
            .id("now-playing-art")
            .group("playing-cover")
            .relative()
            .flex_none()
            .size(px(art_px))
            .rounded(px(CORNER))
            .overflow_hidden()
            .when_some(jump_album, |d, ak| {
                d.cursor_pointer()
                    .tooltip(|_, cx| cx.new(|_| TextTooltip("Go to album".into())).into())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.navigate(NavView::AlbumDetail(ak.clone()), cx);
                    }))
            });

        let frame = match art.clone() {
            Some(cover) => frame.child(
                decoded_images::art_at(cover, art_px)
                    .size_full()
                    .rounded(px(CORNER))
                    .object_fit(ObjectFit::Cover),
            ),
            None => frame
                .bg(rgb(TRACK_BG))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::Music, 26., MUTED)),
        };
        // It would only disappear while the page has it.
        let can_grow = self.large_cover_possible() && !self.page_shows_cover();
        let frame = frame.when(can_grow, |d| d.child(self.cover_size_button(false, cx)));
        with_shadow(frame, art.as_ref(), art_px)
    }

    /// The seek bar, and the times to show beside it. `track` is the color of
    /// the part not played yet.
    pub(crate) fn render_seek_bar(
        &self,
        height: f32,
        track: Hsla,
        cx: &mut Context<Self>,
    ) -> (Stateful<Div>, String, String) {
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
        let left_time = match (self.seek_hover, self.duration) {
            (Some(hover_f), Some(d)) if self.hovering_seek() => format_time(d.mul_f32(hover_f)),
            _ => format_time(shown_position),
        };
        let right_time = match self.duration {
            Some(d) if self.settings.show_remaining_time => {
                format!("-{}", format_time(d.saturating_sub(shown_position)))
            }
            Some(d) => format_time(d),
            None => "--:--".into(),
        };
        let current_wf = self
            .settings
            .waveform_seekbar
            .then(|| {
                self.current_track()
                    .and_then(|t| self.waveform.as_ref().filter(|(id, _)| *id == t.id))
                    .map(|(_, wf)| wf.clone())
            })
            .flatten();
        let active_seek = self.dragging == Some(SliderKind::Seek) || self.seek_hover.is_some();
        let hover_frac = self.seek_hover.filter(|_| self.hovering_seek());
        let bar = if let Some(wf) = current_wf {
            let bounds_cell = self.seek_bounds.clone();
            let p = palette();
            let played_color: Hsla = rgb(p.accent).into();
            let played_bright: Hsla = rgb(p.hover).into();
            let bar_h = (height * 4.0).clamp(18., 28.);
            let can_seek = self.can_seek();
            div()
                .id("seek")
                .relative()
                .h(px(bar_h.max(SLIDER_HEIGHT)))
                .flex()
                .items_center()
                .when(can_seek, gpui::Styled::cursor_pointer)
                .child(
                    canvas(
                        move |bounds, _, _| bounds_cell.set(bounds),
                        move |bounds, _, window, _| {
                            let w = f32::from(bounds.size.width);
                            let h = f32::from(bounds.size.height);
                            if w <= 2. || h <= 2. {
                                return;
                            }
                            let step = 4.0_f32;
                            let bar_w = 2.5_f32;
                            let count = ((w / step).floor() as usize).max(1);
                            let max_h = (h - 4.).max(4.);
                            let mid_y = f32::from(bounds.origin.y) + h * 0.5;
                            let x0 = f32::from(bounds.origin.x);
                            let played_x = fraction.clamp(0., 1.);
                            for i in 0..count {
                                let t0 = i as f32 / count as f32;
                                let t1 = (i + 1) as f32 / count as f32;
                                let amp = wf.sample_range(t0, t1);
                                let bh = (amp * max_h).max(2.0);
                                let cx = (t0 + t1) * 0.5;
                                let color = if cx <= played_x {
                                    if active_seek {
                                        played_bright
                                    } else {
                                        played_color
                                    }
                                } else {
                                    track
                                };
                                window.paint_quad(
                                    fill(
                                        Bounds::new(
                                            point(px(x0 + i as f32 * step), px(mid_y - bh * 0.5)),
                                            size(px(bar_w), px(bh)),
                                        ),
                                        color,
                                    )
                                    .corner_radii(Corners::all(px(1.))),
                                );
                            }
                            if let Some(hf) = hover_frac {
                                let hx = x0 + hf.clamp(0., 1.) * w;
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(px(hx - 0.5), px(f32::from(bounds.origin.y) + 2.)),
                                        size(px(1.5), px(h - 4.)),
                                    ),
                                    Hsla::from(rgb(TEXT)).opacity(0.65),
                                ));
                            }
                        },
                    )
                    .size_full(),
                )
        } else {
            slider(
                "seek",
                fraction,
                height,
                self.can_seek(),
                active_seek,
                track,
                self.seek_bounds.clone(),
            )
        }
        .child(touch_grip(
            SLIDER_GRIP,
            |this, at, cx| this.begin_drag(SliderKind::Seek, at, cx),
            cx,
        ))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.begin_drag(SliderKind::Seek, ev.position, cx);
            }),
        );
        (bar, left_time, right_time)
    }

    /// The time at the pointer is shown, instead of the song's.
    pub(crate) fn hovering_seek(&self) -> bool {
        self.seek_hover.is_some() && self.dragging.is_none() && self.can_seek()
    }

    pub(crate) fn toggle_remaining_time(&mut self, cx: &mut Context<Self>) {
        self.settings.show_remaining_time = !self.settings.show_remaining_time;
        cx.notify();
    }

    /// The transport buttons with the seek bar under them.
    fn render_transport(&self, cx: &mut Context<Self>) -> Div {
        let (seek_bar, left_time, right_time) = self.render_seek_bar(5., rgb(TRACK_BG).into(), cx);
        let hovering_seek = self.hovering_seek();
        let (repeat_icon, repeat_tip) = repeat_look(self.repeat);
        let (play_icon, play_tip) = if self.is_playing() {
            (Icon::Pause, "Pause (Space)")
        } else {
            (Icon::Play, "Play (Space)")
        };
        div()
            .flex_1()
            .max_w(px(scaled(600.).max(self.window_width * 0.3)))
            .min_w(px(scaled(280.)))
            .px_3()
            .flex()
            .flex_col()
            .items_center()
            .gap_0p5()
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
                        icon_button("prev", Icon::Prev, 40., 19., TEXT)
                            .tooltip(|_, cx| cx.new(|_| TextTooltip("Previous (←)".into())).into())
                            .on_click(cx.listener(|this, _, _, cx| this.prev(cx))),
                    )
                    .child(
                        icon_button("play", play_icon, 46., 30., TEXT)
                            .tooltip(move |_, cx| cx.new(|_| TextTooltip(play_tip.into())).into())
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_play(cx))),
                    )
                    .child(
                        icon_button("next", Icon::Next, 40., 19., TEXT)
                            .tooltip(|_, cx| cx.new(|_| TextTooltip("Next (→)".into())).into())
                            .on_click(cx.listener(|this, _, _, cx| this.next(cx))),
                    )
                    .child(
                        mode_button("repeat", repeat_icon, self.repeat != Repeat::Off)
                            .tooltip(move |_, cx| cx.new(|_| TextTooltip(repeat_tip.into())).into())
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_repeat(cx))),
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
                            .text_color(rgb(if hovering_seek { TEXT } else { MUTED }))
                            .child(left_time),
                    )
                    .child(seek_bar.flex_1())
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
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_remaining_time(cx))),
                    ),
            )
    }

    /// Left: the song. Middle: transport and seeking. Right: info, lyrics,
    /// queue, volume and full screen.
    pub(crate) fn render_player_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let track = self.current_track();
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

        // ---- left ----
        let line = |id: &'static str, text: SharedString, target: Option<NavView>| {
            div()
                .id(id)
                .self_start()
                .max_w_full()
                .truncate()
                .text_xs()
                .text_color(rgb(MUTED))
                .when_some(target, |el, view| {
                    el.cursor_pointer()
                        .hover(|s| s.text_color(rgb(TEXT)))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.navigate(view.clone(), cx)),
                        )
                })
                .child(text)
        };
        let artist_line =
            artist_text.map(|a| line("np-artist", a, jump_artist.map(NavView::ArtistDetail)));
        let album_line =
            album_text.map(|a| line("np-album", a, jump_album.map(NavView::AlbumDetail)));
        let art_side = small_cover_side();
        let left_cluster = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap_3()
            // As tall without the cover, when that's in the sidebar.
            .min_h(px(art_side))
            .when_some(track.map(|t| t.path.clone()), |d, path| {
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        let target = ContextTarget::Playing(path.clone());
                        this.open_context_menu(target, ev.position, cx);
                        cx.stop_propagation();
                    }),
                )
            })
            .map(|d| match self.cover_sliding() {
                Some(large) => d.child(Self::cover_gap(large, art_side)),
                None if self.large_cover_fits() => d,
                None => d.child(self.render_album_art(cx)),
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    // Title, artist and album together are as tall as the cover.
                    .line_height(relative(1.3))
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
                                        .size(px(scaled(22.)))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(CORNER))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(button_hover()))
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
                    .children(artist_line)
                    .children(album_line),
            );

        // ---- right ----
        // In a small window the song's name needs the room more.
        let small = self.window_width < scaled(1080.);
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
            rgb(TRACK_BG).into(),
            self.volume_bounds.clone(),
        )
        .w(px(scaled(if small { 72. } else { 110. })))
        .min_w(px(40.))
        .child(touch_grip(
            SLIDER_GRIP,
            |this, at, cx| this.begin_drag(SliderKind::Volume, at, cx),
            cx,
        ))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.begin_drag(SliderKind::Volume, ev.position, cx);
            }),
        );

        // Lit while its page is open, and brighter when there's something to see.
        let util_btn =
            |id: &'static str, glyph: Icon, tip: &'static str, open: bool, something: bool| {
                let color = if open {
                    p.accent
                } else if something {
                    TEXT
                } else {
                    DIM
                };
                icon_button(id, glyph, 36., 18., color)
                    .tooltip(move |_, cx| cx.new(|_| TextTooltip(tip.into())).into())
            };
        let has_lyrics = self.lyrics().is_some();
        let right_cluster = div()
            .id("volume-wheel-zone")
            .flex_1()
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
                    "Song info (I)",
                    self.info_modal.is_some(),
                    track.is_some(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_track_info_current(cx))),
            )
            .child(
                util_btn(
                    "lyrics-toggle",
                    Icon::Lyrics,
                    if has_lyrics {
                        "Lyrics (L)"
                    } else {
                        "No lyrics (L)"
                    },
                    self.nav == NavView::Lyrics,
                    has_lyrics,
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_lyrics(cx))),
            )
            .child(
                util_btn(
                    "queue-toggle",
                    Icon::Queue,
                    "Queue (Q)",
                    self.nav == NavView::Queue,
                    !self.tracks.is_empty(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_queue(cx))),
            )
            .child(
                icon_button("mute", volume_icon, 36., 18., MUTED)
                    .ml_2()
                    .tooltip(|_, cx| cx.new(|_| TextTooltip("Mute (M)".into())).into())
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_mute(cx))),
            )
            .child(volume_bar)
            .when(!small, |d| {
                d.child(
                    div()
                        // Clear of the slider's knob at the end.
                        .ml_1()
                        // Wide enough for "100%" at any window size.
                        .w(px(scaled(46.)))
                        .flex_none()
                        .whitespace_nowrap()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(format!("{}%", (volume * 100.).round() as u32)),
                )
            })
            .child(
                util_btn(
                    "full-view",
                    Icon::FullScreen,
                    "Full screen (F11)",
                    false,
                    track.is_some(),
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_full_view(cx))),
            );

        let bounds = self.player_bar_bounds.clone();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .py_2p5()
            .when(self.window_insets.bottom > px(0.), |d| {
                d.pb(px(10.) + self.window_insets.bottom)
            })
            // The playing song's color, from under its cover outward.
            .bg(linear_gradient(
                90.,
                linear_color_stop(rgb(self.tints.song.over(PANEL, SONG_TINT)), 0.),
                linear_color_stop(rgb(self.tints.song.over(PANEL, 0.12)), 0.75),
            ))
            .border_t_1()
            .border_color(with_alpha(0xffffff, LINE_ALPHA))
            .relative()
            .child(
                canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(left_cluster)
            .child(self.render_transport(cx))
            .child(right_cluster)
            .when_some(self.cover_sliding(), |d, large| {
                d.child(self.sliding_shadow_on_bar(large, art_side))
                    .child(self.render_sliding_cover(large, art_side))
            })
    }
}
