//! Picks the view to draw, and the welcome page for an empty library.

use gpui::{
    AnyElement, Context, MouseButton, MouseDownEvent, ScrollEvent, Window, div, prelude::*, px, rgb,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ContextTarget, HistoryList, NavView},
    },
    format::format_count,
    library,
    settings::palette,
    theme::{CORNER, LINE_ALPHA, MUTED, PANEL, TEXT, row_hover, with_alpha},
    ui::{
        icons::{Icon, icon},
        playlist_cover::render_playlist_cover_box,
        widgets::{action_btn, empty_placeholder},
    },
};

impl MusicPlayer {
    pub(crate) fn render_main_view(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match &self.nav {
            NavView::Songs => self.render_songs_view(false, cx),
            NavView::Favorites => self.render_songs_view(true, cx),
            NavView::Library => self.render_mobile_library_hub(cx),
            NavView::History(list) => self.render_history(*list, cx),
            NavView::Stats => self.render_stats(cx),
            NavView::Albums => self.render_albums_grid(window, cx),
            NavView::AlbumDetail(key) => self.render_album_detail(key.clone(), cx),
            NavView::Artists => self.render_artists_grid(window, cx),
            NavView::ArtistDetail(key) => self.render_artist_detail(key.clone(), window, cx),
            NavView::Playlist(ix) => self.render_user_playlist(*ix, cx),
            NavView::Queue => self.render_queue(cx),
            NavView::Lyrics => self.render_lyrics(window, cx),
        }
    }

    /// Mobile Library hub: Favorites, History, Stats, Playlists, and folder tools.
    fn render_mobile_library_hub(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        let fav_count = self.library_store.favorites.len();

        let nav_row = |id: &'static str,
                       glyph: Icon,
                       tint: u32,
                       label: &'static str,
                       subtitle: String,
                       target: NavView,
                       cx: &mut Context<Self>| {
            div()
                .id(id)
                .w_full()
                .px_4()
                .py_3()
                .rounded(px(CORNER))
                .bg(rgb(PANEL))
                .hover(|s| s.bg(row_hover()))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .size(px(40.))
                        .flex_none()
                        .rounded(px(CORNER))
                        .bg(with_alpha(tint, 0.16))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(glyph, 20., tint)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().font_weight(gpui::FontWeight::MEDIUM).child(label))
                        .when(!subtitle.is_empty(), |col| {
                            col.child(div().text_xs().text_color(rgb(MUTED)).child(subtitle))
                        }),
                )
                .child(icon(Icon::ChevronRight, 18., MUTED))
                .on_click(cx.listener(move |this, _, _, cx| this.navigate(target.clone(), cx)))
        };

        let playlists: Vec<_> = self
            .library_store
            .playlists
            .iter()
            .enumerate()
            .map(|(ix, pl)| {
                let grid_thumbs = self
                    .view_cache
                    .playlist_grid_thumbs
                    .get(ix)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let custom_img = pl
                    .custom_cover()
                    .and_then(|cover| self.custom_covers.get(&cover).cloned());
                let count_label = format_count(pl.tracks.len(), "song");
                div()
                    .id(("mobile-playlist-row", ix))
                    .w_full()
                    .px_3()
                    .py_2()
                    .rounded(px(CORNER))
                    .hover(|s| s.bg(row_hover()))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(render_playlist_cover_box(pl, grid_thumbs, custom_img, 48.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .truncate()
                                    .child(pl.name.clone()),
                            )
                            .child(div().text_xs().text_color(rgb(MUTED)).child(count_label)),
                    )
                    .child(
                        div()
                            .id(("mobile-playlist-more", ix))
                            .size(px(36.))
                            .flex_none()
                            .rounded(px(CORNER))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(Icon::More, 18., MUTED))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.open_context_menu(
                                        ContextTarget::SidebarPlaylist(ix),
                                        ev.position,
                                        cx,
                                    );
                                }),
                            )
                            .on_click(|_, _, cx| cx.stop_propagation()),
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.navigate(NavView::Playlist(ix), cx)),
                    )
            })
            .collect();

        div()
            .id("mobile-library-hub")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.sidebar_smooth.handle)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                this.sidebar_smooth.on_scroll(ev.delta.precise());
                cx.notify();
            }))
            .px_4()
            .py_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(nav_row(
                        "hub-favorites",
                        Icon::HeartFilled,
                        p.accent,
                        "Favorites",
                        format_count(fav_count, "song"),
                        NavView::Favorites,
                        cx,
                    ))
                    .when(self.settings.play_history, |col| {
                        col.child(nav_row(
                            "hub-history",
                            Icon::History,
                            TEXT,
                            "History",
                            "Recently & most played".into(),
                            NavView::History(HistoryList::Recent),
                            cx,
                        ))
                        .child(nav_row(
                            "hub-stats",
                            Icon::Chart,
                            TEXT,
                            "Stats",
                            "Listening insights".into(),
                            NavView::Stats,
                            cx,
                        ))
                    }),
            )
            .child(
                div()
                    .pt_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(MUTED))
                            .child("PLAYLISTS"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                action_btn("hub-import-m3u", Some(Icon::Import), "Import", false)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.prompt_import_playlists(cx);
                                    })),
                            )
                            .child(
                                action_btn("hub-new-playlist", Some(Icon::Plus), "New", true)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.create_playlist(None, cx);
                                    })),
                            ),
                    ),
            )
            .map(|d| {
                if playlists.is_empty() {
                    d.child(
                        div()
                            .px_3()
                            .py_4()
                            .rounded(px(CORNER))
                            .bg(rgb(PANEL))
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .child("No playlists yet. Tap New to create one."),
                    )
                } else {
                    d.child(div().flex().flex_col().gap_1().children(playlists))
                }
            })
            .child(
                div()
                    .pt_2()
                    .border_t_1()
                    .border_color(with_alpha(0xffffff, LINE_ALPHA))
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        action_btn(
                            "hub-add-folder",
                            Some(Icon::FolderPlus),
                            "Add folder…",
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.prompt_add_library_folder(cx);
                        })),
                    )
                    .child(
                        action_btn("hub-add-files", Some(Icon::FilePlus), "Add files…", false)
                            .on_click(cx.listener(|this, _, _, cx| this.prompt_add(false, cx))),
                    )
                    .child(
                        action_btn("hub-rescan", Some(Icon::Refresh), "Rescan", false)
                            .on_click(cx.listener(|this, _, _, cx| this.manual_rescan_library(cx))),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn render_empty_library(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.scanning_library > 0 {
            return empty_placeholder("Scanning your music folders…", "");
        }
        let folders = &self.library_store.folders;
        let phone = cfg!(target_os = "android");
        let hint = match (folders.is_empty(), phone) {
            (true, false) => "Add a folder, or drop one into this window.",
            (true, true) => "Add a folder.",
            (false, false) => {
                "No songs found in your folders. Add another, or drop one into this window."
            }
            (false, true) => "No songs found in your folders.",
        };
        let usual = library::default_music_folder().filter(|dir| !folders.contains(dir));
        let no_usual = usual.is_none();

        div()
            .flex_1()
            .flex()
            .flex_col()
            .gap_1()
            .px_6()
            .py_5()
            .child("No music yet")
            .child(div().text_sm().text_color(rgb(MUTED)).child(hint))
            .child(
                div()
                    .pt_3()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .when_some(usual, |d, music_dir| {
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
                        action_btn("empty-choose-folder", None, "Choose folder…", no_usual)
                            .on_click(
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
