//! The sidebar: library views, playlists and the buttons below them.

use gpui::{
    Context, Div, Hsla, MouseButton, MouseDownEvent, ScrollEvent, div, prelude::*, px, rgb,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ActiveInput, ContextTarget, NavView},
    },
    library::PlaylistCoverMode,
    settings::{self, palette},
    theme::{
        BUTTON, DIM, MUTED, ROW_HOVER, SIDEBAR_BG, TEXT, TRACK_BG, scaled, ui_scale, with_alpha,
    },
    ui::{
        icons::{Icon, icon},
        playlist_cover::render_playlist_cover_box,
        widgets::{DraggedTrack, TextTooltip, icon_only_btn, name_field},
    },
};

fn sidebar_heading(label: &'static str) -> Div {
    div()
        .pt_2()
        .pb_0p5()
        .px_1p5()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(DIM))
        .child(label.to_uppercase())
}

impl MusicPlayer {
    /// Sidebar width at the current UI scale: the user's dragged width
    /// (stored unscaled in settings) times the window-size scale.
    pub(crate) fn sidebar_width(&self) -> f32 {
        let base = self
            .settings
            .sidebar_width
            .clamp(settings::SIDEBAR_MIN, settings::SIDEBAR_MAX);
        (base * ui_scale()).round()
    }

    pub(crate) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();

