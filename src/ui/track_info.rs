//! The Track Info dialog.

use gpui::{
    AnyElement, ClipboardItem, Context, Div, Hsla, MouseButton, ObjectFit, ScrollEvent, deferred,
    div, prelude::*, px, relative, rgb,
};

use crate::{
    app::{MusicPlayer, state::InfoModalState},
    format::{format_bytes, format_time},
    settings::palette,
    theme::{BG, BUTTON, BUTTON_HOVER, DIM, MUTED, PANEL, TEXT, TRACK_BG, with_alpha},
    ui::{
        decoded_images::art,
        icons::{Icon, icon},
        widgets::action_btn,
    },
};

fn info_section(title: &'static str) -> Div {
    div()
        .pt_2()
        .pb_0p5()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(palette().accent))
        .child(title.to_uppercase())
}

impl MusicPlayer {
    /// Track Info modal showing tags, codec, bitrate, sample rate, bit depth,
    /// channels, file size, and file path.
    pub(crate) fn render_track_info(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let modal = self.info_modal.as_ref()?;
        let p = palette();

        let title_bar = div()
            .flex()
            .items_center()
            .justify_between()
            .pb_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon(Icon::Info, 18., p.accent))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Track Info"),
                    ),
            )
            .child(
                div()
                    .id("info-done")
                    .flex()
                    .items_center()
                    .h(px(28.))
                    .px_3()
                    .rounded_md()
                    .text_sm()
                    .cursor_pointer()
                    .bg(rgb(BUTTON))
                    .hover(|s| s.bg(rgb(BUTTON_HOVER)))
                    .child("Done")
                    .on_click(cx.listener(|this, _, _, cx| this.close_track_info(cx))),
            );

        let content: AnyElement = match modal {
            InfoModalState::Loading(path) => div()
                .py_8()
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .text_color(rgb(MUTED))
                .child(div().text_sm().child("Reading audio metadata…"))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(DIM))
                        .truncate()
                        .max_w(px(440.))
                        .child(path.display().to_string()),
                )
                .into_any_element(),
            InfoModalState::Ready(info) => {
                let bitrate = info
                    .audio_bitrate_kbps
                    .or(info.overall_bitrate_kbps)
                    .map(|b| format!("{b} kbps"))
                    .unwrap_or_else(|| "—".into());
                let sample_rate = info
                    .sample_rate_hz
                    .map(|r| {
                        if r % 1000 == 0 {
                            format!("{} kHz", r / 1000)
                        } else {
                            format!("{:.1} kHz", r as f32 / 1000.)
                        }
                    })
                    .unwrap_or_else(|| "—".into());
                let bit_depth = info
                    .bit_depth
                    .map(|b| format!("{b}-bit"))
                    .unwrap_or_else(|| "—".into());
                let channels = info
                    .channels
                    .map(|c| match c {
                        1 => "Mono (1 ch)".into(),
                        2 => "Stereo (2 ch)".into(),
                        n => format!("{n} channels"),
                    })
                    .unwrap_or_else(|| "—".into());
                let duration = info.duration.map(format_time).unwrap_or_else(|| "—".into());
                let file_size = info
                    .file_size_bytes
                    .map(format_bytes)
                    .unwrap_or_else(|| "—".into());

                let track_pos = match (info.track_number, info.track_total) {
                    (Some(n), Some(t)) => Some(format!("{n} of {t}")),
                    (Some(n), None) => Some(format!("{n}")),
                    _ => None,
                };
                let disc_pos = match (info.disc_number, info.disc_total) {
                    (Some(n), Some(t)) => Some(format!("{n} of {t}")),
                    (Some(n), None) => Some(format!("{n}")),
                    _ => None,
                };
                let subtitle = match (&info.artist, &info.album) {
                    (Some(a), Some(al)) => format!("{a} — {al}"),
                    (Some(one), None) | (None, Some(one)) => one.clone(),
                    (None, None) => String::new(),
                };

                let reveal_path = info.path.clone();
                let copy_path = info.path.clone();
                let edit_path = info.path.clone();

                let spec_card = |label: &'static str, value: String| {
                    div()
                        .w(px(154.))
                        .p_2p5()
                        .rounded_lg()
                        .bg(rgb(BG))
                        .border_1()
                        .border_color(with_alpha(TRACK_BG, 0.8))
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(div().text_xs().text_color(rgb(MUTED)).child(label))
                        .child(
                            div()
                                .text_sm()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .truncate()
                                .child(value),
                        )
                };

                let meta_row = |label: &'static str, value: String| {
                    div()
                        .flex()
                        .items_baseline()
                        .justify_between()
                        .gap_4()
                        .py_1p5()
                        .border_b_1()
                        .border_color(Hsla::from(rgb(TRACK_BG)))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .flex_none()
                                .child(label),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_right()
                                .min_w_0()
                                .truncate()
                                .child(value),
                        )
                };

                let hero =
                    div()
                        .flex()
                        .items_center()
                        .gap_4()
                        .pb_3()
                        .child(
                            div()
                                .size(px(88.))
                                .flex_none()
                                .rounded_lg()
                                .overflow_hidden()
                                .map(|d| match info.art.clone() {
                                    Some(cover) => d.child(
                                        art(cover)
                                            .size_full()
                                            .rounded_lg()
                                            .object_fit(ObjectFit::Cover),
                                    ),
                                    None => d
                                        .bg(rgb(TRACK_BG))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(icon(Icon::Music, 34., DIM)),
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(info.title.clone()),
                                )
                                .when(!subtitle.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .text_sm()
                                            .text_color(rgb(MUTED))
                                            .truncate()
                                            .child(subtitle),
                                    )
                                })
                                .child(div().pt_0p5().text_xs().text_color(rgb(p.accent)).child(
                                    format!("{} · {} · {}", info.codec, bitrate, sample_rate),
                                )),
                        );

                let audio_grid = div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(spec_card("Codec", info.codec.clone()))
                    .child(spec_card("Bitrate", bitrate))
                    .child(spec_card("Sample Rate", sample_rate))
                    .child(spec_card("Bit Depth", bit_depth))
                    .child(spec_card("Channels", channels))
                    .child(spec_card("Duration", duration));

                let mut tags_block = div()
                    .flex()
                    .flex_col()
                    .child(meta_row("Title", info.title.clone()))
                    .when_some(info.artist.clone(), |d, v| d.child(meta_row("Artist", v)));
                if info.album_artist.is_some() && info.album_artist != info.artist {
                    tags_block = tags_block.child(meta_row(
                        "Album Artist",
                        info.album_artist.clone().unwrap_or_default(),
                    ));
                }
                tags_block = tags_block
                    .when_some(info.album.clone(), |d, v| d.child(meta_row("Album", v)))
                    .when_some(track_pos, |d, v| d.child(meta_row("Track", v)))
                    .when_some(disc_pos, |d, v| d.child(meta_row("Disc", v)))
                    .when_some(info.year, |d, y| d.child(meta_row("Year", y.to_string())))
                    .when_some(info.genre.clone(), |d, v| d.child(meta_row("Genre", v)))
                    .child(meta_row(
                        "Lyrics",
                        info.lyrics_source.clone().unwrap_or_else(|| "None".into()),
                    ));

                let file_block = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(meta_row("File Size", file_size))
                    .child(
                        div()
                            .p_2p5()
                            .rounded_lg()
                            .bg(rgb(BG))
                            .border_1()
                            .border_color(Hsla::from(rgb(TRACK_BG)))
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(info.path.display().to_string()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(action_btn("info-edit", Icon::Edit, "Edit", false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.open_tag_editor(edit_path.clone(), cx);
                                }),
                            ))
                            .child(
                                action_btn("info-reveal", Icon::Folder, "Show in folder", false)
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.reveal_path(&reveal_path);
                                    })),
                            )
                            .child(
                                action_btn("info-copy", Icon::Copy, "Copy path", false).on_click(
                                    cx.listener(move |_, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_path.display().to_string(),
                                        ));
                                    }),
                                ),
                            ),
                    );

                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(hero)
                    .child(info_section("Audio"))
                    .child(audio_grid)
                    .child(info_section("Tags"))
                    .child(tags_block)
                    .child(info_section("File"))
                    .child(file_block)
                    .into_any_element()
            }
        };

        let card = div()
            .id("track-info-card")
            .occlude()
            .w(px(580.))
            .max_h(relative(0.88))
            .overflow_y_scroll()
            .track_scroll(&self.info_smooth.handle)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                this.info_smooth.on_scroll(ev.delta.precise());
                cx.notify();
            }))
            .flex()
            .flex_col()
            .p_5()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .rounded_xl()
            .shadow_lg()
            .text_color(rgb(TEXT))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(title_bar)
            .child(content);

        Some(
            deferred(
                div()
                    .id("track-info-backdrop")
                    .occlude()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(with_alpha(0x000000, 0.55))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.close_track_info(cx)),
                    )
                    .child(card),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}
