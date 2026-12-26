//! The full-screen view: the cover, song and player beside the lyrics, over a
//! background drawn at the screen's own resolution.

use gpui::{
    AnyElement, App, ClickEvent, Context, Div, Hsla, MouseButton, MouseDownEvent, SharedString,
    Stateful, Window, div, prelude::*, px, relative, rems, rgb,
};

use crate::{
    app::{
        MusicPlayer, ShownSong,
        state::{ContextTarget, NavView, Track},
    },
    audio::playback::Repeat,
    lyrics::LoadedLyrics,
    settings::palette,
    tags::metadata::LARGE_COVER_PX,
    theme::{BASE_REM, CORNER, TEXT, ui_scale, with_alpha},
    ui::{
        icons::{Icon, icon_tinted},
        lyrics_view::{NAME_LINE_HEIGHT, STACK_NAMES_AT, cover_square, stretched_cover},
        player_slide::{SMALL_COVER, drawn_side, note_place},
        scrolling_title::{NameLook, one_row_name, two_row_title},
        widgets::{SLIDER_HEIGHT, TextTooltip, repeat_look, touch_grip},
    },
};

impl MusicPlayer {
    pub(crate) fn render_full_view(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        if self.compact_layout() {
            let view = self.render_compact_full_view(window, cx);
            return div()
                .relative()
                .size_full()
                .child(self.lyrics_bg.place(true))
                .child(view);
        }
        if self.sideways_phone() {
            return div()
                .size_full()
                .child(self.render_sideways_full_view(window, cx));
        }
        let pointer = self.buttons_opacity();
        let insets = self.window_insets;
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(self.lyrics_bg.place(true))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .pt(insets.top)
                    .pr(insets.right)
                    .pb(insets.bottom)
                    .pl(insets.left)
                    .flex()
                    .flex_col()
                    .child(self.render_full_content(window, cx)),
            )
            .when(pointer > 0., |d| {
                d.child(
                    glass_button(
                        "leave-full-view",
                        Icon::ExitFullScreen,
                        48.,
                        with_alpha(TEXT, 0.9),
                    )
                    .absolute()
                    .top(px(20.) + insets.top)
                    .right(px(20.) + insets.right)
                    .opacity(pointer)
                    .tooltip(|_, cx| {
                        cx.new(|_| TextTooltip("Leave full screen (Esc)".into()))
                            .into()
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_full_view(cx))),
                )
            })
    }

    /// What can be done with the playing song, at the top right on a phone.
    fn compact_full_buttons(&self, cx: &mut Context<Self>) -> Div {
        let buttons = div().flex_none().flex().items_center().gap_0p5();
        let Some(current) = self.current_track() else {
            return buttons;
        };
        let path = current.path.clone();
        let (heart, color) = if self.library_store.favorites.contains(&path) {
            (Icon::HeartFilled, rgb(palette().accent).into())
        } else {
            (Icon::Heart, with_alpha(TEXT, 0.85))
        };
        buttons
            .child(
                glass_button("full-fav", heart, 38., color)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_favorite_current(cx))),
            )
            .child(
                glass_button("full-background", Icon::Waves, 38., with_alpha(TEXT, 0.85))
                    .on_click(cx.listener(|this, _, _, cx| this.next_background(cx))),
            )
            .child(
                glass_button("full-more", Icon::More, 38., with_alpha(TEXT, 0.85))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_context_menu(
                                ContextTarget::Playing(path.clone()),
                                ev.position,
                                cx,
                            );
                        }),
                    )
                    .on_click(|_, _, cx| cx.stop_propagation()),
            )
    }

    /// The full-screen player on a phone held sideways: the cover over the names,
    /// and the lyrics beside it. The menu and the player are in front of those, at
    /// the top and the bottom. They go away by themselves or with a tap on nothing
    /// in particular, and come back with another.
    fn render_sideways_full_view(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        // As much on both sides as the camera needs on its own, so that it's all
        // in the middle.
        let insets = self.window_insets;
        let margin = f32::from(insets.left.max(insets.right)) + SIDEWAYS_MARGIN;
        let whole_width = self.window_width + f32::from(insets.left + insets.right);
        let page = div()
            .size_full()
            .pt(insets.top + px(SIDEWAYS_EDGE))
            .pb(insets.bottom + px(SIDEWAYS_EDGE))
            .px(px(margin))
            .flex()
            .gap(px(SIDEWAYS_GAP));
        let view = div()
            .relative()
            .size_full()
            .overflow_hidden()
            .id("sideways-player")
            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                this.tap_sideways(ev.position(), None, cx);
            }))
            .child(self.lyrics_bg.place(true));
        // The menu or the player. They can't be pressed once they're almost gone.
        let in_front = |id: &'static str, cx: &mut Context<Self>| {
            div()
                .id(id)
                .absolute()
                .left_0()
                .w_full()
                .occlude()
                .capture_any_mouse_down(cx.listener(|this, _, _, cx| {
                    if !this.full_view.menu_seen {
                        cx.stop_propagation();
                    }
                }))
        };
        let back = glass_button(
            "leave-full-view",
            Icon::ChevronLeft,
            40.,
            with_alpha(TEXT, 0.95),
        )
        // Its arrow lines up with the seek bar.
        .ml(px(-16.))
        .on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.leave_full_view(cx);
        }));
        let (Some(current), Some(shown)) = (self.current_track(), &self.shown_song) else {
            let nothing = self.current_track().is_none().then_some("Nothing playing");
            return view.child(
                page.child(back).child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(with_alpha(TEXT, 0.85))
                        .children(nothing),
                ),
            );
        };

        let track = &shown.track;
        let lyrics = self
            .meta
            .as_ref()
            .filter(|_| track.id == current.id)
            .and_then(|meta| meta.lyrics.as_ref());
        // As upright, the last song still shows until the next one is there.
        let waiting = track.id != current.id || self.meta.is_none();
        let has_lyrics = lyrics.is_some() || waiting && shown.has_lyrics;

        let max_side = LARGE_COVER_PX as f32 / window.scale_factor();
        let rem = f32::from(window.rem_size());
        let names_h = (SIDEWAYS_NAMES * rem).ceil();
        let height = self.window_height - 2. * SIDEWAYS_EDGE;
        let width = whole_width - 2. * margin;
        let side = (height - names_h)
            .min(width * SIDEWAYS_COVER)
            .min(max_side)
            .floor();
        let beside = (width - side - SIDEWAYS_GAP).max(240.);
        // The menu is a bit above the cover, and the seek bar lines up with where
        // that ends.
        let over = (height - side - names_h) / 2.;
        let menu_top = over.floor() - SIDEWAYS_MENU_ABOVE;
        let top = (over + SIDEWAYS_DOWN.min(over)).floor();
        let bottom = top + side;
        let player_top = bottom - (SLIDER_HEIGHT + seek_bar_size(beside)) / 2.;

        let cover = div()
            .id("full-cover")
            .relative()
            .flex_none()
            .size(px(side))
            .child(note_place(&self.full_view.cover_places, |places| {
                &places.large
            }))
            // It changes along with the song, but stays where it is.
            .child(cover_square(shown, side));
        let names = div()
            .flex_none()
            .w_full()
            .h(px(names_h))
            .flex()
            .flex_col()
            .pt_2()
            .text_center()
            .child(two_row_title(
                &track.title,
                NameLook::title(1.125 * rem, NAME_LINE_HEIGHT),
                side,
                &self.title_scroll,
                window,
            ))
            .children(track.artist.as_ref().map(|artist| {
                let look = NameLook::detail(0.875 * rem, NAME_LINE_HEIGHT, 0.8);
                one_row_name(artist, look, side, &self.artist_scroll, window)
            }));

        // How much there is of the menu and the player. The lyrics make room for
        // them as they slide in.
        let seen = self.buttons_opacity();
        let there = seen * seen * (3. - 2. * seen);
        let away = (1. - there) * SIDEWAYS_SLIDE;
        // While they can't be seen, they can't be pressed either.
        let menu = (seen > 0.).then(|| {
            let label = if self.finding_asked_lyrics() {
                Some("Looking for lyrics…".into())
            } else {
                track.album.clone()
            };
            let bright = with_alpha(TEXT, 0.85);
            in_front("sideways-menu", cx)
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.hide_menu(cx);
                }))
                .top(px(menu_top - away))
                .h(px(SIDEWAYS_MENU))
                .flex()
                .items_center()
                .gap_0p5()
                .opacity(there)
                .child(back)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .text_color(with_alpha(TEXT, 0.72))
                        .children(label),
                )
                .child(
                    div()
                        .id("sideways-menu-buttons")
                        .flex_none()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .flex()
                        .items_center()
                        .gap_0p5()
                        .mr(px(-11.))
                        // To look for them. If there are any, they show.
                        .when(!has_lyrics, |d| {
                            d.child(
                                glass_button("full-open-lyrics", Icon::Lyrics, 38., bright)
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.ask_for_lyrics(cx)),
                                    ),
                            )
                        })
                        .child(
                            glass_button("full-open-queue", Icon::Queue, 38., bright).on_click(
                                cx.listener(|this, _, _, cx| this.navigate(NavView::Queue, cx)),
                            ),
                        )
                        .child(self.compact_full_buttons(cx)),
                )
        });
        let player = (seen > 0.).then(|| {
            in_front("sideways-controls", cx)
                .on_click(|_, _, cx| cx.stop_propagation())
                .top(px(player_top + away))
                .opacity(there)
                .child(self.render_full_player(beside, cx))
        });
        let covered = (
            (menu_top + SIDEWAYS_MENU) * there,
            (height - player_top) * there,
        );
        let lines = lyrics.map(|loaded| self.render_lyric_lines(loaded, 0.82, covered, cx));

        view.child(
            page.child(
                div()
                    .w(px(side))
                    .flex_none()
                    .h_full()
                    .pt(px(top))
                    .child(cover)
                    .child(names),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    // The lines have a margin of their own.
                    .child(div().h_full().mx(rems(-1.25)).children(lines))
                    .children(player)
                    .children(menu),
            ),
        )
    }
    /// The full-screen player on a phone, without its background.
    pub(super) fn render_compact_full_view(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let insets = self.window_insets;
        let current = self.current_track();
        let header_label: SharedString = current
            .and_then(|t| t.album.clone())
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| "Now Playing".into());

        let top_bar = div()
            .flex_none()
            .h(px(COMPACT_TOP_BAR))
            .w_full()
            .px_3()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                glass_button(
                    "leave-full-view",
                    Icon::ChevronLeft,
                    40.,
                    with_alpha(TEXT, 0.95),
                )
                .on_click(cx.listener(|this, _, _, cx| this.leave_full_view(cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_center()
                    .truncate()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(with_alpha(TEXT, 0.72))
                    .child(header_label),
            )
            .child(self.compact_full_buttons(cx));

        let body: AnyElement = match (current, &self.shown_song) {
            (None, _) => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(with_alpha(TEXT, 0.85))
                .child("Nothing playing")
                .into_any_element(),
            (Some(_), None) => div().flex_1().into_any_element(),
            (Some(current), Some(shown)) => {
                let lyrics = self
                    .meta
                    .as_ref()
                    .filter(|_| shown.track.id == current.id)
                    .and_then(|meta| meta.lyrics.as_ref());
                // Until the next song is there, the last one's lyrics are gone,
                // but it still shows.
                let waiting = shown.track.id != current.id || self.meta.is_none();
                let has_lyrics = lyrics.is_some() || waiting && shown.has_lyrics;
                let on_lyrics = has_lyrics && self.full_view.lyrics;
                let lyrics_label = if self.finding_asked_lyrics() {
                    "Looking…"
                } else {
                    "Lyrics"
                };
                let pill = |id, glyph, label, on: bool| {
                    let rest = if on { 0.24 } else { 0.10 };
                    div()
                        .id(id)
                        .h(px(COMPACT_PILL))
                        .px_3p5()
                        .rounded(px(CORNER))
                        .bg(with_alpha(0xffffff, rest))
                        .hover(move |s| s.bg(with_alpha(0xffffff, rest + 0.08)))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .text_xs()
                        .text_color(with_alpha(TEXT, 0.9))
                        .child(icon_tinted(glyph, 16., with_alpha(TEXT, 0.9)))
                        .child(label)
                };
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px_6()
                    .pt_2()
                    .pb_4()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(self.render_cover_or_lyrics(shown, lyrics, has_lyrics, window, cx))
                    .child(self.render_full_player((self.window_width - 48.).max(240.), cx))
                    .child(
                        div()
                            .flex_none()
                            .pt_1()
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_3()
                            .child(
                                pill("full-open-lyrics", Icon::Lyrics, lyrics_label, on_lyrics)
                                    // The same width with either label.
                                    .min_w(rems(6.25))
                                    .justify_center()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if on_lyrics {
                                            this.turn_to_lyrics(false, cx);
                                        } else {
                                            this.ask_for_lyrics(cx);
                                        }
                                    })),
                            )
                            .child(
                                pill("full-open-queue", Icon::Queue, "Queue", false).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.navigate(NavView::Queue, cx);
                                    }),
                                ),
                            ),
                    )
                    .into_any_element()
            }
        };

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .pt(insets.top)
                    .pr(insets.right)
                    .pb(insets.bottom)
                    .pl(insets.left)
                    .flex()
                    .flex_col()
                    .child(top_bar)
                    .child(body),
            )
    }

    /// The large cover with the names under it or, once it's turned to those, the
    /// lyrics under a small one. In between, the cover is on its way.
    fn render_cover_or_lyrics(
        &self,
        shown: &ShownSong,
        lyrics: Option<&LoadedLyrics>,
        has_lyrics: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let turned = if has_lyrics {
            self.turned_to_lyrics()
        } else {
            0.
        };
        let turning = has_lyrics && self.full_view.turn.is_some();
        let places = &self.full_view.cover_places;
        let track = &shown.track;
        let max_side = LARGE_COVER_PX as f32 / window.scale_factor();
        // The cover is in the same place for every song, however long its names are.
        let width = self.window_width - 48.;
        let rem = f32::from(window.rem_size());
        let names_h = (COMPACT_NAMES * rem).ceil();
        let insets = f32::from(self.window_insets.top + self.window_insets.bottom);
        let around = insets
            + COMPACT_TOP_BAR
            + names_h
            + player_height(width.max(240.))
            + COMPACT_PILL
            // The padding and gaps.
            + 4. * rem;
        let large = width
            .min((self.window_height - around).max(160.))
            .min(max_side)
            .floor();

        let line = |text: SharedString, alpha: f32| {
            div()
                .truncate()
                .text_color(with_alpha(TEXT, alpha))
                .child(text)
        };

        let with_cover = (turned < 1. || turning && !self.full_view.lyrics).then(|| {
            div()
                .size_full()
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .id("full-cover")
                                .relative()
                                .flex_none()
                                .size(px(large))
                                .child(note_place(places, |places| &places.large))
                                .when(!turning, |d| {
                                    d.child(self.render_cover_strip(shown, large))
                                        .child(touch_grip(0., Self::grab_cover, cx))
                                })
                                .when(has_lyrics, |d| {
                                    d.cursor_pointer().on_click(
                                        cx.listener(|this, _, _, cx| this.turn_to_lyrics(true, cx)),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .h(px(names_h))
                        .flex()
                        .flex_col()
                        // Shorter ones stay next to the player.
                        .justify_end()
                        .gap_0p5()
                        .opacity((1. - turned / 0.4).max(0.))
                        .child(two_row_title(
                            &track.title,
                            NameLook::title(1.25 * rem, 1.618),
                            width,
                            &self.title_scroll,
                            window,
                        ))
                        .children(track.artist.as_ref().map(|artist| {
                            let look = NameLook::detail(0.875 * rem, 1.618, 0.85);
                            one_row_name(artist, look, width, &self.artist_scroll, window)
                        }))
                        .children(track.album.clone().map(|a| line(a, 0.65).text_xs())),
                )
        });
        let with_lyrics = (has_lyrics && (turned > 0. || self.full_view.lyrics)).then(|| {
            let visible = ((turned - 0.4) / 0.6).clamp(0., 1.);
            let names = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .opacity(visible)
                .child(
                    line(track.title.clone(), 1.)
                        .text_base()
                        .font_weight(gpui::FontWeight::BOLD),
                )
                .children(track.artist.clone().map(|a| line(a, 0.8).text_sm()));
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .id("full-song")
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_3()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.turn_to_lyrics(false, cx)))
                        .child(
                            div()
                                .relative()
                                .flex_none()
                                .size(px(SMALL_COVER))
                                .child(note_place(places, |places| &places.small))
                                // The moving one is drawn in its place.
                                .when(!turning, |d| d.child(cover_square(shown, SMALL_COVER))),
                        )
                        .child(names),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        // They have a margin of their own.
                        .mx(rems(-1.25))
                        .opacity(visible)
                        .children(
                            lyrics
                                .map(|loaded| self.render_lyric_lines(loaded, 0.82, (0., 0.), cx)),
                        ),
                )
        });
        let moving = turning.then(|| {
            let (left, top, side) = places.between(turned);
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .child(stretched_cover(shown, side, drawn_side(side, large)))
        });

        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(note_place(places, |places| &places.area))
            .children(with_cover)
            .children(with_lyrics)
            .children(moving)
    }

    fn render_full_content(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(current) = self.current_track() else {
            return div()
                .relative()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(with_alpha(TEXT, 0.9))
                .child("Nothing playing")
                .into_any_element();
        };
        let Some(shown) = &self.shown_song else {
            // Only for a moment, just after opening.
            return div().into_any_element();
        };
        let track = &shown.track;
        let lyrics = self
            .meta
            .as_ref()
            .filter(|_| track.id == current.id)
            .and_then(|meta| meta.lyrics.as_ref());

        let (w, h) = (self.window_width.max(1.), self.window_height.max(1.));
        let tall = h > w * STACK_NAMES_AT;
        let max_side = LARGE_COVER_PX as f32 / window.scale_factor();
        let margin = (w.min(h) * 0.07).round();
        // Read from further away, so larger than in a window.
        let zoom = (w.min(h) / 900.).clamp(1., 2.);
        let lyrics = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .children(lyrics.map(|loaded| self.render_lyric_lines(loaded, zoom, (0., 0.), cx)));

        let page = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            // On very wide screens, keep the two halves together.
            .max_w(px(h * 1.9))
            .mx_auto()
            .px(px(margin))
            .flex();

        // The cover is in the same place for every song, whether or not there
        // are lyrics and however long the names are.
        if tall {
            // The cover, names and player along the top, then the lyrics.
            let side = (w * 0.3).min(h * 0.25).min(max_side).floor();
            let gap = (margin * 0.6).round();
            let beside = w - 2. * margin - side - gap;
            page.flex_col()
                .pt(px(margin))
                .gap(px((margin * 0.5).round()))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .h(px(side))
                        .items_center()
                        .gap(px(gap))
                        .child(cover_square(shown, side))
                        .child(self.song_names(track, name_sizes(side * 0.15), beside, window)),
                )
                .child(self.render_full_player(w - 2. * margin, cx))
                // Line the text up with the cover above it.
                .child(lyrics.ml(px(-2.5 * BASE_REM * ui_scale())))
        } else {
            let side = (w * 0.36).min(h * 0.55).min(max_side).floor();
            let gap = (side * 0.04).round();
            let sizes = name_sizes(side * 0.065);
            // Room for one line each. A longer title reaches further down.
            let names_h = (sizes.0 + 2. * sizes.1) * NAME_LINE_HEIGHT;
            page.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(gap))
                    .child(cover_square(shown, side))
                    .child(
                        div()
                            .flex_none()
                            .w(px(side))
                            .h(px((names_h + gap + player_height(side)).round()))
                            .flex()
                            .flex_col()
                            .gap(px(gap))
                            .child(
                                self.song_names(track, sizes, side, window)
                                    .min_h(px(names_h.round())),
                            )
                            .child(self.render_full_player(side, cx)),
                    ),
            )
            .child(lyrics)
        }
        .into_any_element()
    }

    /// The seek bar with the times and buttons under it, `width` wide.
    fn render_full_player(&self, width: f32, cx: &mut Context<Self>) -> Div {
        // Grows with the cover.
        let size = |v: f32| player_size(v, width);
        let (seek_bar, left_time, right_time) =
            self.render_seek_bar(seek_bar_size(width), with_alpha(0xffffff, 0.25), cx);
        let accent = palette().accent;
        let mode = |id, glyph, on: bool| {
            let color = if on {
                rgb(accent).into()
            } else {
                with_alpha(TEXT, 0.7)
            };
            glass_button(id, glyph, size(48.), color)
        };
        let tip = |text: &'static str| {
            move |_: &mut Window, cx: &mut App| cx.new(|_| TextTooltip(text.into())).into()
        };
        let (play_icon, play_tip) = if self.is_playing() {
            (Icon::Pause, "Pause (Space)")
        } else {
            (Icon::Play, "Play (Space)")
        };
        let (repeat_icon, repeat_tip) = repeat_look(self.repeat);
        // Between the times instead of under them, where there's little height.
        let raised = if self.sideways_phone() {
            times_size(width) * NAME_LINE_HEIGHT
        } else {
            0.
        };

        div()
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .child(seek_bar.w_full())
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(times_size(width)))
                    .line_height(relative(NAME_LINE_HEIGHT))
                    .text_color(with_alpha(TEXT, 0.75))
                    .child(left_time)
                    .child(
                        div()
                            .id("toggle-remaining-time")
                            .cursor_pointer()
                            .hover(|s| s.text_color(rgb(TEXT)))
                            .child(right_time)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_remaining_time(cx))),
                    ),
            )
            .child(
                div()
                    .mt(px(-raised))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(size(18.)))
                    .child(
                        mode("shuffle", Icon::Shuffle, self.shuffle)
                            .tooltip(tip("Shuffle (S)"))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_shuffle(cx))),
                    )
                    .child(
                        glass_button("prev", Icon::Prev, size(58.), with_alpha(TEXT, 1.))
                            .tooltip(tip("Previous (\u{2190})"))
                            .on_click(cx.listener(|this, _, _, cx| this.prev(cx))),
                    )
                    .child(
                        glass_button("play", play_icon, size(PLAY_BUTTON), with_alpha(TEXT, 1.))
                            .tooltip(tip(play_tip))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_play(cx))),
                    )
                    .child(
                        glass_button("next", Icon::Next, size(58.), with_alpha(TEXT, 1.))
                            .tooltip(tip("Next (\u{2192})"))
                            .on_click(cx.listener(|this, _, _, cx| this.next(cx))),
                    )
                    .child(
                        mode("repeat", repeat_icon, self.repeat != Repeat::Off)
                            .tooltip(tip(repeat_tip))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_repeat(cx))),
                    ),
            )
    }

    /// Title, artist and album under each other, in this width.
    fn song_names(
        &self,
        track: &Track,
        (title_size, detail_size): (f32, f32),
        width: f32,
        window: &Window,
    ) -> Div {
        let detail = |text: &Option<SharedString>, alpha: f32| {
            text.clone().map(|text| {
                div()
                    .truncate()
                    .text_size(px(detail_size))
                    .line_height(relative(NAME_LINE_HEIGHT))
                    .text_color(with_alpha(TEXT, alpha))
                    .child(text)
            })
        };
        div()
            .flex_none()
            .w(px(width))
            .flex()
            .flex_col()
            .child(two_row_title(
                &track.title,
                NameLook::title(title_size, NAME_LINE_HEIGHT),
                width,
                &self.title_scroll,
                window,
            ))
            .children(detail(&track.artist, 0.9))
            .children(detail(&track.album, 0.7))
    }
}

