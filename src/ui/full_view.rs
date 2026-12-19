//! The full-screen view: the cover, song and player beside the lyrics, over a
//! background drawn at the screen's own resolution.

use gpui::{
    AnyElement, App, Context, Div, FontWeight, Hsla, SharedString, Stateful, Window, div,
    prelude::*, px, relative, rgb,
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
        widgets::TextTooltip,
    },
};

impl MusicPlayer {
    pub(crate) fn render_full_view(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let pointer = self.leave_button_opacity();
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(self.lyrics_bg.render())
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
        let Some(track) = self.current.and_then(|ix| self.tracks.get(ix)) else {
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
        // The small cover fills in for the moment the large one takes to load.
        let cover = match &self.meta {
            Some(meta) => meta.large_art.clone(),
            None => track.thumb.clone(),
        };
        let lyrics = self.meta.as_ref().and_then(|meta| meta.lyrics.as_ref());
        // Until it's known, assume there are some.
        let has_lyrics = self.meta.is_none() || lyrics.is_some();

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
        // The cover with the player under it, and `names` in between if any.
        let cover_and_player = |side: f32, names: Option<Div>, cx: &mut Context<Self>| {
            div()
                .flex_none()
                .w(px(side))
                .flex()
                .flex_col()
                .gap(px((side * 0.04).round()))
                .child(cover_square(cover.clone(), side))
                .children(names)
                .child(self.render_full_player(side, cx))
        };

        match (tall, has_lyrics) {
            (false, true) => {
                let side = (w * 0.36).min(h * 0.55).min(max_side).floor();
                let names = song_names(track, side * 0.065);
                page.child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(cover_and_player(side, Some(names), cx)),
                )
                .child(lyrics)
            }
            (false, false) => {
                let side = (w * 0.45).min(h * 0.66).min(max_side).floor();
                page.items_center()
                    .justify_center()
                    .gap(px(margin))
                    .child(cover_and_player(side, None, cx))
                    .child(song_names(track, side * 0.075))
            }
            (true, true) => {
                // The cover, names and player along the top, then the lyrics.
                let side = (w * 0.3).min(h * 0.25).min(max_side).floor();
                page.flex_col()
                    .pt(px(margin))
                    .gap(px((margin * 0.5).round()))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px((margin * 0.6).round()))
                            .child(cover_square(cover.clone(), side))
                            .child(song_names(track, side * 0.15).flex_1()),
                    )
                    .child(self.render_full_player(w - 2. * margin, cx))
                    // Line the text up with the cover above it.
                    .child(lyrics.ml(px(-2.5 * BASE_REM * ui_scale())))
            }
            (true, false) => {
                let side = (w - 2. * margin).min(h * 0.6).min(max_side).floor();
                let names = song_names(track, side * 0.065).text_center();
                page.items_center()
                    .justify_center()
                    .child(cover_and_player(side, Some(names), cx))
            }
        }
        .into_any_element()
    }

    /// The seek bar with the times and buttons under it, `width` wide.
    fn render_full_player(&self, width: f32, cx: &mut Context<Self>) -> Div {
        // Grows with the cover.
        let size = |v: f32| (v * (width / 560.).clamp(0.7, 1.4)).round();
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
        let (repeat_icon, repeating) = match self.repeat {
            Repeat::One => (Icon::RepeatOne, true),
            _ => (Icon::Repeat, false),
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
                    .text_size(px(size(17.).max(14.)))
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
                        glass_button("play", play_icon, size(84.), with_alpha(TEXT, 1.))
                            .tooltip(tip(play_tip))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_play(cx))),
                    )
                    .child(
                        glass_button("next", Icon::Next, size(58.), with_alpha(TEXT, 1.))
                            .tooltip(tip("Next (\u{2192})"))
                            .on_click(cx.listener(|this, _, _, cx| this.next(cx))),
                    )
                    .child(
                        mode("repeat", repeat_icon, repeating)
                            .tooltip(tip("Repeat this song (R)"))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_repeat(cx))),
                    ),
            )
    }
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
/// Title, artist and album under each other.
fn song_names(track: &Track, title_size: f32) -> Div {
    let title_size = title_size.clamp(20., 56.).round();
    let detail_size = (title_size * 0.62).max(16.).round();
    let detail = |text: &Option<SharedString>, alpha: f32| {
        text.clone().map(|text| {
            div()
                .line_clamp(2)
                .text_size(px(detail_size))
                .line_height(relative(NAME_LINE_HEIGHT))
                .text_color(with_alpha(TEXT, alpha))
                .child(text)
        })
    };
    div()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            div()
                .line_clamp(2)
                .text_size(px(title_size))
                .line_height(relative(NAME_LINE_HEIGHT))
                .font_weight(FontWeight::BOLD)
                .text_color(with_alpha(TEXT, 1.))
                .child(track.title.clone()),
        )
        .children(detail(&track.artist, 0.9))
        .children(detail(&track.album, 0.7))
}
