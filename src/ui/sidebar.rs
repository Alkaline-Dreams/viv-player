//! The sidebar: library views, playlists and the buttons below them.

use gpui::{
    Context, Hsla, MouseButton, MouseDownEvent, ScrollEvent, StyleRefinement, div,
    linear_color_stop, linear_gradient, prelude::*, px, rems, rgb,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ActiveInput, ContextTarget, HistoryList, NavView},
    },
    format::format_count,
    settings::{self, palette},
    theme::{
        CORNER, LINE_ALPHA, MUTED, PAGE_MIN_WIDTH, PANEL, PLAYING_ALPHA, TEXT, button_hover,
        row_hover, scaled, ui_scale, with_alpha,
    },
    ui::{
        icons::{Icon, icon},
        player_bar::{SONG_TINT, small_cover_side},
        playlist_cover::render_playlist_cover_box,
        root::view_corner,
        widgets::{DraggedTrack, TextTooltip, accent_edge, icon_button, name_field},
    },
};

/// How something looks while songs are held over it that can be dropped there.
fn drop_highlight(style: StyleRefinement) -> StyleRefinement {
    let p = palette();
    style
        .bg(rgb(p.tint))
        .border_1()
        .border_color(Hsla::from(rgb(p.accent)))
}

/// A phone's window has less height than this when it's held sideways.
const LOW: f32 = 500.;

impl MusicPlayer {
    /// Narrow portrait screen (phones): replace the left sidebar with a bottom
    /// navigation bar and a compact mini-player. Desktop windows enforce
    /// `WINDOW_MIN_WIDTH = 840`, so desktop always uses the full sidebar.
    pub(crate) fn compact_layout(&self) -> bool {
        self.window_width > 0. && self.window_width < 720. && !self.narrow_sideways()
    }

    /// A phone that's held sideways, but has less room than most: the camera and
    /// Android's buttons take some, or the user has everything shown larger. Only
    /// the full-screen player is ever sideways there.
    fn narrow_sideways(&self) -> bool {
        #[cfg(target_os = "android")]
        {
            /// Half of an upright phone's screen is wide for its height as well.
            const NARROWEST: f32 = 500.;
            let insets = self.window_insets;
            let width = self.window_width + f32::from(insets.left + insets.right);
            let height = self.window_height + f32::from(insets.top + insets.bottom);
            (self.full_view.may_turn || self.turning_back())
                && width > height.max(NARROWEST)
                && self.window_height < LOW
        }
        #[cfg(not(target_os = "android"))]
        {
            false
        }
    }

    /// A phone that's held sideways, so wide but with little height.
    pub(crate) fn sideways_phone(&self) -> bool {
        cfg!(target_os = "android") && !self.compact_layout() && self.window_height < LOW
    }

    /// The full-screen player is one for phones, with either the names or the
    /// lyrics.
    pub(crate) fn phone_player(&self) -> bool {
        self.compact_layout() || self.sideways_phone()
    }

    /// Sidebar width at the current UI scale: the user's dragged width
    /// (stored unscaled in settings) times the window-size scale.
    pub(crate) fn sidebar_width(&self) -> f32 {
        if self.compact_layout() {
            return 0.;
        }
        let base = self
            .settings
            .sidebar_width
            .clamp(settings::SIDEBAR_MIN, self.sidebar_max());
        (base * ui_scale()).round()
    }

