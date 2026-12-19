//! The Lyrics page.

use std::sync::Arc;

use gpui::{
    AnyElement, Context, Div, Image, ObjectFit, ScrollEvent, SharedString, Stateful, Window,
    canvas, div, prelude::*, px, relative,
};

use crate::{
    app::MusicPlayer,
    lyrics::{
        LoadedLyrics, Lyrics, anim,
        sweep::{self, EdgeFade},
    },
    tags::metadata::LARGE_COVER_PX,
    theme::{CORNER, TEXT, lerp, ui_scale, with_alpha},
    ui::{
        decoded_images::large_art,
        icons::{Icon, icon_tinted},
    },
};

/// The cover at `side` pixels, or a music note if there is none.
pub(crate) fn cover_square(cover: Option<Arc<Image>>, side: f32) -> Div {
    let square = div().size(px(side)).flex_none().rounded(px(CORNER));
    match cover {
        Some(cover) => square.child(
            large_art(cover)
                .size_full()
                .object_fit(ObjectFit::Contain)
                .rounded(px(CORNER)),
        ),
        None => square
            .flex()
            .items_center()
            .justify_center()
            .bg(with_alpha(0x000000, 0.25))
            .child(icon_tinted(Icon::Music, side * 0.3, with_alpha(TEXT, 0.5))),
    }
}

