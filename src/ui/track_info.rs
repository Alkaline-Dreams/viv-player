//! The song info dialog.

use gpui::{
    AnyElement, ClipboardItem, Context, Div, Hsla, MouseButton, ScrollEvent, SharedString,
    deferred, div, prelude::*, px, relative, rgb,
};

use crate::{
    app::{MusicPlayer, state::InfoModalState},
    files::file_title,
    format::{format_bytes, format_time},
    theme::{CORNER, MUTED, PANEL, TEXT, TRACK_BG, scaled, with_alpha},
    ui::{albums::cover_tile, icons::Icon, settings_view::pill, widgets::action_btn},
};
/// One fact about the song: its name in a fixed column, then the value.
fn fact(label: &'static str, value: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_start()
        .gap_3()
        .text_sm()
        .child(
            div()
                .w(px(scaled(120.)))
                .flex_none()
                .text_color(rgb(MUTED))
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(value.into()))
}
impl MusicPlayer {
    /// What the file is and what its tags say.
    pub(crate) fn render_track_info(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let modal = self.info_modal.as_ref()?;

        let done = pill("info-done", "Done", false)
            .flex_none()
            .on_click(cx.listener(|this, _, _, cx| this.close_track_info(cx)));

        let content: AnyElement = match modal {
            InfoModalState::Loading(path) => div()
                .flex()
                .items_center()
                .justify_between()
                .gap_4()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .text_color(rgb(MUTED))
                        .child(format!("Reading {}", file_title(path))),
                )
                .child(done)
                .into_any_element(),
            InfoModalState::Ready(info) => {
                let of = |n: Option<u32>, total: Option<u32>| match (n, total) {
                    (Some(n), Some(t)) => Some(format!("{n} of {t}")),
                    (Some(n), None) => Some(n.to_string()),
                    (None, _) => None,
                };
                let sample_rate = info.sample_rate_hz.map(|r| {
                    if r % 1000 == 0 {
                        format!("{} kHz", r / 1000)
                    } else {
                        format!("{:.1} kHz", r as f32 / 1000.)
                    }
                });
                let channels = info.channels.map(|c| match c {
                    1 => "Mono".to_string(),
                    2 => "Stereo".to_string(),
                    n => format!("{n} channels"),
                });
                let bitrate = info.audio_bitrate_kbps.or(info.overall_bitrate_kbps);
                let album_artist = info
                    .album_artist
                    .clone()
                    .filter(|a| Some(a) != info.artist.as_ref());

                // Only what's known gets a line.
                let facts = |rows: Vec<(&'static str, Option<String>)>| {
                    div().flex().flex_col().gap_1().children(
                        rows.into_iter()
                            .filter_map(|(label, value)| Some(fact(label, value?))),
                    )
                };
                let tags = facts(vec![
                    ("Album artist", album_artist),
                    ("Track", of(info.track_number, info.track_total)),
                    ("Disc", of(info.disc_number, info.disc_total)),
                    ("Year", info.year.map(|y| y.to_string())),
                    ("Genre", info.genre.clone()),
                    (
                        "Lyrics",
                        Some(info.lyrics_source.clone().unwrap_or_else(|| "None".into())),
                    ),
                ]);
                let audio = facts(vec![
                    ("Format", Some(info.codec.clone())),
                    ("Bitrate", bitrate.map(|b| format!("{b} kbps"))),
                    ("Sample rate", sample_rate),
                    ("Bit depth", info.bit_depth.map(|b| format!("{b}-bit"))),
                    ("Channels", channels),
                    ("Length", info.duration.map(format_time)),
                    ("Size", info.file_size_bytes.map(format_bytes)),
                    ("File", Some(info.path.display().to_string())),
                ]);

                let reveal_path = info.path.clone();
                let copy_path = info.path.clone();
                let edit_path = info.path.clone();

                let heading = div()
                    .flex()
                    .items_start()
                    .gap_4()
                    .child(cover_tile(info.art.clone(), scaled(96.), Icon::Music))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(info.title.clone()),
                            )
                            .children([&info.artist, &info.album].into_iter().flatten().map(
                                |line| {
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .text_color(rgb(MUTED))
                                        .child(line.clone())
                                },
                            )),
                    )
                    .child(done);

                let buttons = div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        action_btn("info-edit", None, "Edit tags", false).on_click(cx.listener(
                            move |this, _, _, cx| this.open_tag_editor(edit_path.clone(), cx),
                        )),
                    )
                    .child(
                        action_btn("info-reveal", None, "Show in folder", false)
                            .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&reveal_path))),
                    )
                    .child(action_btn("info-copy", None, "Copy path", false).on_click(
                        cx.listener(move |_, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                copy_path.display().to_string(),
                            ));
                        }),
                    ));

                div()
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(heading)
                    .child(buttons)
                    .child(tags)
                    .child(audio)
                    .into_any_element()
            }
        };
        let card = div()
            .id("track-info-card")
            .occlude()
            .w(px(scaled(580.)))
            .max_w(relative(0.94))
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
            .rounded(px(CORNER))
            .shadow_lg()
            .text_color(rgb(TEXT))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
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