    /// Drag the sidebar's edge to resize it; double-click it to reset. Goes over
    /// the main view, so that the highlight is on the view's own edge and
    /// follows its rounded corner.
    pub(super) fn render_sidebar_edge(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let p = palette();
        let resizing = self.dragging == Some(crate::app::state::SliderKind::Sidebar);
        div()
            .id("sidebar-resize")
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(-4.))
            .w(px(7.))
            .cursor_col_resize()
            .group("sidebar-resize")
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(4.))
                    // Wide enough for the corner.
                    .w(px(view_corner() * 2.))
                    .rounded_tl(px(view_corner()))
                    .border_l(px(3.))
                    .border_color(gpui::transparent_black())
                    .when(resizing, |d| d.border_color(rgb(p.accent)))
                    .when(!resizing, |d| {
                        d.group_hover("sidebar-resize", |s| {
                            s.border_color(with_alpha(p.accent, 0.6))
                        })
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
            )
    }

    /// Widest the sidebar gets (unscaled) without squeezing the page.
    pub(crate) fn sidebar_max(&self) -> f32 {
        (self.window_width / ui_scale() - PAGE_MIN_WIDTH)
            .clamp(settings::SIDEBAR_MIN, settings::SIDEBAR_MAX)
    }

    /// Width of the page beside the sidebar.
    pub(crate) fn page_width(&self) -> f32 {
        self.window_width - self.sidebar_width()
    }

    pub(crate) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();

        let nav_item = |id: &'static str,
                        glyph: Icon,
                        label: &'static str,
                        selected: bool,
                        target: NavView,
                        cx: &mut Context<Self>| {
            div()
                .id(id)
                .relative()
                .flex()
                .items_center()
                .gap_2p5()
                .h(px(scaled(38.)))
                .px_2p5()
                .rounded(px(CORNER))
                .cursor_pointer()
                .text_sm()
                .map(|d| {
                    if selected {
                        d.bg(with_alpha(p.accent, PLAYING_ALPHA))
                            .child(accent_edge(scaled(20.)))
                    } else {
                        d.hover(|s| s.bg(row_hover()))
                    }
                })
                .child(icon(glyph, 18., if selected { p.accent } else { MUTED }))
                .child(div().min_w_0().truncate().child(label))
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
                        .h(px(scaled(30.)))
                        .px_2p5()
                        .rounded(px(CORNER))
                        .cursor_pointer()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .hover(|s| s.bg(row_hover()).text_color(rgb(TEXT)))
                        .drag_over::<DraggedTrack>(|s, _, _, _| drop_highlight(s))
                        .on_drop(cx.listener(|this, dragged: &DraggedTrack, _, cx| {
                            this.create_playlist(Some(this.dragged_paths(dragged)), cx);
                        }))
                        .child(icon(Icon::Plus, 14., MUTED))
                        .child("New playlist")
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
                            let playing = self.playing_from_playlist(ix);
                            let editing = self.active_input == Some(ActiveInput::PlaylistName(ix));
                            let menu_here = self
                                .context_menu
                                .as_ref()
                                .is_some_and(|m| m.target == ContextTarget::SidebarPlaylist(ix));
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
                            let custom_img = pl
                                .custom_cover()
                                .and_then(|cover| self.custom_covers.get(&cover).cloned());
                            let cover_px = scaled(58.);
                            let badge =
                                render_playlist_cover_box(pl, grid_thumbs, custom_img, cover_px);
                            let subtitle = match pl.tracks.len() {
                                0 => "Empty".to_string(),
                                n => format_count(n, "song"),
                            };
                            div()
                                .id(("nav-playlist", ix))
                                .relative()
                                .flex()
                                .items_center()
                                .gap_3()
                                .h(px(scaled(76.)))
                                .px_2()
                                .rounded(px(CORNER))
                                .cursor_pointer()
                                .text_base()
                                .when(selected, |d| {
                                    d.bg(with_alpha(p.accent, PLAYING_ALPHA))
                                        .child(accent_edge(scaled(40.)))
                                })
                                .when(!selected && menu_here, |d| d.bg(row_hover()))
                                .when(!selected, |d| d.hover(|s| s.bg(row_hover())))
                                .when(editing, |d| {
                                    d.border_1().border_color(Hsla::from(rgb(p.accent)))
                                })
                                .drag_over::<DraggedTrack>(|s, _, _, _| drop_highlight(s))
                                .on_drop(cx.listener(move |this, dragged: &DraggedTrack, _, cx| {
                                    for path in this.dragged_paths(dragged) {
                                        this.add_path_to_playlist(ix, path, cx);
                                    }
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
                                                .when(playing, |d| d.text_color(rgb(p.hover)))
                                                .child(display_name)
                                                .into_any_element(),
                                        })
                                        .child(
                                            div()
                                                .truncate()
                                                .text_sm()
                                                .text_color(rgb(MUTED))
                                                .child(subtitle),
                                        ),
                                )
                                .when(playing, |d| d.child(icon(Icon::VolumeHigh, 16., p.accent)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(NavView::Playlist(ix), cx);
                                }))
                        }),
                )
        };

        let large_cover = self.render_large_cover(cx);
        let utility = |id: &'static str, glyph: Icon, tip: &'static str| {
            icon_button(id, glyph, 32., 18., MUTED)
                .tooltip(move |_, cx| cx.new(|_| TextTooltip(tip.into())).into())
        };

        div()
            .w(px(self.sidebar_width()))
            .flex_none()
            .h_full()
            .relative()
            .flex()
            .flex_col()
            // Rises from the player bar, around the cover.
            .bg(linear_gradient(
                0.,
                linear_color_stop(rgb(self.tints.song.over(PANEL, SONG_TINT)), 0.),
                linear_color_stop(rgb(PANEL), 0.6),
            ))
            .p_3()
            .gap_1()
            // Brand header
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_1p5()
                    .pb_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("buddy")
                                    .child(icon(Icon::Wolf, 28., p.accent))
                                    .on_click(cx.listener(|this, _, _, _| this.poke_wolf())),
                            )
                            .child(
                                div()
                                    .text_base()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(crate::APP_NAME),
                            ),
                    )
                    .when(self.scanning_library > 0, |d| {
                        d.child(div().text_xs().text_color(rgb(MUTED)).child("Scanning…"))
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
                            .child(nav_item(
                                "nav-songs",
                                Icon::Music,
                                "Songs",
                                self.nav == NavView::Songs,
                                NavView::Songs,
                                cx,
                            ))
                            .child(nav_item(
                                "nav-albums",
                                Icon::Disc,
                                "Albums",
                                is_albums,
                                NavView::Albums,
                                cx,
                            ))
                            .child(nav_item(
                                "nav-artists",
                                Icon::Users,
                                "Artists",
                                is_artists,
                                NavView::Artists,
                                cx,
                            ))
                            .child(
                                nav_item(
                                    "nav-favorites",
                                    Icon::Heart,
                                    "Favorites",
                                    self.nav == NavView::Favorites,
                                    NavView::Favorites,
                                    cx,
                                )
                                .drag_over::<DraggedTrack>(|s, _, _, _| drop_highlight(s))
                                .on_drop(cx.listener(
                                    |this, dragged: &DraggedTrack, _, cx| {
                                        this.set_favorites(&this.dragged_paths(dragged), true, cx);
                                    },
                                )),
                            )
                            .when(self.settings.play_history, |d| {
                                d.child(nav_item(
                                    "nav-history",
                                    Icon::History,
                                    "History",
                                    matches!(self.nav, NavView::History(_)),
                                    NavView::History(HistoryList::Recent),
                                    cx,
                                ))
                                .child(nav_item(
                                    "nav-stats",
                                    Icon::Chart,
                                    "Stats",
                                    self.nav == NavView::Stats,
                                    NavView::Stats,
                                    cx,
                                ))
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .pt_4()
                                    .pb_0p5()
                                    .pl_2p5()
                                    .child(
                                        div().text_sm().text_color(rgb(MUTED)).child("Playlists"),
                                    )
                                    .child(div().flex_1())
                                    .child(
                                        icon_button(
                                            "import-playlist-btn",
                                            Icon::Import,
                                            28.,
                                            16.,
                                            MUTED,
                                        )
                                        .tooltip(|_, cx| {
                                            cx.new(|_| TextTooltip("Import playlist".into())).into()
                                        })
                                        .on_click(
                                            cx.listener(|this, _, _, cx| {
                                                this.prompt_import_playlists(cx);
                                            }),
                                        ),
                                    )
                                    .child(
                                        div()
                                            .id("new-playlist-btn")
                                            .size(px(scaled(28.)))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(CORNER))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(button_hover()))
                                            .tooltip(|_, cx| {
                                                cx.new(|_| TextTooltip("New playlist".into()))
                                                    .into()
                                            })
                                            .drag_over::<DraggedTrack>(|s, _, _, _| {
                                                drop_highlight(s)
                                            })
                                            .on_drop(cx.listener(
                                                |this, dragged: &DraggedTrack, _, cx| {
                                                    this.create_playlist(
                                                        Some(this.dragged_paths(dragged)),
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
            .child(
                div()
                    // The lines go from edge to edge, the upper one right where the list ends.
                    .mx(rems(-0.75))
                    .mt(rems(-0.25))
                    // The icons are in line with those of the pages.
                    .pl_4()
                    .pr_3()
                    .pt_1()
                    .border_t_1()
                    .border_color(with_alpha(0xffffff, LINE_ALPHA))
                    .map(|d| {
                        if let Some(large) = self.cover_sliding() {
                            d.pb_1().border_b_1().mb(px(self.cover_room(large)))
                        } else if large_cover.is_some() {
                            // The cover has as much room above it as around it.
                            d.pb_1().border_b_1().mb(rems(0.5))
                        } else {
                            // The player bar's line is below, as far as this one is above.
                            d.mb(rems(-0.5))
                        }
                    })
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(
                        utility("sb-add-folder", Icon::FolderPlus, "Add folder").on_click(
                            cx.listener(|this, _, _, cx| this.prompt_add_library_folder(cx)),
                        ),
                    )
                    .child(
                        utility("sb-add-files", Icon::FilePlus, "Add files")
                            .on_click(cx.listener(|this, _, _, cx| this.prompt_add(false, cx))),
                    )
                    .child(
                        utility("sb-rescan", Icon::Refresh, "Rescan folders")
                            .on_click(cx.listener(|this, _, _, cx| this.manual_rescan_library(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        utility("sb-settings", Icon::Settings, "Settings (Ctrl+,)")
                            .on_click(cx.listener(|this, _, _, cx| this.open_settings(cx))),
                    ),
            )
            .children(large_cover)
            .when_some(self.cover_sliding(), |d, large| {
                d.child(self.sliding_shadow_behind_bar(large, small_cover_side()))
                    // A double click on the cover's button would also click on what
                    // slides under the pointer.
                    .child(div().absolute().inset_0().occlude())
            })
    }
}
