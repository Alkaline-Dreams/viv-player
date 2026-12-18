//! Picks the view to draw, and the welcome page for an empty library.

use gpui::{AnyElement, Context, Window, div, prelude::*, px, rgb};

use crate::{
    app::{MusicPlayer, state::NavView},
    library,
    settings::palette,
    theme::{MUTED, TEXT, TRACK_BG},
    ui::{
        icons::{Icon, icon},
        widgets::{action_btn, empty_placeholder},
    },
};

impl MusicPlayer {
    pub(crate) fn render_main_view(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match &self.nav {
            NavView::Songs => self.render_songs_view(false, cx),
            NavView::Favorites => self.render_songs_view(true, cx),
            NavView::Albums => self.render_albums_grid(window, cx),
            NavView::AlbumDetail(key) => self.render_album_detail(key.clone(), cx),
            NavView::Artists => self.render_artists_grid(window, cx),
            NavView::ArtistDetail(key) => self.render_artist_detail(key.clone(), cx),
            NavView::Playlist(ix) => self.render_user_playlist(*ix, cx),
            NavView::Queue => self.render_queue(cx),
            NavView::Lyrics => self.render_lyrics(cx),
        }
    }

    pub(crate) fn render_empty_library(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        if self.scanning_library > 0 {
            return empty_placeholder(
                Icon::Refresh,
                "Scanning your music folders…",
                "Tracks will appear here as soon as they are discovered.",
            );
        }

        let default_music = library::default_music_folder();
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .px_8()
            .text_color(rgb(MUTED))
            .child(icon(Icon::Music, 52., TRACK_BG))
            .child(
                div()
                    .text_base()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(TEXT))
                    .child("Your music library is empty"),
            )
            .child(div().text_sm().text_center().max_w(px(420.)).child(
                "Add your Music folder to browse by Songs, Albums and Artists, \
                         or drag audio files and folders straight into this window.",
            ))
            .child(
                div()
                    .pt_2()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_2p5()
                    .when_some(default_music, |d, music_dir| {
                        let label = format!("Import {}", music_dir.display());
                        d.child(
                            div()
                                .id("empty-import-music")
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_3p5()
                                .py_1p5()
                                .rounded_lg()
                                .bg(rgb(p.accent))
                                .hover(|s| s.bg(rgb(p.hover)))
                                .cursor_pointer()
                                .text_sm()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(0xffffff))
                                .child(icon(Icon::FolderPlus, 16., 0xffffff))
                                .child(label)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.add_library_folder(music_dir.clone(), cx);
                                })),
                        )
                    })
                    .child(
                        action_btn("empty-choose-folder", Icon::Folder, "Choose folder…", false)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.prompt_add_library_folder(cx)),
                            ),
                    )
                    .child(
                        action_btn("empty-add-files", Icon::FilePlus, "Add files…", false)
                            .on_click(cx.listener(|this, _, _, cx| this.prompt_add(false, cx))),
                    ),
            )
            .into_any_element()
    }
}
