//! Picks the view to draw, and the welcome page for an empty library.

use gpui::{
    AnyElement, Context, Div, ElementId, MouseButton, MouseDownEvent, ScrollEvent, Window, canvas,
    div, prelude::*, px, relative, rgb,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ActiveInput, ContextTarget, HistoryList, NavView},
    },
    format::format_count,
    library,
    settings::palette,
    theme::{BUTTON, CORNER, MUTED, PANEL, TEXT, row_hover, scaled, with_alpha},
    ui::{
        icons::{Icon, icon},
        playlist_cover::{favorites_cover, render_playlist_cover_box},
        text_edit::TextEdit,
        widgets::{action_btn, empty_placeholder, icon_button, name_field},
    },
};

/// The covers on a phone's Library page.
const HUB_COVER: f32 = 56.;
/// The buttons there.
const HUB_BUTTON: f32 = 36.;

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

    /// The Library page of a phone: Favorites and the playlists, then History and
    /// Stats.
    fn render_mobile_library_hub(&self, cx: &mut Context<Self>) -> AnyElement {
        let fav_count = self.library_store.favorites.len();

        let nav_row = |id: &'static str,
                       glyph: Icon,
                       label: &'static str,
                       subtitle: String,
                       target: NavView,
                       cx: &mut Context<Self>| {
            div()
                .id(id)
                .w_full()
                .pl_2()
                .pr_3()
                .py_2()
                .rounded(px(CORNER))
                .bg(rgb(PANEL))
                .hover(|s| s.bg(row_hover()))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .size(px(HUB_COVER))
                        .flex_none()
                        .rounded(px(CORNER))
                        .bg(with_alpha(TEXT, 0.16))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(glyph, 23., TEXT)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_lg()
                                .line_height(relative(1.25))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child(label),
                        )
                        .when(!subtitle.is_empty(), |col| {
                            col.child(div().text_sm().text_color(rgb(MUTED)).child(subtitle))
                        }),
                )
                .child(icon(Icon::ChevronRight, 18., MUTED))
                .on_click(cx.listener(move |this, _, _, cx| this.navigate(target.clone(), cx)))
        };

        let playlist_row = |id: ElementId, cover: Div, name: AnyElement, songs: usize| {
            div()
                .id(id)
                .w_full()
                .pl_2()
                .pr_1()
                .py_2()
                .rounded(px(CORNER))
                .hover(|s| s.bg(row_hover()))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_3()
                .child(cover)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(name)
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(MUTED))
                                .child(format_count(songs, "song")),
                        ),
                )
        };
        let name = |name: String| {
            div()
                .text_lg()
                .line_height(relative(1.25))
                .font_weight(gpui::FontWeight::MEDIUM)
                .line_clamp(2)
                .text_ellipsis()
                .child(name)
                .into_any_element()
        };
        let favorites = playlist_row(
            "hub-favorites".into(),
            favorites_cover(HUB_COVER),
            name("Favorites".into()),
            fav_count,
        )
        .on_click(cx.listener(|this, _, _, cx| this.navigate(NavView::Favorites, cx)));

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
                let cover = render_playlist_cover_box(pl, grid_thumbs, custom_img, HUB_COVER);
                let edit = self
                    .rename_edit
                    .as_ref()
                    .filter(|_| self.active_input == Some(ActiveInput::PlaylistName(ix)));
                playlist_row(
                    ("mobile-playlist-row", ix).into(),
                    cover,
                    match edit {
                        Some(edit) => self.hub_name_field(edit, cx),
                        None if pl.name.is_empty() => name("Untitled".into()),
                        None => name(pl.name.clone()),
                    },
                    pl.tracks.len(),
                )
                .child(
                    div()
                        .id(("mobile-playlist-more", ix))
                        .size(px(HUB_BUTTON))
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
            .px_1()
            .py_3()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                // In line with the covers and buttons of the rows.
                div()
                    .pl_2()
                    .pr_1()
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
                            .gap_1()
                            .child(
                                icon_button("hub-import-m3u", Icon::Import, 36., 19., TEXT)
                                    .size(px(HUB_BUTTON))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.prompt_import_playlists(cx);
                                    })),
                            )
                            .child(
                                icon_button("hub-new-playlist", Icon::Plus, 36., 19., TEXT)
                                    .size(px(HUB_BUTTON))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.create_playlist(None, cx);
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(favorites)
                    .children(playlists),
            )
            .when(self.settings.play_history, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(nav_row(
                            "hub-history",
                            Icon::History,
                            "History",
                            "Recently & most played".into(),
                            NavView::History(HistoryList::Recent),
                            cx,
                        ))
                        .child(nav_row(
                            "hub-stats",
                            Icon::Chart,
                            "Stats",
                            "Listening insights".into(),
                            NavView::Stats,
                            cx,
                        )),
                )
            })
            .into_any_element()
    }

    /// A playlist's name on the Library page while it's being changed.
    fn hub_name_field(&self, edit: &TextEdit, cx: &mut Context<Self>) -> AnyElement {
        let accent = palette().accent;
        let place = self.rename_bounds.clone();
        div()
            .id("hub-name-edit")
            .relative()
            .w_full()
            .px_2()
            .rounded(px(CORNER))
            .bg(rgb(BUTTON))
            .border_1()
            .border_color(rgb(accent))
            .text_lg()
            .font_weight(gpui::FontWeight::MEDIUM)
            .cursor_text()
            // A press anywhere else is the end of it.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    this.rename_mouse_down(ev, cx);
                    cx.stop_propagation();
                }),
            )
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                canvas(move |bounds, _, _| place.set(bounds), |_, (), _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(name_field(
                edit,
                self.rename_layout.clone(),
                accent,
                scaled(30.),
                true,
            ))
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
