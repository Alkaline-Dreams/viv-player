//! The dialog that asks before a playlist is deleted.

use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px, relative, rgb};

use crate::{
    app::MusicPlayer,
    theme::{ERROR, MUTED, scaled},
    ui::{
        controls::{dialog_backdrop, dialog_card},
        dialogs::Dialog,
        widgets::action_btn,
    },
};

/// The playlist it asks about. It still shows that as it fades out, when the
/// playlist may be gone.
pub(crate) struct PlaylistDeletion {
    ix: usize,
    name: SharedString,
    has_songs: bool,
}

impl MusicPlayer {
    pub(crate) fn ask_to_delete_playlist(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(playlist) = self.library_store.playlists.get(ix) else {
            return;
        };
        let name = match playlist.name.trim() {
            "" => format!("Playlist {}", ix + 1),
            name => name.to_string(),
        };
        self.playlist_deletion = Some(PlaylistDeletion {
            ix,
            name: name.into(),
            has_songs: !playlist.tracks.is_empty(),
        });
        self.context_menu = None;
        cx.notify();
    }

    pub(crate) fn keep_playlist(&mut self, cx: &mut Context<Self>) {
        if self.dismiss(Dialog::PlaylistDeletion) {
            cx.notify();
        }
    }

    pub(crate) fn render_playlist_deletion(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let asked = self.playlist_deletion.as_ref()?;
        let ix = asked.ix;
        let card = dialog_card("playlist-deletion-card", |_, _| {}, cx)
            .w(px(scaled(400.)))
            .max_w(relative(0.9))
            .p_5()
            .gap_2()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_clamp(3)
                    .child(format!("Delete \u{201c}{}\u{201d}?", asked.name)),
            )
            .when(asked.has_songs, |d| {
                d.child(
                    div()
                        .text_sm()
                        .text_color(rgb(MUTED))
                        .child("Its songs stay in your library."),
                )
            })
            .child(
                div()
                    .pt_3()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        action_btn("playlist-keep", None, "Cancel", false)
                            .on_click(cx.listener(|this, _, _, cx| this.keep_playlist(cx))),
                    )
                    .child(
                        action_btn("playlist-delete", None, "Delete", false)
                            .text_color(rgb(ERROR))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                // Only once, however often it's clicked.
                                if this.dismiss(Dialog::PlaylistDeletion) {
                                    this.delete_playlist(ix, cx);
                                }
                            })),
                    ),
            );
        let backdrop = dialog_backdrop("playlist-deletion-backdrop", Self::keep_playlist, cx);
        Some(self.place_dialog(Dialog::PlaylistDeletion, backdrop, card))
    }
}