const PLAY_BUTTON: f32 = 84.;

/// Heights on a phone.
const COMPACT_TOP_BAR: f32 = 52.;
const COMPACT_PILL: f32 = 36.;
/// The same held sideways: around everything, and between the cover and the rest.
const SIDEWAYS_EDGE: f32 = 16.;
const SIDEWAYS_MARGIN: f32 = 24.;
const SIDEWAYS_GAP: f32 = 32.;
const SIDEWAYS_MENU: f32 = 40.;
/// How far its buttons reach above their icons.
const SIDEWAYS_MENU_ABOVE: f32 = 11.;
/// How far below the middle the cover and its names are. With a title of one line,
/// it looks like there's the same space above and below them.
const SIDEWAYS_DOWN: f32 = 12.;
/// How far the menu and the player slide as they come and go.
const SIDEWAYS_SLIDE: f32 = 14.;
/// The most of the width that the cover gets.
const SIDEWAYS_COVER: f32 = 0.32;
/// Room for two lines of title and the artist, in rems: their text sizes at their
/// line height, and a gap above.
const SIDEWAYS_NAMES: f32 = (2. * 1.125 + 0.875) * NAME_LINE_HEIGHT + 0.5;
/// Room for two lines of title, the artist and the album, in rems: their text
/// sizes at the usual line height, and the gaps between them.
const COMPACT_NAMES: f32 = (2. * 1.25 + 0.875 + 0.75) * 1.618 + 2. * 0.125;

/// `v` scaled to a full-screen player `width` wide.
fn player_size(v: f32, width: f32) -> f32 {
    (v * (width / 560.).clamp(0.7, 1.4)).round()
}

/// How thick the seek bar is.
fn seek_bar_size(width: f32) -> f32 {
    player_size(6., width)
}

/// Text size of the times under the seek bar.
fn times_size(width: f32) -> f32 {
    player_size(17., width).max(14.)
}

/// Height of a full-screen player `width` wide.
fn player_height(width: f32) -> f32 {
    SLIDER_HEIGHT + times_size(width) * NAME_LINE_HEIGHT + player_size(PLAY_BUTTON, width)
}

/// Text sizes of the title, and of the artist and album under it.
fn name_sizes(title_size: f32) -> (f32, f32) {
    let title_size = title_size.clamp(20., 56.).round();
    (title_size, (title_size * 0.62).max(16.).round())
}

/// A button that lets the moving background through.
fn glass_button(id: &'static str, glyph: Icon, size: f32, color: Hsla) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(CORNER))
        .cursor_pointer()
        .hover(|s| s.bg(with_alpha(0xffffff, 0.12)))
        .child(icon_tinted(glyph, (size * 0.55).round(), color))
}
