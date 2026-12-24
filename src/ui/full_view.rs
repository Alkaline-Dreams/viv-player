//! The full-screen view: the cover, song and player beside the lyrics, over a
//! background drawn at the screen's own resolution.

use gpui::{
    AnyElement, App, Context, Div, Hsla, SharedString, Stateful, Window, div, prelude::*, px,
    relative, rgb,
};

use crate::{
    app::{MusicPlayer, state::Track},
    audio::playback::Repeat,
    settings::palette,
    tags::metadata::LARGE_COVER_PX,
    theme::{BASE_REM, CORNER, TEXT, ui_scale, with_alpha},
    ui::{
        icons::{Icon, icon_tinted},
        lyrics_view::{NAME_LINE_HEIGHT, STACK_NAMES_AT, cover_square},
        scrolling_title::two_row_title,
        widgets::{SLIDER_HEIGHT, TextTooltip, repeat_look},
    },
};

impl MusicPlayer {
    pub(crate) fn render_full_view(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let pointer = self.buttons_opacity();
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(self.lyrics_bg.place(true))
            .child(self.render_full_content(window, cx))
            .when(pointer > 0., |d| {
                d.child(
                    glass_button(
                        "leave-full-view",
                        Icon::ExitFullScreen,
                        48.,
                        with_alpha(TEXT, 0.9),
                    )
                    .absolute()
                    .top_5()
                    .right_5()
                    .opacity(pointer)
                    .tooltip(|_, cx| {
                        cx.new(|_| TextTooltip("Leave full screen (Esc)".into()))
                            .into()
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_full_view(cx))),
                )
            })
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

        let screen = window.viewport_size();
        let (w, h) = (f32::from(screen.width), f32::from(screen.height));
        let tall = h > w * STACK_NAMES_AT;
        let max_side = LARGE_COVER_PX as f32 / window.scale_factor();
        let margin = (w.min(h) * 0.07).round();
        // Read from further away, so larger than in a window.
        let zoom = (w.min(h) / 900.).clamp(1., 2.);
        let lyrics = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .children(lyrics.map(|loaded| self.render_lyric_lines(loaded, zoom, cx)));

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
            self.render_seek_bar(size(6.), with_alpha(0xffffff, 0.25), cx);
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
                title_size,
                width,
                &self.title_scroll,
                window,
            ))
            .children(detail(&track.artist, 0.9))
            .children(detail(&track.album, 0.7))
    }
}

const PLAY_BUTTON: f32 = 84.;

/// `v` scaled to a full-screen player `width` wide.
fn player_size(v: f32, width: f32) -> f32 {
    (v * (width / 560.).clamp(0.7, 1.4)).round()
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
