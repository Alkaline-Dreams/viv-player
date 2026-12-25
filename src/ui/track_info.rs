//! The song info dialog.

use gpui::{
    AnyElement, ClipboardItem, Context, Div, ScrollEvent, SharedString, div, prelude::*, px,
    relative, rgb,
};

use crate::{
    app::{MusicPlayer, state::InfoModalState},
    files::file_title,
    format::{format_bytes, format_time},
    theme::{MUTED, scaled},
    ui::{
        albums::cover_tile,
        controls::{close_btn, dialog_backdrop, dialog_card},
        dialogs::Dialog,
        icons::Icon,
        widgets::action_btn,
    },
};
/// One fact about the song: its name in a fixed column, then the value.
fn fact(label: &'static str, value: impl Into<SharedString>, label_w: f32) -> Div {
    div()
        .flex()
        .items_start()
        .gap_3()
        .text_sm()
        .child(
            div()
                .w(px(scaled(label_w)))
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

        let compact = self.compact_layout();
        let label_w = if compact { 88. } else { 120. };
        let close = close_btn("info-close", 30.)
            .mr(px(scaled(-7.)))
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
                .child(close)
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
                            .filter_map(|(label, value)| Some(fact(label, value?, label_w))),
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
                    .child(cover_tile(
                        info.art.clone(),
                        scaled(if compact { 68. } else { 96. }),
                        Icon::Music,
                    ))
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
                    .child(close);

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
                        action_btn("info-reveal", None, "Show in folder", false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.show_in_folder(&reveal_path, cx);
                            }),
                        ),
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
        let card = dialog_card("track-info-card", |_, _| {}, cx)
            .w(px(scaled(580.)))
            .max_w(relative(0.94))
            .max_h(relative(0.88))
            .overflow_y_scroll()
            .track_scroll(&self.info_smooth.handle)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                this.info_smooth.on_scroll(ev.delta.precise());
                cx.notify();
            }))
            .map(|d| if compact { d.p_4() } else { d.p_5() })
            .child(content);

        let backdrop = dialog_backdrop("track-info-backdrop", Self::close_track_info, cx);
        Some(self.place_dialog(Dialog::TrackInfo, backdrop, card))
    }
}
