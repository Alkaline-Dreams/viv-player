//! The Lyrics page.

use gpui::{AnyElement, Context, ScrollEvent, SharedString, canvas, div, prelude::*, px, relative};

use crate::{
    app::MusicPlayer,
    lyrics::{Lyrics, anim, sweep},
    theme::{TEXT, lerp, ui_scale, with_alpha},
    ui::icons::{Icon, icon_tinted},
};

const LYRIC_ALPHA_UPCOMING: f32 = 0.40;

const LYRIC_ALPHA_SUNG: f32 = 0.24;

const LYRIC_ALPHA_UNSUNG: f32 = 0.55;

const LYRIC_ALPHA_HOVER: f32 = 0.70;

const LYRIC_EDGE_FADE: f32 = 56.;

impl MusicPlayer {
    pub(crate) fn render_lyrics(&self, cx: &mut Context<Self>) -> AnyElement {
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

        let message = |title: &str, hint: &str| {
            div()
                .relative()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1()
                .px_8()
                .text_color(with_alpha(TEXT, 0.85))
                .child(icon_tinted(Icon::Lyrics, 48., with_alpha(TEXT, 0.35)))
                .child(div().h(px(8.)))
                .child(title.to_string())
                .child(
                    div()
                        .text_sm()
                        .text_center()
                        .text_color(with_alpha(TEXT, 0.62))
                        .child(hint.to_string()),
                )
                .into_any_element()
        };

        if self.current.is_none() || (!self.active && self.meta.is_none()) {
            return wrap(message(
                "Nothing playing",
                "Play a track to see its lyrics.",
            ));
        }
        let Some(meta) = &self.meta else {
            return wrap(message("Loading lyrics…", ""));
        };
        let Some(loaded) = &meta.lyrics else {
            return wrap(message(
                "No lyrics found",
                "Put a .lrc or .txt file with the same name next to the track, \
                 or embed lyrics in the file's tags.",
            ));
        };

        let label = match loaded.lyrics {
            Lyrics::Synced(_) => format!("Synced · {}", loaded.source),
            Lyrics::Plain(_) => format!("Unsynced · {}", loaded.source),
        };

        let anim = &self.lyrics_anim;
        // Lines fade out themselves near the top and bottom. A tinted overlay
        // would show as a band against the moving backdrop.
        let fade = LYRIC_EDGE_FADE * ui_scale();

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

        let list = match &loaded.lyrics {
            Lyrics::Synced(lines) => {
                let view_h = anim.scroll.bounds().size.height;
                let current = anim.current();
                let sweep = self.current_sweep();
                let lyric_size = (self.settings.lyrics_size.px() * ui_scale()).round();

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
                            .opacity(anim.line_opacity(i, fade))
                            .cursor_pointer()
                            .when(emphasis < 0.5, |d| {
                                d.hover(|s| s.text_color(with_alpha(TEXT, LYRIC_ALPHA_HOVER)))
                            })
                            .map(|d| {
                                if line.text.is_empty() {
                                    d.child(icon_tinted(
                                        Icon::Music,
                                        lyric_size,
                                        with_alpha(TEXT, lerp(unlit, lit, progress)),
                                    ))
                                } else if progress > 0. && progress < 1. && lit > unlit {
                                    let text: SharedString = line.text.clone().into();
                                    let (unlit, lit) =
                                        (with_alpha(TEXT, unlit), with_alpha(TEXT, lit));
                                    d.child(
                                        div().relative().w_full().child(text.clone()).child(
                                            canvas(
                                                |_, _, _| {},
                                                move |bounds, _, window, cx| {
                                                    sweep::paint_lit(
                                                        &text, progress, unlit, lit, bounds,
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
                                    d.child(line.text.clone())
                                }
                            })
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.seek_to_lyric(time, cx)),
                            )
                    }))
            }
            Lyrics::Plain(lines) => {
                let plain_size = (self.settings.lyrics_size.plain_px() * ui_scale()).round();
                list.py(px(fade))
                    .children(lines.iter().enumerate().map(move |(i, line)| {
                        div()
                            .id(("lyric", i))
                            .w_full()
                            .text_size(px(plain_size))
                            .line_height(relative(1.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(with_alpha(TEXT, 0.85))
                            .opacity(anim.line_opacity(i, fade))
                            .child(if line.is_empty() {
                                " ".to_string()
                            } else {
                                line.clone()
                            })
                    }))
            }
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
                    .child(label)
                    .children(self.render_lyrics_sync_button(cx)),
            )
            .child(div().flex_1().min_h_0().child(list))
            .children(self.render_lyrics_sync_panel(cx))
            .into_any_element();

        wrap(content)
    }
}
