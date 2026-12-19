//! Picks the view to draw, and the welcome page for an empty library.

use gpui::{AnyElement, Context, Window, div, prelude::*, rgb};

use crate::{
    app::{MusicPlayer, state::NavView},
    library,
    theme::MUTED,
    ui::widgets::{action_btn, empty_placeholder},
};
impl MusicPlayer {
    pub(crate) fn render_main_view(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match &self.nav {
            NavView::Songs => self.render_songs_view(false, cx),
            NavView::Favorites => self.render_songs_view(true, cx),
            NavView::Albums => self.render_albums_grid(window, cx),
            NavView::AlbumDetail(key) => self.render_album_detail(key.clone(), cx),
            NavView::Artists => self.render_artists_grid(window, cx),
            NavView::ArtistDetail(key) => self.render_artist_detail(key.clone(), window, cx),
            NavView::Genres => self.render_genres_grid(window, cx),
            NavView::GenreDetail(key) => self.render_genre_detail(key.clone(), cx),
            NavView::Years => self.render_years_grid(window, cx),
            NavView::YearDetail(year) => self.render_year_detail(*year, cx),
            NavView::Playlist(ix) => self.render_user_playlist(*ix, cx),
            NavView::Queue => self.render_queue(cx),
            NavView::Lyrics => self.render_lyrics(window, cx),
        }
    }

    pub(crate) fn render_empty_library(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.scanning_library > 0 {
            return empty_placeholder("Scanning your music folders…", "");
        }

        div()
            .flex_1()
            .flex()
            .flex_col()
            .gap_1()
            .px_6()
            .py_5()
            .child("No music yet")
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .child("Add a folder, or drop one into this window."),
            )
            .child(
                div()
                    .pt_3()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .when_some(library::default_music_folder(), |d, music_dir| {
                        let label = format!("Add {}", music_dir.display());
                        d.child(
                            action_btn("empty-import-music", None, label, true).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.add_library_folder(music_dir.clone(), cx);
                                }),
                            ),
                        )
                    })
                    .child(
                        action_btn("empty-choose-folder", None, "Choose folder…", false).on_click(
                            cx.listener(|this, _, _, cx| this.prompt_add_library_folder(cx)),
                        ),
                    )
                    .child(
                        action_btn("empty-add-files", None, "Add files…", false)
                            .on_click(cx.listener(|this, _, _, cx| this.prompt_add(false, cx))),
                    ),
            )
            .into_any_element()
    }
}