        let nav_item = |id: &'static str,
                        glyph: Icon,
                        label: &'static str,
                        badge: Option<String>,
                        selected: bool,
                        target: NavView,
                        cx: &mut Context<Self>| {
            let fg = if selected { p.accent } else { TEXT };
            let icon_fg = if selected { p.accent } else { MUTED };
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .h(px(44.))
                .px_2p5()
                .rounded_md()
                .cursor_pointer()
                .text_sm()
                .text_color(rgb(fg))
                .when(selected, |d| {
                    d.bg(rgb(p.row_active))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                })
                .when(!selected, |d| d.hover(|s| s.bg(rgb(ROW_HOVER))))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .min_w_0()
                        .child(icon(glyph, 21., icon_fg))
                        .child(div().truncate().child(label)),
                )
                .when_some(badge, |d, b| {
                    d.child(div().text_xs().text_color(rgb(DIM)).child(b))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.navigate(target.clone(), cx)))
        };

        let is_albums = matches!(self.nav, NavView::Albums | NavView::AlbumDetail(_));
        let is_artists = matches!(self.nav, NavView::Artists | NavView::ArtistDetail(_));

        let playlists_list = if self.library_store.playlists.is_empty() {
            div()
                .id("sidebar-playlists")
                .flex()
                .flex_col()
                .pt_1()
                .child(
                    div()
                        .id("sidebar-empty-new-pl")
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(px(30.))
                        .px_2p5()
                        .rounded_md()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .hover(|s| s.bg(rgb(ROW_HOVER)).text_color(rgb(TEXT)))
                        .drag_over::<DraggedTrack>(move |s, _, _, _| {
                            s.bg(rgb(p.row_active))
                                .border_1()
                                .border_color(Hsla::from(rgb(p.accent)))
                        })
                        .on_drop(cx.listener(|this, dragged: &DraggedTrack, _, cx| {
                            this.create_playlist(Some(vec![dragged.path.clone()]), cx);
                        }))
                        .child(icon(Icon::Plus, 14., MUTED))
                        .child("New playlist…")
                        .on_click(cx.listener(|this, _, _, cx| this.create_playlist(None, cx))),
                )
        } else {
            div()
                .id("sidebar-playlists")
                .flex()
                .flex_col()
                .gap_0p5()
                .children(
                    self.library_store
                        .playlists
                        .iter()
                        .enumerate()
                        .map(|(ix, pl)| {
                            let selected = self.nav == NavView::Playlist(ix);
                            let editing = self.active_input == Some(ActiveInput::PlaylistName(ix));
                            let menu_here = self
                                .context_menu
                                .as_ref()
                                .is_some_and(|m| m.target == ContextTarget::SidebarPlaylist(ix));
                            let fg = if selected { p.accent } else { TEXT };
                            let edit = self.rename_edit.as_ref().filter(|_| editing);
                            // The playlist page has its own name field; the sidebar
                            // only edits in place when that page isn't showing.
                            let edit_here = edit.filter(|_| !selected);
                            let display_name = match edit {
                                Some(e) => e.text().to_string(),
                                None if pl.name.is_empty() => "Untitled".to_string(),
                                None => pl.name.clone(),
                            };
                            let grid_thumbs = self
                                .view_cache
                                .playlist_grid_thumbs
                                .get(ix)
                                .map(Vec::as_slice)
                                .unwrap_or(&[]);
                            let custom_img = match &pl.cover_mode {
                                PlaylistCoverMode::Image(path) => {
                                    self.playlist_custom_covers.get(path).cloned()
                                }
                                _ => None,
                            };
                            let cover_px = scaled(58.);
                            let badge = render_playlist_cover_box(
                                pl,
                                grid_thumbs,
                                custom_img,
                                cover_px,
                                10.,
                            );
                            let count = pl.tracks.len();
                            let subtitle =
                                format!("{count} {}", if count == 1 { "song" } else { "songs" });
                            div()
                                .id(("nav-playlist", ix))
                                .flex()
                                .items_center()
                                .gap_3()
                                .h(px(scaled(76.)))
                                .px_2()
                                .rounded_lg()
                                .cursor_pointer()
                                .text_base()
                                .text_color(rgb(fg))
                                .when(selected, |d| {
                                    d.bg(rgb(p.row_active))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                })
                                .when(!selected && menu_here, |d| d.bg(rgb(ROW_HOVER)))
                                .when(!selected, |d| d.hover(|s| s.bg(rgb(ROW_HOVER))))
                                .when(editing, |d| {
                                    d.border_1().border_color(Hsla::from(rgb(p.accent)))
                                })
                                .drag_over::<DraggedTrack>(move |s, _, _, _| {
                                    s.bg(rgb(p.row_active))
                                        .border_1()
                                        .border_color(Hsla::from(rgb(p.accent)))
                                })
                                .on_drop(cx.listener(move |this, dragged: &DraggedTrack, _, cx| {
                                    this.add_path_to_playlist(ix, dragged.path.clone(), cx);
                                }))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                        this.open_context_menu(
                                            ContextTarget::SidebarPlaylist(ix),
                                            ev.position,
                                            cx,
                                        );
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(badge)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(match edit_here {
                                            Some(e) => name_field(
                                                e,
                                                self.rename_layout.clone(),
                                                p.accent,
                                                scaled(26.),
                                                true,
                                            )
                                            .id(("nav-playlist-edit", ix))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                                    this.rename_mouse_down(ev, cx);
                                                    cx.stop_propagation();
                                                }),
                                            )
                                            .on_click(|_, _, cx| cx.stop_propagation())
                                            .into_any_element(),
                                            None => div()
                                                .truncate()
                                                .child(display_name)
                                                .into_any_element(),
                                        })
                                        .child(
                                            div()
                                                .truncate()
                                                .text_sm()
                                                .font_weight(gpui::FontWeight::NORMAL)
                                                .text_color(rgb(DIM))
                                                .child(subtitle),
                                        ),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(NavView::Playlist(ix), cx);
                                }))
                        }),
                )
        };

        let resizing = self.dragging == Some(crate::app::state::SliderKind::Sidebar);
        // Drag the right edge to resize; double-click it to reset.
        let resize_handle = div()
            .id("sidebar-resize")
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(-1.))
            .w(px(7.))
            .flex()
            .justify_end()
            .cursor_col_resize()
            .group("sidebar-resize")
            .child(
                div()
                    .w(px(3.))
                    .h_full()
                    .when(resizing, |d| d.bg(rgb(p.accent)))
                    .when(!resizing, |d| {
                        d.group_hover("sidebar-resize", |s| s.bg(with_alpha(p.accent, 0.6)))
                    }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    if ev.click_count >= 2 {
                        this.dragging = None;
                        this.settings.sidebar_width = settings::SIDEBAR_DEFAULT;
                    } else {
                        this.dragging = Some(crate::app::state::SliderKind::Sidebar);
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            );

        div()
            .w(px(self.sidebar_width()))
            .flex_none()
            .h_full()
            .relative()
            .flex()
            .flex_col()
            .bg(rgb(SIDEBAR_BG))
            .border_r_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .p_3()
            .gap_1()
            // Brand header
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_1p5()
                    .pb_2p5()
                    .mb_0p5()
                    .border_b_1()
                    .border_color(with_alpha(TRACK_BG, 0.5))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(icon(Icon::Wolf, 28., p.accent))
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(crate::APP_NAME),
                            ),
                    )
                    .when(self.scanning_library > 0, |d| {
                        d.child(div().text_xs().text_color(rgb(p.accent)).child("Scanning…"))
                    }),
            )
            // Everything between the header and the bottom bar scrolls, so
            // nothing gets squeezed out on short windows.
            .child(
                div()
                    .id("sidebar-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.sidebar_smooth.handle)
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                        this.close_context_menu(cx);
                        this.sidebar_smooth.on_scroll(ev.delta.precise());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .pb_2()
                            .child(sidebar_heading("Library"))
                            .child(nav_item(
                                "nav-songs",
                                Icon::Music,
                                "Songs",
                                (!self.library_tracks.is_empty())
                                    .then(|| format!("{}", self.library_tracks.len())),
                                self.nav == NavView::Songs,
                                NavView::Songs,
                                cx,
                            ))
                            .child(nav_item(
                                "nav-albums",
                                Icon::Disc,
                                "Albums",
                                None,
                                is_albums,
                                NavView::Albums,
                                cx,
                            ))
                            .child(nav_item(
                                "nav-artists",
                                Icon::Users,
                                "Artists",
                                None,
                                is_artists,
                                NavView::Artists,
                                cx,
                            ))
                            .child(
                                nav_item(
                                    "nav-favorites",
                                    Icon::Heart,
                                    "Favorites",
                                    (!self.library_store.favorites.is_empty())
                                        .then(|| format!("{}", self.library_store.favorites.len())),
                                    self.nav == NavView::Favorites,
                                    NavView::Favorites,
                                    cx,
                                )
                                .drag_over::<DraggedTrack>(move |s, _, _, _| {
                                    s.bg(rgb(p.row_active))
                                        .border_1()
                                        .border_color(Hsla::from(rgb(p.accent)))
                                })
                                .on_drop(cx.listener(
                                    |this, dragged: &DraggedTrack, _, cx| {
                                        if !this.library_store.favorites.contains(&dragged.path) {
                                            this.toggle_favorite_path(&dragged.path, cx);
                                        }
                                    },
                                )),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .pt_3()
                                    .pb_0p5()
                                    .px_1p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rgb(DIM))
                                            .child("PLAYLISTS"),
                                    )
                                    .child(
                                        div()
                                            .id("new-playlist-btn")
                                            .size(px(28.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(5.))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(rgb(BUTTON)))
                                            .tooltip(|_, cx| {
                                                cx.new(|_| {
                                                    TextTooltip(
                                                        "New playlist (or drop a song)".into(),
                                                    )
                                                })
                                                .into()
                                            })
                                            .drag_over::<DraggedTrack>(move |s, _, _, _| {
                                                s.bg(rgb(p.row_active))
                                                    .border_1()
                                                    .border_color(Hsla::from(rgb(p.accent)))
                                            })
                                            .on_drop(cx.listener(
                                                |this, dragged: &DraggedTrack, _, cx| {
                                                    this.create_playlist(
                                                        Some(vec![dragged.path.clone()]),
                                                        cx,
                                                    );
                                                },
                                            ))
                                            .child(icon(Icon::Plus, 17., MUTED))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.create_playlist(None, cx);
                                            })),
                                    ),
                            )
                            .child(playlists_list),
                    ),
            )
            // Bottom utility bar
            .child(
                div()
                    .pt_2p5()
                    .border_t_1()
                    .border_color(with_alpha(TRACK_BG, 0.7))
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        icon_only_btn("sb-add-folder", Icon::FolderPlus, "Add folder to library")
                            .flex_1()
                            .on_click(
                                cx.listener(|this, _, _, cx| this.prompt_add_library_folder(cx)),
                            ),
                    )
                    .child(
                        icon_only_btn("sb-add-files", Icon::FilePlus, "Add files")
                            .flex_1()
                            .on_click(cx.listener(|this, _, _, cx| this.prompt_add(false, cx))),
                    )
                    .child(
                        icon_only_btn("sb-rescan", Icon::Refresh, "Rescan library")
                            .flex_1()
                            .on_click(cx.listener(|this, _, _, cx| this.manual_rescan_library(cx))),
                    )
                    .child(
                        icon_only_btn("sb-settings", Icon::Settings, "Settings")
                            .flex_1()
                            .on_click(cx.listener(|this, _, _, cx| this.open_settings(cx))),
                    ),
            )
            .child(resize_handle)
    }
}