/// A lyric whose rows fade near the edges of the view.
fn fading_text(text: SharedString, fade: EdgeFade) -> Div {
    div()
        .relative()
        .w_full()
        // Takes up the room; the rows are painted over it.
        .child(div().opacity(0.).child(text.clone()))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| {
                    sweep::paint_faded(&text, fade, bounds, window, cx);
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
}

const LYRIC_ALPHA_UPCOMING: f32 = 0.40;

const LYRIC_ALPHA_SUNG: f32 = 0.24;

const LYRIC_ALPHA_UNSUNG: f32 = 0.55;

const LYRIC_ALPHA_HOVER: f32 = 0.70;

/// Height of the fade at the top and bottom, in text sizes: about two lines, so
/// that the last line fades most and its neighbor slightly.
const SYNCED_FADE: f32 = 4.;
const PLAIN_FADE: f32 = 3.;
/// Most of the view's height that each fade gets, to keep the middle clear.
const MAX_FADE: f32 = 0.3;

/// For songs without lyrics: how many times taller than wide the view has to be
/// for the names to go under the cover instead of beside it.
pub(crate) const STACK_NAMES_AT: f32 = 1.2;

/// Any less and the tails of letters like y and g are cut off.
pub(crate) const NAME_LINE_HEIGHT: f32 = 1.4;

impl MusicPlayer {
    pub(crate) fn render_lyrics(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let backdrop = self.lyrics_bg.render();
        let wrap = |content: AnyElement| {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(backdrop)
                .child(content)
                .into_any_element()
        };

        if self.current.is_none() || (!self.active && self.meta.is_none()) {
            return wrap(
                div()
                    .relative()
                    .px_10()
                    .py_8()
                    .text_color(with_alpha(TEXT, 0.9))
                    .child("Nothing playing")
                    .into_any_element(),
            );
        }
        let Some(meta) = &self.meta else {
            // Only for a moment, so a message would just flash by.
            return wrap(div().into_any_element());
        };
        let Some(loaded) = &meta.lyrics else {
            return wrap(self.render_now_playing(meta.large_art.clone(), window));
        };

        let content = div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_3()
                    .px_4()
                    .pt_2()
                    .text_xs()
                    .text_color(with_alpha(TEXT, 0.55))
                    .child(loaded.describe())
                    .children(self.render_lyrics_sync_button(cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_lyric_lines(loaded, 1., cx)),
            )
            .children(self.render_lyrics_sync_panel(cx))
            .into_any_element();

        wrap(content)
    }

    /// The scrolling lyrics. Their text is `zoom` times the usual size.
    pub(crate) fn render_lyric_lines(
        &self,
        loaded: &LoadedLyrics,
        zoom: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let anim = &self.lyrics_anim;
        // Lines fade out themselves near the top and bottom. A tinted overlay
        // would show as a band against the moving backdrop.
        let view = anim.scroll.bounds();
        let edges = |height: f32| EdgeFade {
            view,
            height: height.min(f32::from(view.size.height) * MAX_FADE),
        };

        let list = div()
            .id("lyrics")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&anim.scroll)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                this.lyrics_anim.release_scroll();
                this.lyrics_smooth.on_scroll(ev.delta.precise());
                cx.notify();
            }))
            .flex()
            .flex_col()
            .px_10();

        match &loaded.lyrics {
            Lyrics::Synced(lines) => {
                let view_h = view.size.height;
                let current = anim.current();
                let sweep = self.current_sweep();
                let lyric_size = (self.settings.lyrics_size.px() * ui_scale() * zoom).round();
                let edges = edges(lyric_size * SYNCED_FADE);

                list.pt(view_h * anim::ANCHOR)
                    .pb(view_h * (1. - anim::ANCHOR))
                    .children(lines.iter().enumerate().map(|(i, line)| {
                        let rest = if current.is_some_and(|c| i < c) {
                            LYRIC_ALPHA_SUNG
                        } else {
                            LYRIC_ALPHA_UPCOMING
                        };
                        let emphasis = anim.emphasis(i);
                        let progress = match current {
                            Some(c) if i < c => 1.,
                            Some(c) if i == c => sweep.unwrap_or(1.),
                            _ => 0.,
                        };
                        let lit = lerp(rest, 1.0, emphasis);
                        let unlit = lerp(rest, LYRIC_ALPHA_UNSUNG, emphasis);
                        let base = if progress >= 1. { lit } else { unlit };
                        let time = line.time;

                        div()
                            .id(("lyric", i))
                            .w_full()
                            .py(px((lyric_size * 0.4).round()))
                            .text_size(px(lyric_size))
                            .line_height(relative(1.3))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(with_alpha(TEXT, base))
                            .cursor_pointer()
                            .when(emphasis < 0.5, |d| {
                                d.hover(|s| s.text_color(with_alpha(TEXT, LYRIC_ALPHA_HOVER)))
                            })
                            .map(|d| {
                                if line.text.is_empty() {
                                    d.opacity(anim.line_opacity(i, edges.height)).child(
                                        icon_tinted(
                                            Icon::Music,
                                            lyric_size,
                                            with_alpha(TEXT, lerp(unlit, lit, progress)),
                                        ),
                                    )
                                } else if progress > 0. && progress < 1. && lit > unlit {
                                    let text: SharedString = line.text.clone().into();
                                    let colors = (with_alpha(TEXT, unlit), with_alpha(TEXT, lit));
                                    d.child(
                                        fading_text(text.clone(), edges).child(
                                            canvas(
                                                |_, _, _| {},
                                                move |bounds, _, window, cx| {
                                                    sweep::paint_lit(
                                                        &text, progress, colors, edges, bounds,
                                                        window, cx,
                                                    );
                                                },
                                            )
                                            .absolute()
                                            .top_0()
                                            .left_0()
                                            .size_full(),
                                        ),
                                    )
                                } else {
                                    d.child(fading_text(line.text.clone().into(), edges))
                                }
                            })
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.seek_to_lyric(time, cx)),
                            )
                    }))
            }
            Lyrics::Plain(lines) => {
                let plain_size = (self.settings.lyrics_size.plain_px() * ui_scale() * zoom).round();
                let edges = edges(plain_size * PLAIN_FADE);
                list.py(px(edges.height))
                    .children(lines.iter().enumerate().map(|(i, line)| {
                        div()
                            .id(("lyric", i))
                            .w_full()
                            .text_size(px(plain_size))
                            .line_height(relative(1.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(with_alpha(TEXT, 0.85))
                            .child(fading_text(
                                if line.is_empty() {
                                    " ".into()
                                } else {
                                    line.clone().into()
                                },
                                edges,
                            ))
                    }))
            }
        }
    }

    /// The cover with the song's title, artist and album to its right, or under
    /// it in a tall window. For songs without lyrics.
    pub(crate) fn render_now_playing(
        &self,
        cover: Option<Arc<Image>>,
        window: &Window,
    ) -> AnyElement {
        let view = self.lyrics_bg.view_size();
        let Some(track) = self.current.and_then(|ix| self.tracks.get(ix)) else {
            return div().into_any_element();
        };
        let scale = ui_scale();
        let margin = (40. * scale).round();
        let gap = (36. * scale).round();

        let (view_w, view_h) = (f32::from(view.width), f32::from(view.height));
        let stacked = view_h > view_w * STACK_NAMES_AT;
        // Never drawn with more pixels than it has been loaded with.
        let max_side = LARGE_COVER_PX as f32 / window.scale_factor();

        // Beside the cover, the names get about half the width.
        let room_w = view_w - 2. * margin - if stacked { 0. } else { gap };
        let room_h = view_h - 2. * margin;
        let widest = if stacked { room_w } else { room_w * 0.54 };
        let side = widest.min(room_h).min(max_side);
        // The names grow with the cover.
        let title_size = (side * 0.075).clamp(22. * scale, 44. * scale).round();
        let detail_size = (title_size * 0.6).max(16. * scale).round();
        let line_gap = (detail_size * 0.2).round();
        let (title_lines, detail_lines) = if stacked { (2, 1) } else { (4, 2) };
        // Under the cover, they need their height kept free.
        let side = if stacked {
            let names_h = 2. * title_size * NAME_LINE_HEIGHT
                + 2. * (detail_size * NAME_LINE_HEIGHT + line_gap);
            side.min(room_h - gap - names_h)
        } else {
            side
        }
        .floor();
        if side <= 0. {
            return div().into_any_element();
        }
        let detail = |text: &Option<SharedString>, alpha: f32| {
            text.clone().map(|text| {
                div()
                    .line_clamp(detail_lines)
                    .text_size(px(detail_size))
                    .line_height(relative(NAME_LINE_HEIGHT))
                    .text_color(with_alpha(TEXT, alpha))
                    .child(text)
            })
        };
        let names = div()
            .max_w(px(if stacked { room_w } else { room_w - side }))
            .flex()
            .flex_col()
            .gap(px(line_gap))
            .when(stacked, gpui::Styled::text_center)
            .child(
                div()
                    .line_clamp(title_lines)
                    .text_size(px(title_size))
                    .line_height(relative(NAME_LINE_HEIGHT))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(with_alpha(TEXT, 1.))
                    .child(track.title.clone()),
            )
            .children(detail(&track.artist, 0.9))
            .children(detail(&track.album, 0.7));

        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .when(stacked, gpui::Styled::flex_col)
            .items_center()
            .justify_center()
            .gap(px(gap))
            .child(cover_square(cover, side))
            .child(names)
            .into_any_element()
    }
}
