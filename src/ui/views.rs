//! Sidebar, top search bar, Library views (Songs, Albums, Artists, Favorites,
//! User Playlists), Queue view, 3-bar playing animation, and context menu.

use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::Arc};

use gpui::{
    AnyElement, Bounds, ClipboardItem, ContentMask, Context, Div, DragMoveEvent, Hsla, MouseButton,
    MouseDownEvent, ObjectFit, Point, ScrollEvent, SharedString, Stateful, TextAlign, Window,
    anchored, canvas, deferred, div, fill, linear_color_stop, linear_gradient, point, prelude::*,
    px, relative, rgb, size, uniform_list,
};

use crate::{
    app::{
        MusicPlayer,
        scrolling::SCROLLBAR_INSET,
        state::{
            ActiveInput, ContextTarget, InfoModalState, PlaylistDrag, ScrollTarget, SliderKind,
        },
    },
    files::file_title,
    format::{format_duration_long, format_time},
    library::{
        self, AlbumKey, AlbumSummary, ArtistSummary, PlaylistCoverMode, PlaylistGradient,
        PlaylistIcon, SongSort, UNKNOWN_ALBUM, UNKNOWN_ARTIST, UserPlaylist,
    },
    settings::{self, palette},
    theme::{
        BG, BUTTON, BUTTON_HOVER, DIM, ERROR, MUTED, PANEL, ROW_HOVER, SIDEBAR_BG, TEXT, TRACK_BG,
        lerp, row_height, thumb_size, ui_scale, with_alpha,
    },
    ui::{
        color_picker::{self, ColorPickerTarget},
        decoded_images::art,
        icons::{Icon, icon},
        text_edit::{FieldLayout, TextEdit, scroll_to_caret},
        widgets::{DraggedTrack, thumbnail},
    },
};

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
}

/// A fixed size scaled with the window.
pub(crate) fn scaled(v: f32) -> f32 {
    (v * ui_scale()).round()
}
/// Playlist page cover art (square, logical px).
const PLAYLIST_HERO_ART: f32 = 216.;
/// Album grid cover art and card padding.
const ALBUM_COVER: f32 = 196.;
const ALBUM_CARD_PAD: f32 = 12.;

/// Album card width at the current UI scale: cover, padding and border.
fn album_card_w() -> f32 {
    scaled(ALBUM_COVER) + 2. * scaled(ALBUM_CARD_PAD) + 2.
}
/// Artist card width (unscaled).
const ARTIST_CARD_W: f32 = 300.;

/// Which view occupies the main content area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NavView {
    Songs,
    Albums,
    AlbumDetail(AlbumKey),
    Artists,
    ArtistDetail(String),
    Favorites,
    Playlist(usize),
    Queue,
    Lyrics,
}

/// Smooth, lively fake equalizer bar height (0..=1) at time `t` seconds.
pub(crate) fn eq_bar_level(t: f32, index: usize) -> f32 {
    // Distinct incommensurate frequencies per bar so it feels organic.
    const PARAMS: [(f32, f32, f32, f32); 6] = [
        (7.3, 13.1, 0.0, 1.1),
        (9.4, 15.7, 1.6, 2.4),
        (6.6, 12.3, 3.1, 0.7),
        (8.3, 14.3, 0.9, 2.7),
        (6.9, 16.1, 2.3, 0.4),
        (9.1, 11.7, 3.8, 1.8),
    ];
    let (f1, f2, p1, p2) = PARAMS[index % PARAMS.len()];
    let wave = 0.55 * (t * f1 + p1).sin() + 0.45 * (t * f2 + p2).sin();
    let norm = (wave * 0.5 + 0.5).clamp(0., 1.);
    norm * norm.sqrt()
}

/// Play icon framed by 3 small animated equalizer bars above and below it.
pub(crate) fn playing_marker(t: f32, color: u32) -> Div {
    const BAR_MAX_H: f32 = 10.5;
    const BAR_MIN_H: f32 = 2.5;
    let bar_color = with_alpha(color, 0.85);
    let bars = |offset: usize, grow_up: bool| {
        div()
            .flex()
            .gap(px(3.))
            .h(px(BAR_MAX_H))
            .map(|d| {
                if grow_up {
                    d.items_end()
                } else {
                    d.items_start()
                }
            })
            .children((0..3).map(|i| {
                let h = lerp(BAR_MIN_H, BAR_MAX_H, eq_bar_level(t, offset + i));
                div().w(px(3.)).h(px(h)).rounded_full().bg(bar_color)
            }))
    };

    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(3.5))
        .child(bars(0, true))
        .child(icon(Icon::Play, 16., color))
        .child(bars(3, false))
}

impl MusicPlayer {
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
                                                this.create_playlist(None, cx)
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

    pub(crate) fn render_topbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let search_focused = self.active_input == Some(ActiveInput::Search);
        let can_back = self.can_go_back();
        let can_fwd = self.can_go_forward();

        let hist_btn = |id: &'static str, glyph: Icon, enabled: bool, tip: &'static str| {
            div()
                .id(id)
                .size(px(34.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_lg()
                .bg(rgb(BG))
                .border_1()
                .border_color(with_alpha(TRACK_BG, 0.7))
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(rgb(BUTTON)))
                        .tooltip(move |_, cx| cx.new(|_| TextTooltip(tip.into())).into())
                })
                .when(!enabled, |d| d.opacity(0.38))
                .child(icon(glyph, 16., if enabled { TEXT } else { DIM }))
        };

        let history_nav = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                hist_btn("nav-back", Icon::ChevronLeft, can_back, "Back (Alt+←)")
                    .when(can_back, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.go_back(cx)))
                    }),
            )
            .child(
                hist_btn(
                    "nav-forward",
                    Icon::ChevronRight,
                    can_fwd,
                    "Forward (Alt+→)",
                )
                .when(can_fwd, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.go_forward(cx)))
                }),
            );

        // Views that already render their own big Hero banner below don't repeat
        // the title & count up in the topbar.
        let title_badge: Option<(&str, Option<String>)> = match &self.nav {
            NavView::Songs => {
                let n = self.cached_visible_song_indices().len();
                Some(("Songs", (n > 0).then(|| format!("{n}"))))
            }
            NavView::Albums => {
                let n = self.view_cache.visible_albums().len();
                Some(("Albums", (n > 0).then(|| format!("{n}"))))
            }
            NavView::Artists => {
                let n = self.view_cache.visible_artists().len();
                Some(("Artists", (n > 0).then(|| format!("{n}"))))
            }
            NavView::Favorites => {
                let n = self.cached_visible_song_indices().len();
                Some(("Favorites", (n > 0).then(|| format!("{n}"))))
            }
            NavView::Queue => {
                let meta = match (self.current, self.tracks.len()) {
                    (Some(c), n) if n > 0 => Some(format!("{} / {n}", c + 1)),
                    (_, n) if n > 0 => Some(format!("{n}")),
                    _ => None,
                };
                Some(("Queue", meta))
            }
            NavView::Lyrics => Some(("Lyrics", None)),
            NavView::AlbumDetail(_) | NavView::ArtistDetail(_) | NavView::Playlist(_) => None,
        };

        let left = div()
            .flex()
            .items_center()
            .gap_3()
            .min_w_0()
            .child(history_nav)
            .when_some(title_badge, |d, (title, meta)| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .text_base()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .truncate()
                                .child(title.to_string()),
                        )
                        .when_some(meta, |d, m| {
                            d.child(
                                div()
                                    .flex_none()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(rgb(BG))
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .child(m),
                            )
                        }),
                )
            });

        let placeholder = match &self.nav {
            NavView::Queue => "Filter queue… (Ctrl+F)",
            NavView::Playlist(_) => "Filter playlist… (Ctrl+F)",
            NavView::Favorites => "Filter favorites… (Ctrl+F)",
            _ => "Search library… (Ctrl+F)",
        };

        let search_inner: AnyElement = if search_focused {
            name_field(
                &self.search_edit,
                self.search_layout.clone(),
                p.accent,
                36.,
                true,
            )
            .text_sm()
            .text_color(rgb(TEXT))
            .into_any_element()
        } else if self.search_query.is_empty() {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .text_color(rgb(DIM))
                .child(placeholder)
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .text_color(rgb(TEXT))
                .child(self.search_query.clone())
                .into_any_element()
        };

        let search_box = div()
            .id("search-box")
            .w(px(320.))
            .h(px(40.))
            .px_3()
            .flex()
            .items_center()
            .gap_2()
            .rounded_lg()
            .bg(rgb(BG))
            .border_1()
            .border_color(Hsla::from(rgb(if search_focused {
                p.accent
            } else {
                TRACK_BG
            })))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.search_mouse_down(ev, window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(icon(
                Icon::Search,
                17.,
                if search_focused { p.accent } else { MUTED },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .child(search_inner),
            )
            .when(!self.search_query.is_empty(), |d| {
                d.child(
                    div()
                        .id("clear-search")
                        .size(px(20.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(BUTTON_HOVER)))
                        .child(icon(Icon::Close, 12., MUTED))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.clear_search(cx);
                                cx.stop_propagation();
                            }),
                        ),
                )
            });

        let right_actions = match &self.nav {
            NavView::Queue => {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(!self.tracks.is_empty(), |d| {
                        d.when(self.current.is_some(), |d| {
                            d.child(
                                action_btn("queue-jump-cur", Icon::Play, "Now playing", false)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.scroll_queue_to_current();
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            action_btn("queue-save-pl", Icon::Plus, "Save as playlist", false)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let paths: Vec<PathBuf> =
                                        this.tracks.iter().map(|t| t.path.clone()).collect();
                                    this.create_playlist(Some(paths), cx);
                                })),
                        )
                        .child(
                            action_btn("queue-clear", Icon::Trash, "Clear", false)
                                .on_click(cx.listener(|this, _, _, cx| this.clear_playlist(cx))),
                        )
                    })
            }
            _ => div().flex().items_center().gap_2(),
        };

        let show_search = self.nav != NavView::Lyrics;

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .h(px(60.))
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .child(div().flex_1().min_w_0().flex().items_center().child(left))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(right_actions)
                    .when(show_search, |d| d.child(search_box)),
            )
    }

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

    fn render_empty_library(&self, cx: &mut Context<Self>) -> AnyElement {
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

    fn render_songs_view(&self, favorites_only: bool, cx: &mut Context<Self>) -> AnyElement {
        if self.library_tracks.is_empty() {
            return self.render_empty_library(cx);
        }
        let indices = self.cached_visible_song_indices().to_vec();
        if indices.is_empty() {
            return if favorites_only && self.library_store.favorites.is_empty() {
                empty_placeholder(
                    Icon::Heart,
                    "No favorites yet",
                    "Click the heart on any song (or press F) to save your favorite tracks here.",
                )
            } else {
                empty_placeholder(
                    Icon::Search,
                    "No matching songs",
                    "Try a different search term or clear the search box.",
                )
            };
        }

        let sort_bar = self.render_sort_header(indices.len(), cx);
        let list = self.render_library_track_list(indices, false, favorites_only, None, cx);

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(sort_bar)
            .child(list)
            .into_any_element()
    }

    fn render_sort_header(&self, count: usize, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let current_sort = self.settings.song_sort;
        let asc = self.settings.song_sort_asc;
        let digits = count.max(1).ilog10() + 1;
        let num_width = (digits as f32 * 10.).max(24.);

        let col_btn =
            |id: &'static str, label: &'static str, sort: SongSort, cx: &mut Context<Self>| {
                let active = current_sort == sort;
                let arrow = if asc { Icon::ArrowUp } else { Icon::ArrowDown };
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(if active { p.accent } else { MUTED }))
                    .hover(|s| s.text_color(rgb(TEXT)))
                    .child(label)
                    .when(active, |d| d.child(icon(arrow, 12., p.accent)))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_song_sort(sort, cx)))
            };

        div()
            .flex()
            .items_center()
            .gap_3()
            .pl_3()
            .pr_7()
            .h(px(36.))
            .border_b_1()
            .border_color(with_alpha(TRACK_BG, 0.7))
            .bg(rgb(BG))
            .child(
                div()
                    .w(px(num_width))
                    .flex_none()
                    .text_center()
                    .text_xs()
                    .text_color(rgb(DIM))
                    .child("#"),
            )
            .child(div().w(px(thumb_size())).flex_none())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(col_btn("sort-title", "TITLE", SongSort::Title, cx))
                    .child(div().text_xs().text_color(rgb(DIM)).child("·"))
                    .child(col_btn("sort-artist", "ARTIST", SongSort::Artist, cx))
                    .child(div().text_xs().text_color(rgb(DIM)).child("·"))
                    .child(col_btn("sort-added", "ADDED", SongSort::Added, cx)),
            )
            .child(div().w(px(210.)).flex_none().child(col_btn(
                "sort-album",
                "ALBUM",
                SongSort::Album,
                cx,
            )))
            .child(div().w(px(64.)).flex_none())
            .child(
                div()
                    .w(px(54.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .child(col_btn("sort-duration", "TIME", SongSort::Duration, cx)),
            )
    }

    /// Virtualized track list used by Songs, Favorites, Album Detail, and Artist Detail.
    fn render_library_track_list(
        &self,
        indices: Vec<usize>,
        use_album_track_numbers: bool,
        favorites_source: bool,
        playlist_context: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = indices.len();
        let multi_disc = use_album_track_numbers && {
            let mut discs = std::collections::BTreeSet::new();
            for &ix in &indices {
                discs.insert(self.library_tracks[ix].disc_number.unwrap_or(1));
            }
            discs.len() > 1
        };
        let digits = count.max(1).ilog10() + 1;
        let num_width = if multi_disc {
            44.
        } else {
            (digits as f32 * 10.).max(28.)
        };
        let anim_t = self.anim_origin.elapsed().as_secs_f32();
        let playing_path = self.playing_track_path();
        let indices_for_play = indices.clone();

        let list = uniform_list(
            "library-tracks",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|row_ix| {
                        let lib_ix = indices[row_ix];
                        let track = &this.library_tracks[lib_ix];
                        let path = track.path.clone();
                        let is_current = playing_path.as_deref() == Some(path.as_path());
                        let is_fav = this.library_store.favorites.contains(&path);
                        let menu_here =
                            this.context_menu.as_ref().is_some_and(|m| match &m.target {
                                ContextTarget::Library {
                                    path: p,
                                    playlist_row,
                                } => {
                                    p == &path
                                        && *playlist_row == playlist_context.map(|pl| (pl, row_ix))
                                }
                                ContextTarget::Queue(_) | ContextTarget::SidebarPlaylist(_) => {
                                    false
                                }
                            });

                        let is_playing_now = is_current && this.is_playing();
                        let marker = if is_playing_now {
                            Some(Icon::Play)
                        } else if is_current && this.active {
                            Some(Icon::Pause)
                        } else {
                            None
                        };

                        let num_label: SharedString = if use_album_track_numbers {
                            let tn = track.track_number.unwrap_or((row_ix + 1) as u32);
                            if multi_disc {
                                let dn = track.disc_number.unwrap_or(1);
                                format!("{dn}-{tn:02}").into()
                            } else {
                                format!("{tn}").into()
                            }
                        } else {
                            format!("{}", row_ix + 1).into()
                        };

                        let album_label: SharedString =
                            track.album.clone().unwrap_or_else(|| UNKNOWN_ALBUM.into());
                        let has_real_album = track.album.is_some();
                        let album_key = library::album_key_for(track);
                        let has_real_artist = track.artist.is_some();
                        let artist_key = library::artist_key_for(track);
                        let artist_label: SharedString = if track.tags_loaded {
                            track.display_artist().to_string().into()
                        } else {
                            "".into()
                        };
                        let drag_title = track.title.clone();
                        let drag_artist = track.artist.clone();
                        let drag_path = path.clone();

                        let play_list = indices_for_play.clone();
                        let play_btn_list = indices_for_play.clone();
                        let right_click_path = path.clone();
                        let more_path = path.clone();
                        let fav_path = path.clone();
                        let row_group: SharedString = format!("lib-tr-{row_ix}").into();

                        div()
                            .id(("lib-row", row_ix))
                            .group(row_group.clone())
                            .flex()
                            .items_center()
                            .gap_3()
                            .w_full()
                            .h(px(row_height()))
                            .pl_3()
                            .pr_7()
                            .cursor_pointer()
                            .when(is_current, |d| d.bg(rgb(palette().row_active)))
                            .when(!is_current && menu_here, |d| d.bg(rgb(ROW_HOVER)))
                            .when(!is_current, |d| d.hover(|s| s.bg(rgb(ROW_HOVER))))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    this.open_context_menu(
                                        ContextTarget::Library {
                                            path: right_click_path.clone(),
                                            playlist_row: playlist_context.map(|pl| (pl, row_ix)),
                                        },
                                        ev.position,
                                        cx,
                                    );
                                    cx.stop_propagation();
                                }),
                            )
                            .child(
                                div()
                                    .id(("lib-num-play", row_ix))
                                    .relative()
                                    .w(px(num_width))
                                    .h(px(32.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .text_sm()
                                    .text_color(rgb(if is_current {
                                        palette().accent
                                    } else {
                                        MUTED
                                    }))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if is_current && this.active {
                                            this.toggle_play(cx);
                                        } else if favorites_source {
                                            this.play_favorites_list(
                                                &play_btn_list,
                                                row_ix,
                                                false,
                                                cx,
                                            );
                                        } else {
                                            this.play_library_list(&play_btn_list, row_ix, cx);
                                        }
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .group_hover(row_group.clone(), |s| s.opacity(0.))
                                            .map(|d| match marker {
                                                Some(Icon::Play) => d.child(playing_marker(
                                                    anim_t,
                                                    palette().accent,
                                                )),
                                                Some(m) => d.child(icon(m, 14., palette().accent)),
                                                None => d.child(num_label),
                                            }),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .opacity(0.)
                                            .group_hover(row_group.clone(), |s| s.opacity(1.))
                                            .child(icon(
                                                if is_playing_now {
                                                    Icon::Pause
                                                } else {
                                                    Icon::Play
                                                },
                                                15.,
                                                if is_current { palette().accent } else { TEXT },
                                            )),
                                    ),
                            )
                            .child(thumbnail(track.thumb.clone(), thumb_size()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_color(rgb(if is_current {
                                                palette().hover
                                            } else {
                                                TEXT
                                            }))
                                            .when(is_current, |d| {
                                                d.font_weight(gpui::FontWeight::SEMIBOLD)
                                            })
                                            .child(track.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .id(("lib-artist", row_ix))
                                            .self_start()
                                            .max_w_full()
                                            .truncate()
                                            .text_sm()
                                            .text_color(rgb(if has_real_artist {
                                                MUTED
                                            } else {
                                                DIM
                                            }))
                                            .when(has_real_artist, |el| {
                                                el.hover(|s| s.text_color(rgb(TEXT)))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|_, _, _, cx| {
                                                            cx.stop_propagation()
                                                        }),
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.navigate(
                                                            NavView::ArtistDetail(
                                                                artist_key.clone(),
                                                            ),
                                                            cx,
                                                        );
                                                    }))
                                            })
                                            .child(artist_label),
                                    ),
                            )
                            .when(!use_album_track_numbers, |d| {
                                d.child(
                                    div()
                                        .id(("row-album", row_ix))
                                        .w(px(210.))
                                        .flex_none()
                                        .truncate()
                                        .text_sm()
                                        .text_color(rgb(if has_real_album { MUTED } else { DIM }))
                                        .when(has_real_album, |el| {
                                            el.hover(|s| s.text_color(rgb(TEXT)))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|_, _, _, cx| {
                                                        cx.stop_propagation()
                                                    }),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.navigate(
                                                        NavView::AlbumDetail(album_key.clone()),
                                                        cx,
                                                    );
                                                }))
                                        })
                                        .child(album_label),
                                )
                            })
                            .child(
                                div()
                                    .w(px(64.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id(("fav-lib", row_ix))
                                            .size(px(30.))
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded_full()
                                            .when(!is_fav, |d| {
                                                d.opacity(0.).group_hover(row_group.clone(), |s| {
                                                    s.opacity(1.)
                                                })
                                            })
                                            .hover(|s| s.bg(rgb(BUTTON)))
                                            .child(icon(
                                                if is_fav {
                                                    Icon::HeartFilled
                                                } else {
                                                    Icon::Heart
                                                },
                                                16.,
                                                if is_fav { palette().accent } else { MUTED },
                                            ))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.toggle_favorite_path(&fav_path, cx);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id(("more-lib", row_ix))
                                            .size(px(30.))
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded_full()
                                            .opacity(if menu_here { 1. } else { 0. })
                                            .group_hover(row_group, |s| s.opacity(1.))
                                            .hover(|s| s.bg(rgb(BUTTON)))
                                            .child(icon(Icon::More, 16., MUTED))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(
                                                    move |this, ev: &MouseDownEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        this.open_context_menu(
                                                            ContextTarget::Library {
                                                                path: more_path.clone(),
                                                                playlist_row: playlist_context
                                                                    .map(|pl| (pl, row_ix)),
                                                            },
                                                            ev.position,
                                                            cx,
                                                        );
                                                    },
                                                ),
                                            )
                                            .on_click(|_, _, cx| cx.stop_propagation()),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(54.))
                                    .flex_none()
                                    .text_right()
                                    .text_sm()
                                    .text_color(rgb(MUTED))
                                    .child(track.duration.map(format_time).unwrap_or_default()),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if favorites_source {
                                    this.play_favorites_list(&play_list, row_ix, false, cx);
                                } else {
                                    this.play_library_list(&play_list, row_ix, cx);
                                }
                            }))
                            .on_drag(
                                DraggedTrack {
                                    ix: row_ix,
                                    path: drag_path,
                                    reorderable: false,
                                    title: drag_title,
                                    artist: drag_artist,
                                    grab: Point::default(),
                                },
                                |dragged, grab, _, cx| {
                                    let mut card = dragged.clone();
                                    card.grab = grab;
                                    cx.new(|_| card)
                                },
                            )
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.library_scroll)
        .flex_1()
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
            this.close_context_menu(cx);
            this.library_smooth.on_scroll(ev.delta.precise());
            cx.notify();
        }));
        self.with_scrollbar(list.into_any_element(), ScrollTarget::Library, cx)
    }

    fn render_albums_grid(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.library_tracks.is_empty() {
            return self.render_empty_library(cx);
        }
        let total = self.view_cache.visible_albums().len();
        if total == 0 {
            return empty_placeholder(
                Icon::Disc,
                "No matching albums",
                "Try a different search term or clear the search box.",
            );
        }

        let card_w = album_card_w();
        let gap = scaled(18.);
        let pad_x = scaled(24.);
        let row_h = scaled(ALBUM_COVER + 132.);
        let usable = (f32::from(window.viewport_size().width) - self.sidebar_width()).max(200.);
        let cols = (((usable - pad_x * 2. + gap) / (card_w + gap)).floor() as usize).max(1);
        let row_count = total.div_ceil(cols);

        let grid = uniform_list(
            "albums-grid",
            row_count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                let albums = this.view_cache.visible_albums();
                range
                    .map(|row| {
                        let start = row * cols;
                        let end = (start + cols).min(albums.len());
                        div()
                            .id(("album-row", row))
                            .w_full()
                            .h(px(row_h))
                            .px(px(pad_x))
                            .pt(px(scaled(16.)))
                            .flex()
                            .items_start()
                            .gap(px(gap))
                            .children((start..end).map(|ix| render_album_card(ix, &albums[ix], cx)))
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.grid_scroll)
        .flex_1()
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
            this.grid_smooth.on_scroll(ev.delta.precise());
            cx.notify();
        }));
        self.with_scrollbar(grid.into_any_element(), ScrollTarget::Grid, cx)
    }

    fn render_album_detail(&self, key: AlbumKey, cx: &mut Context<Self>) -> AnyElement {
        let Some(album) = self
            .view_cache
            .all_albums
            .iter()
            .find(|a| a.key == key)
            .cloned()
        else {
            return empty_placeholder(Icon::Disc, "Album not found", "");
        };

        let filtered: Vec<usize> = album
            .track_indices
            .iter()
            .copied()
            .filter(|&ix| library::matches_query(&self.library_tracks[ix], &self.search_query))
            .collect();

        let artist_key = album.artist.to_lowercase();
        let has_real_artist = album.artist.as_ref() != UNKNOWN_ARTIST;
        let meta_line = {
            let mut parts = Vec::new();
            if let Some(y) = album.year {
                parts.push(format!("{y}"));
            }
            let count = album.track_indices.len();
            parts.push(format!(
                "{count} {}",
                if count == 1 { "song" } else { "songs" }
            ));
            if !album.total_duration.is_zero() {
                parts.push(format_duration_long(album.total_duration));
            }
            parts.join(" · ")
        };

        let play_all = album.track_indices.clone();
        let queue_all = album.track_indices.clone();
        let cover_key = key.clone();

        let hero = div()
            .flex()
            .items_end()
            .gap_5()
            .px_6()
            .py_4()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .child(
                div()
                    .group("album-hero-art")
                    .relative()
                    .size(px(scaled(156.)))
                    .flex_none()
                    .rounded_xl()
                    .overflow_hidden()
                    .shadow_md()
                    .map(|d| match album.thumb {
                        Some(t) => {
                            d.child(art(t).size_full().rounded_xl().object_fit(ObjectFit::Cover))
                        }
                        None => d
                            .bg(rgb(TRACK_BG))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(Icon::Disc, 48., DIM)),
                    })
                    .child(
                        div()
                            .id("album-hero-play")
                            .absolute()
                            .bottom(px(scaled(8.)))
                            .right(px(scaled(8.)))
                            .size(px(scaled(42.)))
                            .rounded_full()
                            .bg(rgb(palette().accent))
                            .hover(|s| s.bg(rgb(palette().hover)))
                            .shadow_md()
                            .cursor_pointer()
                            .opacity(0.)
                            .group_hover("album-hero-art", |s| s.opacity(1.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(Icon::Play, scaled(18.), 0xffffff))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.shuffle {
                                    this.shuffle_library_list(&play_all, cx);
                                } else {
                                    this.play_library_list(&play_all, 0, cx);
                                }
                            })),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_2xl()
                            .font_weight(gpui::FontWeight::BOLD)
                            .truncate()
                            .child(album.title),
                    )
                    .child(
                        div()
                            .id("album-hero-artist")
                            .self_start()
                            .max_w_full()
                            .text_sm()
                            .text_color(rgb(palette().accent))
                            .truncate()
                            .when(has_real_artist, |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.text_color(rgb(palette().hover)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(
                                            NavView::ArtistDetail(artist_key.clone()),
                                            cx,
                                        );
                                    }))
                            })
                            .child(album.artist),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(div().text_xs().text_color(rgb(MUTED)).child(meta_line))
                            .child(
                                div()
                                    .id("album-enqueue")
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .hover(|s| s.bg(rgb(BUTTON)).text_color(rgb(TEXT)))
                                    .child(icon(Icon::Queue, 13., MUTED))
                                    .child("Add to queue")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.enqueue_library_indices(&queue_all, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .id("album-cover-edit")
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .hover(|s| s.bg(rgb(BUTTON)).text_color(rgb(TEXT)))
                                    .child(icon(Icon::Edit, 13., MUTED))
                                    .child("Change cover")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_album_cover_editor(&cover_key, cx);
                                    })),
                            ),
                    ),
            );

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(hero)
            .child(self.render_library_track_list(filtered, true, false, None, cx))
            .into_any_element()
    }

    fn render_artists_grid(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.library_tracks.is_empty() {
            return self.render_empty_library(cx);
        }
        let total = self.view_cache.visible_artists().len();
        if total == 0 {
            return empty_placeholder(
                Icon::Users,
                "No matching artists",
                "Try a different search term or clear the search box.",
            );
        }

        let card_w = scaled(ARTIST_CARD_W);
        let gap = scaled(16.);
        let pad_x = scaled(24.);
        let row_h = scaled(128.);
        let usable = (f32::from(window.viewport_size().width) - self.sidebar_width()).max(200.);
        let cols = (((usable - pad_x * 2. + gap) / (card_w + gap)).floor() as usize).max(1);
        let row_count = total.div_ceil(cols);

        let grid = uniform_list(
            "artists-grid",
            row_count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                let artists = this.view_cache.visible_artists();
                range
                    .map(|row| {
                        let start = row * cols;
                        let end = (start + cols).min(artists.len());
                        div()
                            .id(("artist-row", row))
                            .w_full()
                            .h(px(row_h))
                            .px(px(pad_x))
                            .pt(px(scaled(14.)))
                            .flex()
                            .items_start()
                            .gap(px(gap))
                            .children(
                                (start..end).map(|ix| render_artist_card(ix, &artists[ix], cx)),
                            )
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.grid_scroll)
        .flex_1()
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
            this.grid_smooth.on_scroll(ev.delta.precise());
            cx.notify();
        }));
        self.with_scrollbar(grid.into_any_element(), ScrollTarget::Grid, cx)
    }

    fn render_artist_detail(&self, key: String, cx: &mut Context<Self>) -> AnyElement {
        let Some(artist) = self
            .view_cache
            .all_artists
            .iter()
            .find(|a| a.key == key)
            .cloned()
        else {
            return empty_placeholder(Icon::Users, "Artist not found", "");
        };

        let filtered: Vec<usize> = artist
            .track_indices
            .iter()
            .copied()
            .filter(|&ix| library::matches_query(&self.library_tracks[ix], &self.search_query))
            .collect();

        // Collect this artist's albums (sorted newest/chronological) so the
        // Artist page shows clickable Album chips right under the header.
        let mut artist_albums: Vec<library::AlbumSummary> =
            library::group_albums(&self.library_tracks, "")
                .into_iter()
                .filter(|alb| {
                    alb.artist.to_lowercase() == key
                        || alb
                            .track_indices
                            .iter()
                            .any(|&ix| library::artist_key_for(&self.library_tracks[ix]) == key)
                })
                .collect();
        artist_albums.sort_by(|a, b| a.year.cmp(&b.year).then_with(|| a.title.cmp(&b.title)));

        let count = artist.track_indices.len();
        let meta_line = format!(
            "{} {} · {} {} · {}",
            artist.album_count,
            if artist.album_count == 1 {
                "album"
            } else {
                "albums"
            },
            count,
            if count == 1 { "song" } else { "songs" },
            format_duration_long(artist.total_duration)
        );

        let play_all = artist.track_indices.clone();
        let queue_all = artist.track_indices.clone();

        let hero = div()
            .flex()
            .flex_col()
            .gap_3()
            .px_6()
            .py_4()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_5()
                    .child(
                        div()
                            .group("artist-hero-art")
                            .relative()
                            .size(px(scaled(132.)))
                            .flex_none()
                            .rounded_xl()
                            .overflow_hidden()
                            .shadow_md()
                            .map(|d| match artist.thumb {
                                Some(t) => d.child(
                                    art(t).size_full().rounded_xl().object_fit(ObjectFit::Cover),
                                ),
                                None => d
                                    .bg(rgb(TRACK_BG))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(Icon::Users, 42., DIM)),
                            })
                            .child(
                                div()
                                    .id("artist-hero-play")
                                    .absolute()
                                    .bottom(px(scaled(8.)))
                                    .right(px(scaled(8.)))
                                    .size(px(scaled(40.)))
                                    .rounded_full()
                                    .bg(rgb(palette().accent))
                                    .hover(|s| s.bg(rgb(palette().hover)))
                                    .shadow_md()
                                    .cursor_pointer()
                                    .opacity(0.)
                                    .group_hover("artist-hero-art", |s| s.opacity(1.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(Icon::Play, scaled(17.), 0xffffff))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.shuffle {
                                            this.shuffle_library_list(&play_all, cx);
                                        } else {
                                            this.play_library_list(&play_all, 0, cx);
                                        }
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .truncate()
                                    .child(artist.name),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(div().text_xs().text_color(rgb(MUTED)).child(meta_line))
                                    .child(
                                        div()
                                            .id("artist-enqueue")
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_full()
                                            .cursor_pointer()
                                            .text_xs()
                                            .text_color(rgb(MUTED))
                                            .hover(|s| s.bg(rgb(BUTTON)).text_color(rgb(TEXT)))
                                            .child(icon(Icon::Queue, 13., MUTED))
                                            .child("Add to queue")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.enqueue_library_indices(&queue_all, cx);
                                            })),
                                    ),
                            ),
                    ),
            )
            .when(!artist_albums.is_empty(), |d| {
                d.child(
                    div()
                        .id("artist-albums-strip")
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .children(artist_albums.into_iter().take(12).enumerate().map(
                            |(i, alb)| {
                                let ak = alb.key.clone();
                                let sub = match alb.year {
                                    Some(y) => format!("{y} · {} songs", alb.track_indices.len()),
                                    None => format!("{} songs", alb.track_indices.len()),
                                };
                                div()
                                    .id(("artist-alb-chip", i))
                                    .flex()
                                    .items_center()
                                    .gap_2p5()
                                    .p_1p5()
                                    .pr_3()
                                    .max_w(px(230.))
                                    .rounded_lg()
                                    .bg(rgb(BG))
                                    .border_1()
                                    .border_color(with_alpha(TRACK_BG, 0.7))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(ROW_HOVER)))
                                    .child(thumbnail(alb.thumb.clone(), scaled(38.)))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .child(alb.title),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(rgb(MUTED))
                                                    .child(sub),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(NavView::AlbumDetail(ak.clone()), cx);
                                    }))
                            },
                        )),
                )
            });

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(hero)
            .child(self.render_library_track_list(filtered, false, false, None, cx))
            .into_any_element()
    }

    fn render_user_playlist(&self, pl_ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(playlist) = self.library_store.playlists.get(pl_ix) else {
            return empty_placeholder(Icon::ListMusic, "Playlist not found", "");
        };
        let Some(cached) = self
            .view_cache
            .playlist
            .as_ref()
            .filter(|c| c.pl_ix == pl_ix)
        else {
            return empty_placeholder(Icon::ListMusic, "Playlist not found", "");
        };

        let p = palette();
        let pl_icon = playlist.icon;
        let pl_gradient = playlist.gradient;
        let cover_mode = playlist.cover_mode.clone();
        let picking_cover = self.picking_playlist_icon == Some(pl_ix);

        let count = cached.total_count;
        let total_dur = cached.total_duration;
        let row_count = cached.rows.len();

        let rename_edit = self
            .rename_edit
            .as_ref()
            .filter(|_| self.active_input == Some(ActiveInput::PlaylistName(pl_ix)));
        let title_str = if playlist.name.is_empty() {
            "Untitled".to_string()
        } else {
            playlist.name.clone()
        };
        let meta_line = if !total_dur.is_zero() {
            format!(
                "{count} {} · {}",
                if count == 1 { "song" } else { "songs" },
                format_duration_long(total_dur)
            )
        } else {
            format!("{count} {}", if count == 1 { "song" } else { "songs" })
        };

        let grid_thumbs = self
            .view_cache
            .playlist_grid_thumbs
            .get(pl_ix)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let custom_img = match &cover_mode {
            PlaylistCoverMode::Image(path) => self.playlist_custom_covers.get(path).cloned(),
            _ => None,
        };

        let cover_tile = div()
            .id("pl-hero-icon-tile")
            .group("pl-cover")
            .relative()
            .flex_none()
            .rounded_xl()
            .cursor_pointer()
            .when(picking_cover, |d| {
                d.p(px(2.))
                    .border_1()
                    .border_color(Hsla::from(rgb(p.accent)))
            })
            .on_click(
                cx.listener(move |this, _, _, cx| this.toggle_playlist_icon_picker(pl_ix, cx)),
            )
            .child(
                div()
                    .relative()
                    .size(px(scaled(PLAYLIST_HERO_ART)))
                    .rounded(px(16.))
                    .overflow_hidden()
                    .shadow_lg()
                    .child(render_playlist_cover_box(
                        playlist,
                        grid_thumbs,
                        custom_img,
                        scaled(PLAYLIST_HERO_ART),
                        16.,
                    ))
                    .child(
                        div()
                            .absolute()
                            .bottom(px(10.))
                            .right(px(10.))
                            .size(px(40.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(with_alpha(PANEL, 0.90))
                            .border_1()
                            .border_color(with_alpha(0xffffff, 0.16))
                            .shadow_md()
                            .opacity(if picking_cover { 1. } else { 0. })
                            .group_hover("pl-cover", |s| s.opacity(1.))
                            .child(icon(
                                if picking_cover {
                                    Icon::Close
                                } else {
                                    Icon::Edit
                                },
                                18.,
                                if picking_cover { p.accent } else { 0xffffff },
                            )),
                    ),
            );

        let is_icon_mode = matches!(cover_mode, PlaylistCoverMode::Icon);
        let is_grid_mode = matches!(cover_mode, PlaylistCoverMode::Grid);
        let custom_image_name = match &cover_mode {
            PlaylistCoverMode::Image(path) => Some(
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string()),
            ),
            _ => None,
        };

        let mode_pill = |id: &'static str, label: &'static str, active: bool| {
            div()
                .id(id)
                .h(px(30.))
                .px_2p5()
                .rounded_full()
                .flex()
                .items_center()
                .cursor_pointer()
                .text_xs()
                .border_1()
                .border_color(if active {
                    Hsla::from(rgb(p.accent))
                } else {
                    with_alpha(TRACK_BG, 0.8)
                })
                .bg(rgb(if active { p.row_active } else { BG }))
                .text_color(rgb(if active { p.accent } else { MUTED }))
                .when(active, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                .hover(|s| s.bg(rgb(BUTTON_HOVER)).text_color(rgb(TEXT)))
                .child(label)
        };

        let cover_picker_panel = picking_cover.then(|| {
            div()
                .mt_3()
                .p_3()
                .rounded_xl()
                .bg(rgb(BG))
                .border_1()
                .border_color(with_alpha(TRACK_BG, 0.85))
                .flex()
                .flex_col()
                .gap_2p5()
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    mode_pill("pl-mode-icon", "Icon & Gradient", is_icon_mode)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_playlist_cover_mode(
                                                pl_ix,
                                                PlaylistCoverMode::Icon,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    mode_pill("pl-mode-grid", "2×2 Album Grid", is_grid_mode)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_playlist_cover_mode(
                                                pl_ix,
                                                PlaylistCoverMode::Grid,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    mode_pill(
                                        "pl-mode-image",
                                        if custom_image_name.is_some() {
                                            "Change Image…"
                                        } else {
                                            "Custom Image…"
                                        },
                                        custom_image_name.is_some(),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.prompt_playlist_cover_image(pl_ix, cx);
                                    })),
                                ),
                        )
                        .child(
                            div()
                                .id("pl-cover-picker-close")
                                .size(px(24.))
                                .rounded_md()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(rgb(BUTTON)))
                                .child(icon(Icon::Close, 13., MUTED))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_playlist_icon_picker(pl_ix, cx);
                                })),
                        ),
                )
                .when(is_icon_mode, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .w(px(110.))
                                    .flex_none()
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .child(format!("Icon · {}", pl_icon.label())),
                            )
                            .children(PlaylistIcon::ALL.into_iter().enumerate().map(|(i, choice)| {
                                let active = choice == pl_icon;
                                div()
                                    .id(("pick-pl-icon", i))
                                    .size(px(34.))
                                    .rounded_lg()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .border_1()
                                    .border_color(if active {
                                        Hsla::from(rgb(p.accent))
                                    } else {
                                        with_alpha(TRACK_BG, 0.7)
                                    })
                                    .bg(rgb(if active { p.row_active } else { PANEL }))
                                    .hover(|s| s.bg(rgb(BUTTON_HOVER)))
                                    .child(icon(
                                        choice.icon(),
                                        17.,
                                        if active { p.accent } else { MUTED },
                                    ))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_playlist_icon(pl_ix, choice, cx);
                                    }))
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .w(px(110.))
                                    .flex_none()
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .child(format!("Gradient · {}", pl_gradient.label())),
                            )
                            .children(PlaylistGradient::ALL.into_iter().enumerate().map(
                                |(i, grad)| {
                                    let active = grad == pl_gradient;
                                    div()
                                        .id(("pick-pl-grad", i))
                                        .size(px(28.))
                                        .rounded_full()
                                        .cursor_pointer()
                                        .bg(gradient_bg(grad))
                                        .border_2()
                                        .border_color(if active {
                                            Hsla::from(rgb(0xffffff))
                                        } else {
                                            with_alpha(0xffffff, 0.15)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_playlist_gradient(pl_ix, grad, cx);
                                        }))
                                },
                            )),
                    )
                    .child({
                        let (grad_start, grad_end) = pl_gradient.stops(p.accent, p.row_active);
                        let start_target = ColorPickerTarget::PlaylistGradientStart(pl_ix);
                        let end_target = ColorPickerTarget::PlaylistGradientEnd(pl_ix);
                        let editing_start = self
                            .color_picker
                            .as_ref()
                            .is_some_and(|cp| cp.target == start_target);
                        let editing_end = self
                            .color_picker
                            .as_ref()
                            .is_some_and(|cp| cp.target == end_target);

                        let stop_chip =
                            |id: &'static str, label: &'static str, color: u32, active: bool| {
                                div()
                                    .id(id)
                                    .h(px(32.))
                                    .px_2()
                                    .rounded_lg()
                                    .bg(rgb(if active { p.row_active } else { PANEL }))
                                    .border_1()
                                    .border_color(if active {
                                        Hsla::from(rgb(p.accent))
                                    } else {
                                        with_alpha(TRACK_BG, 0.85)
                                    })
                                    .hover(|s| s.bg(rgb(BUTTON_HOVER)))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .text_color(rgb(TEXT))
                                    .child(
                                        div()
                                            .size(px(14.))
                                            .rounded(px(4.))
                                            .bg(rgb(color))
                                            .border_1()
                                            .border_color(with_alpha(0xffffff, 0.25)),
                                    )
                                    .child(label)
                                    .child(
                                        div()
                                            .text_color(rgb(MUTED))
                                            .child(color_picker::format_hex(color)),
                                    )
                            };

                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .w(px(110.))
                                            .flex_none()
                                            .text_xs()
                                            .text_color(rgb(MUTED))
                                            .child("Custom stops"),
                                    )
                                    .child(
                                        stop_chip("pl-grad-start", "Start", grad_start, editing_start)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_color_picker(
                                                    start_target,
                                                    grad_start,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("pl-grad-swap")
                                            .h(px(32.))
                                            .px_2()
                                            .rounded_lg()
                                            .bg(rgb(PANEL))
                                            .border_1()
                                            .border_color(with_alpha(TRACK_BG, 0.85))
                                            .hover(|s| s.bg(rgb(BUTTON_HOVER)))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_xs()
                                            .text_color(rgb(MUTED))
                                            .child("⇄")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.swap_playlist_gradient(pl_ix, cx);
                                            })),
                                    )
                                    .child(
                                        stop_chip("pl-grad-end", "End", grad_end, editing_end)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_color_picker(end_target, grad_end, cx);
                                            })),
                                    ),
                            )
                            .children(self.render_color_picker(
                                start_target,
                                "Gradient start colour",
                                cx,
                            ))
                            .children(self.render_color_picker(
                                end_target,
                                "Gradient end colour",
                                cx,
                            ))
                    })
                })
                .when(is_grid_mode, |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child("Automatically builds a 2×2 collage from up to 4 album covers in this playlist."),
                    )
                })
                .when_some(custom_image_name, |d, fname| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .truncate()
                            .child(format!("Using image: {fname}")),
                    )
                })
        });

        let hero = div()
            .flex()
            .flex_col()
            .px_8()
            .py_7()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .child(
                div().flex().items_end().gap_7().child(cover_tile).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(match rename_edit {
                            // Editing: an input box in place of the title.
                            Some(edit) => div()
                                .id("pl-title-edit")
                                .ml(px(-10.))
                                .px(px(8.))
                                .py_0p5()
                                .rounded_lg()
                                .bg(rgb(BUTTON))
                                .border_2()
                                .border_color(Hsla::from(rgb(p.accent)))
                                .text_3xl()
                                .font_weight(gpui::FontWeight::BOLD)
                                .cursor_text()
                                // Clicks inside keep editing (the window's
                                // mouse-down handler would commit).
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                        this.rename_mouse_down(ev, cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(name_field(
                                    edit,
                                    self.rename_layout.clone(),
                                    p.accent,
                                    scaled(46.),
                                    true,
                                ))
                                .into_any_element(),
                            // Hover shows it's editable; click to rename.
                            None => div()
                                .id("pl-title")
                                .group("pl-title")
                                .self_start()
                                .max_w_full()
                                .ml(px(-10.))
                                .px(px(8.))
                                .py_0p5()
                                .flex()
                                .items_center()
                                .gap_3()
                                .rounded_lg()
                                .border_2()
                                .border_color(gpui::transparent_black())
                                .cursor_text()
                                .hover(|s| s.bg(rgb(ROW_HOVER)))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_3xl()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .child(title_str),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .opacity(0.)
                                        .group_hover("pl-title", |s| s.opacity(1.))
                                        .child(icon(Icon::Edit, 20., MUTED)),
                                )
                                .tooltip(|_, cx| {
                                    cx.new(|_| TextTooltip("Click to rename".into())).into()
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.start_renaming_playlist(pl_ix, window, cx);
                                }))
                                .into_any_element(),
                        })
                        .child(div().text_sm().text_color(rgb(MUTED)).child(meta_line))
                        .when(row_count > 0, |d| {
                            d.child(
                                div()
                                    .pt_3()
                                    .flex()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(
                                        action_btn("pl-play", Icon::Play, "Play", true).on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.play_open_playlist(pl_ix, false, cx);
                                            }),
                                        ),
                                    )
                                    .child(
                                        action_btn("pl-shuffle", Icon::Shuffle, "Shuffle", false)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.play_open_playlist(pl_ix, true, cx);
                                            })),
                                    ),
                            )
                        }),
                ),
            )
            .children(cover_picker_panel);

        if row_count == 0 {
            let (empty_title, empty_hint) = if count == 0 {
                (
                    "This playlist is empty",
                    "Drag any song onto this playlist in the sidebar, or right-click a song to add it.",
                )
            } else {
                (
                    "No matching songs",
                    "Try a different search term or clear the search box.",
                )
            };
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(hero)
                .child(empty_placeholder(pl_icon.icon(), empty_title, empty_hint))
                .into_any_element();
        }

        let can_reorder = self.search_query.trim().is_empty();
        let digits = row_count.max(1).ilog10() + 1;
        let num_width = (digits as f32 * 10.).max(28.);
        let anim_t = self.anim_origin.elapsed().as_secs_f32();
        let playing_path = self.playing_track_path();

        let list = uniform_list(
            "user-playlist-list",
            row_count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                let Some(cached) = this
                    .view_cache
                    .playlist
                    .as_ref()
                    .filter(|c| c.pl_ix == pl_ix)
                else {
                    return Vec::new();
                };
                range
                    .filter_map(|vis_ix| {
                        let row = cached.rows.get(vis_ix)?;
                        let orig_ix = row.orig_ix;
                        let lib_track = row.lib_ix.and_then(|ix| this.library_tracks.get(ix));
                        let path = lib_track
                            .map(|t| t.path.clone())
                            .unwrap_or_else(|| row.fallback_path.clone());
                        let title: SharedString = lib_track
                            .map(|t| t.title.clone())
                            .unwrap_or_else(|| file_title(&path).into());
                        let artist_opt = lib_track.and_then(|t| t.artist.clone());
                        let has_real_artist = artist_opt.is_some();
                        let artist_key = lib_track.map(library::artist_key_for).unwrap_or_default();
                        let display_artist = lib_track
                            .map(|t| t.display_artist().to_string())
                            .unwrap_or_else(|| UNKNOWN_ARTIST.to_string());
                        let album_label: SharedString = lib_track
                            .and_then(|t| t.album.clone())
                            .unwrap_or_else(|| UNKNOWN_ALBUM.into());
                        let has_real_album = lib_track.and_then(|t| t.album.as_ref()).is_some();
                        let album_key = lib_track.map(library::album_key_for);
                        let thumb = lib_track.and_then(|t| t.thumb.clone());
                        let duration = lib_track.and_then(|t| t.duration);

                        let is_current = playing_path.as_deref() == Some(path.as_path());
                        let is_playing_now = is_current && this.is_playing();
                        let is_fav = this.library_store.favorites.contains(&path);
                        let menu_here =
                            this.context_menu.as_ref().is_some_and(|m| match &m.target {
                                ContextTarget::Library {
                                    path: p,
                                    playlist_row,
                                } => p == &path && *playlist_row == Some((pl_ix, orig_ix)),
                                ContextTarget::Queue(_) | ContextTarget::SidebarPlaylist(_) => {
                                    false
                                }
                            });
                        let dragging_from =
                            this.drag.as_ref().filter(|_| can_reorder).map(|d| d.from);
                        let indicator = this.drag.as_ref().filter(|_| can_reorder).and_then(|d| {
                            let (from, gap) = (d.from, d.gap?);
                            if gap == from || gap == from + 1 {
                                None
                            } else if gap == vis_ix {
                                Some(true)
                            } else if gap == vis_ix + 1 && vis_ix + 1 == row_count {
                                Some(false)
                            } else {
                                None
                            }
                        });

                        let marker = if is_playing_now {
                            Some(Icon::Play)
                        } else if is_current && this.active {
                            Some(Icon::Pause)
                        } else {
                            None
                        };

                        let right_path = path.clone();
                        let more_path = path.clone();
                        let fav_path = path.clone();
                        let drag_path = path.clone();
                        let row_group: SharedString = format!("upl-tr-{vis_ix}").into();

                        Some(
                            div()
                                .id(("upl-row", vis_ix))
                                .group(row_group.clone())
                                .relative()
                                .flex()
                                .items_center()
                                .gap_3()
                                .w_full()
                                .h(px(row_height()))
                                .pl_3()
                                .pr_7()
                                .cursor_pointer()
                                .when(is_current, |d| d.bg(rgb(palette().row_active)))
                                .when(!is_current && menu_here, |d| d.bg(rgb(ROW_HOVER)))
                                .when(!is_current, |d| d.hover(|s| s.bg(rgb(ROW_HOVER))))
                                .when(dragging_from == Some(vis_ix), |d| d.opacity(0.35))
                                .on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                        this.open_context_menu(
                                            ContextTarget::Library {
                                                path: right_path.clone(),
                                                playlist_row: Some((pl_ix, orig_ix)),
                                            },
                                            ev.position,
                                            cx,
                                        );
                                        cx.stop_propagation();
                                    }),
                                )
                                .child(
                                    div()
                                        .id(("upl-num-play", vis_ix))
                                        .relative()
                                        .w(px(num_width))
                                        .h(px(32.))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_full()
                                        .text_sm()
                                        .text_color(rgb(if is_current {
                                            palette().accent
                                        } else {
                                            MUTED
                                        }))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            if is_current && this.active {
                                                this.toggle_play(cx);
                                            } else if let Some(paths) = this
                                                .view_cache
                                                .playlist
                                                .as_ref()
                                                .filter(|c| c.pl_ix == pl_ix)
                                                .map(|c| c.visible_paths.clone())
                                            {
                                                this.play_playlist(
                                                    pl_ix, &paths, vis_ix, false, cx,
                                                );
                                            }
                                        }))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .group_hover(row_group.clone(), |s| s.opacity(0.))
                                                .map(|d| match marker {
                                                    Some(Icon::Play) => d.child(playing_marker(
                                                        anim_t,
                                                        palette().accent,
                                                    )),
                                                    Some(m) => {
                                                        d.child(icon(m, 14., palette().accent))
                                                    }
                                                    None => d.child(SharedString::from(format!(
                                                        "{}",
                                                        orig_ix + 1
                                                    ))),
                                                }),
                                        )
                                        .child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .opacity(0.)
                                                .group_hover(row_group.clone(), |s| s.opacity(1.))
                                                .child(icon(
                                                    if is_playing_now {
                                                        Icon::Pause
                                                    } else {
                                                        Icon::Play
                                                    },
                                                    15.,
                                                    if is_current {
                                                        palette().accent
                                                    } else {
                                                        TEXT
                                                    },
                                                )),
                                        ),
                                )
                                .child(thumbnail(thumb, thumb_size()))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_color(rgb(if is_current {
                                                    palette().hover
                                                } else {
                                                    TEXT
                                                }))
                                                .when(is_current, |d| {
                                                    d.font_weight(gpui::FontWeight::SEMIBOLD)
                                                })
                                                .child(title.clone()),
                                        )
                                        .child(
                                            div()
                                                .id(("upl-artist", vis_ix))
                                                .self_start()
                                                .max_w_full()
                                                .truncate()
                                                .text_sm()
                                                .text_color(rgb(if has_real_artist {
                                                    MUTED
                                                } else {
                                                    DIM
                                                }))
                                                .when(has_real_artist, |el| {
                                                    el.hover(|s| s.text_color(rgb(TEXT)))
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|_, _, _, cx| {
                                                                cx.stop_propagation()
                                                            }),
                                                        )
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                cx.stop_propagation();
                                                                this.navigate(
                                                                    NavView::ArtistDetail(
                                                                        artist_key.clone(),
                                                                    ),
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                })
                                                .child(display_artist),
                                        ),
                                )
                                .child(
                                    div()
                                        .id(("upl-album", vis_ix))
                                        .w(px(210.))
                                        .flex_none()
                                        .truncate()
                                        .text_sm()
                                        .text_color(rgb(if has_real_album { MUTED } else { DIM }))
                                        .when_some(
                                            album_key.filter(|_| has_real_album),
                                            |el, ak| {
                                                el.hover(|s| s.text_color(rgb(TEXT)))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|_, _, _, cx| {
                                                            cx.stop_propagation()
                                                        }),
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.navigate(
                                                            NavView::AlbumDetail(ak.clone()),
                                                            cx,
                                                        );
                                                    }))
                                            },
                                        )
                                        .child(album_label),
                                )
                                .child(
                                    div()
                                        .w(px(64.))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_end()
                                        .gap_1()
                                        .child(
                                            div()
                                                .id(("fav-upl", vis_ix))
                                                .size(px(30.))
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded_full()
                                                .when(!is_fav, |d| {
                                                    d.opacity(0.)
                                                        .group_hover(row_group.clone(), |s| {
                                                            s.opacity(1.)
                                                        })
                                                })
                                                .hover(|s| s.bg(rgb(BUTTON)))
                                                .child(icon(
                                                    if is_fav {
                                                        Icon::HeartFilled
                                                    } else {
                                                        Icon::Heart
                                                    },
                                                    16.,
                                                    if is_fav { palette().accent } else { MUTED },
                                                ))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|_, _, _, cx| {
                                                        cx.stop_propagation()
                                                    }),
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.toggle_favorite_path(&fav_path, cx);
                                                })),
                                        )
                                        .child(
                                            div()
                                                .id(("more-upl", vis_ix))
                                                .size(px(30.))
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded_full()
                                                .opacity(if menu_here { 1. } else { 0. })
                                                .group_hover(row_group, |s| s.opacity(1.))
                                                .hover(|s| s.bg(rgb(BUTTON)))
                                                .child(icon(Icon::More, 16., MUTED))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(
                                                        move |this, ev: &MouseDownEvent, _, cx| {
                                                            cx.stop_propagation();
                                                            this.open_context_menu(
                                                                ContextTarget::Library {
                                                                    path: more_path.clone(),
                                                                    playlist_row: Some((
                                                                        pl_ix, orig_ix,
                                                                    )),
                                                                },
                                                                ev.position,
                                                                cx,
                                                            );
                                                        },
                                                    ),
                                                )
                                                .on_click(|_, _, cx| cx.stop_propagation()),
                                        ),
                                )
                                .child(
                                    div()
                                        .w(px(54.))
                                        .flex_none()
                                        .text_right()
                                        .text_sm()
                                        .text_color(rgb(MUTED))
                                        .child(duration.map(format_time).unwrap_or_default()),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(paths) = this
                                        .view_cache
                                        .playlist
                                        .as_ref()
                                        .filter(|c| c.pl_ix == pl_ix)
                                        .map(|c| c.visible_paths.clone())
                                    {
                                        this.play_playlist(pl_ix, &paths, vis_ix, false, cx);
                                    }
                                }))
                                .when_some(indicator, |d, at_top| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .left(px(12.))
                                            .right(px(12.))
                                            .h(px(2.))
                                            .rounded_full()
                                            .bg(rgb(palette().accent))
                                            .map(|l| {
                                                if at_top {
                                                    l.top(px(-1.))
                                                } else {
                                                    l.bottom(px(-1.))
                                                }
                                            }),
                                    )
                                })
                                .on_drag(
                                    DraggedTrack {
                                        ix: vis_ix,
                                        path: drag_path,
                                        reorderable: can_reorder,
                                        title,
                                        artist: artist_opt,
                                        grab: Point::default(),
                                    },
                                    |dragged, grab, _, cx| {
                                        let mut card = dragged.clone();
                                        card.grab = grab;
                                        cx.new(|_| card)
                                    },
                                ),
                        )
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.library_scroll)
        .flex_1()
        .on_drag_move(
            cx.listener(move |this, ev: &DragMoveEvent<DraggedTrack>, _, cx| {
                if !can_reorder || !ev.drag(cx).reorderable {
                    return;
                }
                let from = ev.drag(cx).ix;
                let drag = this.drag.get_or_insert(PlaylistDrag {
                    from,
                    gap: None,
                    pointer: ev.event.position,
                    list: ev.bounds,
                    last_frame: None,
                });
                drag.pointer = ev.event.position;
                drag.list = ev.bounds;
                this.context_menu = None;
                this.update_drop_gap_for(row_count, &this.library_scroll.clone());
                cx.notify();
            }),
        )
        .on_drop(cx.listener(move |this, dragged: &DraggedTrack, _, cx| {
            if dragged.reorderable
                && let Some(gap) = this.drag.take().and_then(|d| d.gap)
            {
                this.move_user_playlist_track(pl_ix, dragged.ix, gap, cx);
            } else {
                this.drag = None;
            }
            cx.notify();
        }))
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
            this.close_context_menu(cx);
            this.library_smooth.on_scroll(ev.delta.precise());
            cx.notify();
        }));

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(hero)
            .child(self.with_scrollbar(list.into_any_element(), ScrollTarget::Library, cx))
            .into_any_element()
    }

    fn render_queue(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.tracks.is_empty() {
            return empty_placeholder(
                Icon::Queue,
                "Playback queue is empty",
                "Play any song, album or artist from your Library, or drop audio files here.",
            );
        }

        let query = self.search_query.trim().to_lowercase();
        let can_reorder = query.is_empty();
        let visible_indices: Vec<usize> = if can_reorder {
            (0..self.tracks.len()).collect()
        } else {
            let terms: Vec<&str> = query.split_whitespace().collect();
            self.tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| {
                    terms.iter().all(|term| {
                        t.title.to_lowercase().contains(term)
                            || t.artist
                                .as_ref()
                                .is_some_and(|a| a.to_lowercase().contains(term))
                            || t.album
                                .as_ref()
                                .is_some_and(|a| a.to_lowercase().contains(term))
                    })
                })
                .map(|(i, _)| i)
                .collect()
        };

        if visible_indices.is_empty() {
            return empty_placeholder(
                Icon::Search,
                "No matching tracks in queue",
                "Try a different filter term or clear the filter box.",
            );
        }

        let digits = self.tracks.len().max(1).ilog10() + 1;
        let num_width = (digits as f32 * 10.).max(28.);
        let anim_t = self.anim_origin.elapsed().as_secs_f32();
        let row_count = visible_indices.len();

        let list = uniform_list(
            "playlist",
            row_count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|vis_ix| {
                        let ix = visible_indices[vis_ix];
                        let track = &this.tracks[ix];
                        let is_current = this.current == Some(ix);
                        let is_playing_now = is_current && this.is_playing();
                        let is_fav = this.library_store.favorites.contains(&track.path);
                        let fav_path = track.path.clone();
                        let drag_path = track.path.clone();
                        let menu_row = this.context_menu.as_ref().and_then(|m| match m.target {
                            ContextTarget::Queue(q) => Some(q),
                            ContextTarget::Library { .. } | ContextTarget::SidebarPlaylist(_) => {
                                None
                            }
                        });
                        let menu_here = menu_row == Some(ix);
                        let up_next_pos = this.up_next_queue.iter().position(|&id| id == track.id);
                        let dragging_from =
                            this.drag.as_ref().filter(|_| can_reorder).map(|d| d.from);
                        let indicator = this.drag.as_ref().filter(|_| can_reorder).and_then(|d| {
                            let (from, gap) = (d.from, d.gap?);
                            if gap == from || gap == from + 1 {
                                None
                            } else if gap == ix {
                                Some(true)
                            } else if gap == ix + 1 && ix + 1 == this.tracks.len() {
                                Some(false)
                            } else {
                                None
                            }
                        });
                        let marker = if is_playing_now {
                            Some(Icon::Play)
                        } else if is_current && this.active {
                            Some(Icon::Pause)
                        } else {
                            None
                        };
                        let lib_entry = this
                            .library_by_path
                            .get(&track.path)
                            .map(|&li| &this.library_tracks[li]);
                        let artist_key = lib_entry
                            .filter(|lt| lt.artist.is_some())
                            .map(library::artist_key_for);
                        let album_key = lib_entry
                            .filter(|lt| lt.album.is_some())
                            .map(library::album_key_for);
                        let album_label: SharedString =
                            track.album.clone().unwrap_or_else(|| UNKNOWN_ALBUM.into());
                        let has_real_album = track.album.is_some();
                        let artist: SharedString = match &track.artist {
                            Some(artist) => artist.clone(),
                            None if track.tags_loaded => UNKNOWN_ARTIST.into(),
                            None => "".into(),
                        };
                        let row_group: SharedString = format!("q-tr-{ix}").into();

                        div()
                            .id(ix)
                            .group(row_group.clone())
                            .flex()
                            .items_center()
                            .gap_3()
                            .w_full()
                            .h(px(row_height()))
                            .pl_3()
                            .pr_7()
                            .cursor_pointer()
                            .when(is_current, |d| d.bg(rgb(palette().row_active)))
                            .when(!is_current && menu_here, |d| d.bg(rgb(ROW_HOVER)))
                            .when(!is_current, |d| d.hover(|s| s.bg(rgb(ROW_HOVER))))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    this.open_context_menu(
                                        ContextTarget::Queue(ix),
                                        ev.position,
                                        cx,
                                    );
                                    cx.stop_propagation();
                                }),
                            )
                            .child(
                                div()
                                    .id(("q-num-play", ix))
                                    .relative()
                                    .w(px(num_width))
                                    .h(px(32.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .text_sm()
                                    .text_color(rgb(if is_current {
                                        palette().accent
                                    } else {
                                        MUTED
                                    }))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        if is_current && this.active {
                                            this.toggle_play(cx);
                                        } else {
                                            this.play_index(ix, cx);
                                        }
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .group_hover(row_group.clone(), |s| s.opacity(0.))
                                            .map(|d| match marker {
                                                Some(Icon::Play) => d.child(playing_marker(
                                                    anim_t,
                                                    palette().accent,
                                                )),
                                                Some(m) => d.child(icon(m, 14., palette().accent)),
                                                None => d.child(SharedString::from(format!(
                                                    "{}",
                                                    ix + 1
                                                ))),
                                            }),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .opacity(0.)
                                            .group_hover(row_group.clone(), |s| s.opacity(1.))
                                            .child(icon(
                                                if is_playing_now {
                                                    Icon::Pause
                                                } else {
                                                    Icon::Play
                                                },
                                                15.,
                                                if is_current { palette().accent } else { TEXT },
                                            )),
                                    ),
                            )
                            .child(thumbnail(track.thumb.clone(), thumb_size()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_color(rgb(if is_current {
                                                palette().hover
                                            } else {
                                                TEXT
                                            }))
                                            .when(is_current, |d| {
                                                d.font_weight(gpui::FontWeight::SEMIBOLD)
                                            })
                                            .child(track.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .id(("q-artist", ix))
                                            .self_start()
                                            .max_w_full()
                                            .truncate()
                                            .text_sm()
                                            .text_color(rgb(if track.artist.is_some() {
                                                MUTED
                                            } else {
                                                DIM
                                            }))
                                            .when_some(artist_key, |el, ark| {
                                                el.hover(|s| s.text_color(rgb(TEXT)))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|_, _, _, cx| {
                                                            cx.stop_propagation()
                                                        }),
                                                    )
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.navigate(
                                                            NavView::ArtistDetail(ark.clone()),
                                                            cx,
                                                        );
                                                    }))
                                            })
                                            .child(artist),
                                    ),
                            )
                            .when_some(up_next_pos.filter(|_| !is_current), |d, pos| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(rgb(palette().row_active))
                                        .text_xs()
                                        .text_color(rgb(palette().accent))
                                        .child(format!("Next #{}", pos + 1)),
                                )
                            })
                            .child(
                                div()
                                    .id(("q-album", ix))
                                    .w(px(210.))
                                    .flex_none()
                                    .truncate()
                                    .text_sm()
                                    .text_color(rgb(if has_real_album { MUTED } else { DIM }))
                                    .when_some(album_key, |el, ak| {
                                        el.hover(|s| s.text_color(rgb(TEXT)))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.navigate(NavView::AlbumDetail(ak.clone()), cx);
                                            }))
                                    })
                                    .child(album_label),
                            )
                            .child(
                                div()
                                    .w(px(64.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id(("fav-queue", ix))
                                            .size(px(30.))
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded_full()
                                            .when(!is_fav, |d| {
                                                d.opacity(0.).group_hover(row_group.clone(), |s| {
                                                    s.opacity(1.)
                                                })
                                            })
                                            .hover(|s| s.bg(rgb(BUTTON)))
                                            .child(icon(
                                                if is_fav {
                                                    Icon::HeartFilled
                                                } else {
                                                    Icon::Heart
                                                },
                                                16.,
                                                if is_fav { palette().accent } else { MUTED },
                                            ))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.toggle_favorite_path(&fav_path, cx);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id(("more-queue", ix))
                                            .size(px(30.))
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded_full()
                                            .opacity(if menu_here { 1. } else { 0. })
                                            .group_hover(row_group, |s| s.opacity(1.))
                                            .hover(|s| s.bg(rgb(BUTTON)))
                                            .child(icon(Icon::More, 16., MUTED))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(
                                                    move |this, ev: &MouseDownEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        this.open_context_menu(
                                                            ContextTarget::Queue(ix),
                                                            ev.position,
                                                            cx,
                                                        );
                                                    },
                                                ),
                                            )
                                            .on_click(|_, _, cx| cx.stop_propagation()),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(54.))
                                    .flex_none()
                                    .text_right()
                                    .text_sm()
                                    .text_color(rgb(MUTED))
                                    .child(track.duration.map(format_time).unwrap_or_default()),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.play_index(ix, cx)))
                            // ---- drag to reorder or drop onto sidebar playlist ----
                            .relative()
                            .when(dragging_from == Some(ix), |d| d.opacity(0.35))
                            .when_some(indicator, |d, at_top| {
                                d.child(
                                    div()
                                        .absolute()
                                        .left(px(12.))
                                        .right(px(12.))
                                        .h(px(2.))
                                        .rounded_full()
                                        .bg(rgb(palette().accent))
                                        .map(|l| {
                                            if at_top {
                                                l.top(px(-1.))
                                            } else {
                                                l.bottom(px(-1.))
                                            }
                                        }),
                                )
                            })
                            .on_drag(
                                DraggedTrack {
                                    ix,
                                    path: drag_path,
                                    reorderable: can_reorder,
                                    title: track.title.clone(),
                                    artist: track.artist.clone(),
                                    grab: Point::default(),
                                },
                                |dragged, grab, _, cx| {
                                    let mut card = dragged.clone();
                                    card.grab = grab;
                                    cx.new(|_| card)
                                },
                            )
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.playlist_scroll)
        .flex_1()
        .on_drag_move(
            cx.listener(move |this, ev: &DragMoveEvent<DraggedTrack>, _, cx| {
                if !can_reorder || !ev.drag(cx).reorderable {
                    return;
                }
                let from = ev.drag(cx).ix;
                let drag = this.drag.get_or_insert(PlaylistDrag {
                    from,
                    gap: None,
                    pointer: ev.event.position,
                    list: ev.bounds,
                    last_frame: None,
                });
                drag.pointer = ev.event.position;
                drag.list = ev.bounds;
                this.context_menu = None;
                this.update_drop_gap();
                cx.notify();
            }),
        )
        .on_drop(cx.listener(move |this, dragged: &DraggedTrack, _, cx| {
            if can_reorder
                && dragged.reorderable
                && let Some(gap) = this.drag.take().and_then(|d| d.gap)
            {
                this.move_track(dragged.ix, gap, cx);
            } else {
                this.drag = None;
            }
            cx.notify();
        }))
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
            this.close_context_menu(cx);
            this.playlist_smooth.on_scroll(ev.delta.precise());
            cx.notify();
        }));
        self.with_scrollbar(list.into_any_element(), ScrollTarget::Queue, cx)
    }

    /// Floating right-click menu for a Library track, Queue entry, or Sidebar playlist.
    pub(crate) fn render_context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.context_menu.as_ref()?;
        let target = menu.target.clone();
        let position = menu.position;
        let separator = || div().h(px(1.)).mx_2().my_1().bg(rgb(TRACK_BG));

        if let ContextTarget::SidebarPlaylist(pl_ix) = target {
            let pl = self.library_store.playlists.get(pl_ix)?;
            let name = if pl.name.is_empty() {
                "Untitled".to_string()
            } else {
                pl.name.clone()
            };
            let pl_icon = pl.icon;
            let count = pl.tracks.len();
            let subtitle = format!("{count} {}", if count == 1 { "song" } else { "songs" });
            let paths_play = pl.tracks.clone();
            let paths_shuffle = pl.tracks.clone();
            let paths_queue = pl.tracks.clone();
            let grid_thumbs = self
                .view_cache
                .playlist_grid_thumbs
                .get(pl_ix)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let custom_img = match &pl.cover_mode {
                PlaylistCoverMode::Image(path) => self.playlist_custom_covers.get(path).cloned(),
                _ => None,
            };
            let header_badge = render_playlist_cover_box(pl, grid_thumbs, custom_img, 28., 6.);

            let body = div()
                .id("context-menu")
                .occlude()
                .min_w(px(215.))
                .p_1()
                .flex()
                .flex_col()
                .bg(rgb(PANEL))
                .border_1()
                .border_color(Hsla::from(rgb(TRACK_BG)))
                .rounded_lg()
                .shadow_lg()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .px_3()
                        .pt_1()
                        .pb_1p5()
                        .max_w(px(235.))
                        .child(header_badge)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(name),
                                )
                                .child(div().text_xs().text_color(rgb(MUTED)).child(subtitle)),
                        ),
                )
                .when(!paths_play.is_empty(), |d| {
                    d.child(separator())
                        .child(
                            menu_row_el("pl-menu-play", Icon::Play, "Play", false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.play_playlist(pl_ix, &paths_play, 0, false, cx);
                                }),
                            ),
                        )
                        .child(
                            menu_row_el("pl-menu-shuffle", Icon::Shuffle, "Shuffle", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.play_playlist(pl_ix, &paths_shuffle, 0, true, cx);
                                })),
                        )
                        .child(
                            menu_row_el("pl-menu-queue", Icon::Queue, "Add to queue", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.enqueue_paths(paths_queue.clone(), cx);
                                })),
                        )
                })
                .child(separator())
                .child(
                    menu_row_el("pl-menu-icon", pl_icon.icon(), "Customize cover…", false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.navigate(NavView::Playlist(pl_ix), cx);
                            this.picking_playlist_icon = Some(pl_ix);
                            cx.notify();
                        })),
                )
                .child(
                    menu_row_el("pl-menu-rename", Icon::Edit, "Rename", false).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.context_menu = None;
                            this.start_renaming_playlist(pl_ix, window, cx);
                        }),
                    ),
                )
                .child(
                    menu_row_el("pl-menu-dup", Icon::Copy, "Duplicate", false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.duplicate_playlist(pl_ix, cx);
                        }),
                    ),
                )
                .child(separator())
                .child(
                    menu_row_el("pl-menu-delete", Icon::Trash, "Delete playlist", true).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.delete_playlist(pl_ix, cx);
                        }),
                    ),
                )
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_context_menu(cx)));

            return Some(
                deferred(
                    anchored()
                        .position(position)
                        .snap_to_window_with_margin(px(8.))
                        .child(body),
                )
                .with_priority(1)
                .into_any_element(),
            );
        }

        let (path, title, artist, album_key, artist_key, queue_ix, playlist_row) = match &target {
            ContextTarget::Queue(ix) => {
                let t = self.tracks.get(*ix)?;
                let lib = self
                    .library_by_path
                    .get(&t.path)
                    .map(|&i| &self.library_tracks[i]);
                (
                    t.path.clone(),
                    t.title.clone(),
                    t.artist.clone(),
                    lib.filter(|l| l.album.is_some())
                        .map(library::album_key_for),
                    lib.filter(|l| l.artist.is_some())
                        .map(library::artist_key_for),
                    Some(*ix),
                    None,
                )
            }
            ContextTarget::Library { path, playlist_row } => {
                let lib = self
                    .library_by_path
                    .get(path)
                    .map(|&i| &self.library_tracks[i]);
                let title = lib
                    .map(|l| l.title.clone())
                    .unwrap_or_else(|| crate::files::file_title(path).into());
                let artist = lib.and_then(|l| l.artist.clone());
                (
                    path.clone(),
                    title,
                    artist,
                    lib.filter(|l| l.album.is_some())
                        .map(library::album_key_for),
                    lib.filter(|l| l.artist.is_some())
                        .map(library::artist_key_for),
                    None,
                    *playlist_row,
                )
            }
            ContextTarget::SidebarPlaylist(_) => unreachable!(),
        };

        let is_playing_this = match queue_ix {
            Some(ix) => self.current == Some(ix) && self.active,
            None => self.playing_track_path().as_deref() == Some(path.as_path()) && self.active,
        };
        let paused = self.engine.as_ref().is_some_and(|e| e.is_paused());
        let (play_icon, play_label) = match (is_playing_this, paused) {
            (true, false) => (Icon::Pause, "Pause"),
            (true, true) => (Icon::Play, "Resume"),
            _ => (Icon::Play, "Play"),
        };
        let is_fav = self.library_store.favorites.contains(&path);

        let header = div()
            .flex()
            .flex_col()
            .px_3()
            .pt_1()
            .pb_1p5()
            .max_w(px(250.))
            .child(
                div()
                    .truncate()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title),
            )
            .when_some(artist, |d, a| {
                d.child(div().truncate().text_xs().text_color(rgb(MUTED)).child(a))
            });

        let play_path = path.clone();
        let next_path = path.clone();
        let enqueue_path = path.clone();
        let fav_path = path.clone();
        let info_path = path.clone();
        let edit_path = path.clone();
        let reveal_path = path.clone();
        let copy_path = path.clone();
        let new_pl_path = path.clone();

        let mut body = div()
            .id("context-menu")
            .occlude()
            .min_w(px(230.))
            .p_1()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .rounded_lg()
            .shadow_lg()
            .child(header)
            .child(separator())
            .child(
                menu_row_el("menu-play", play_icon, play_label, false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        if is_playing_this {
                            this.toggle_play(cx);
                        } else if let Some(ix) = queue_ix {
                            this.play_index(ix, cx);
                        } else {
                            this.play_single_path(play_path.clone(), cx);
                        }
                    },
                )),
            )
            .child(
                menu_row_el("menu-play-next", Icon::Next, "Play next", false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        if let Some(ix) = queue_ix {
                            this.play_next(ix, cx);
                        } else {
                            this.queue_path_next(next_path.clone(), cx);
                        }
                    }),
                ),
            )
            .when(queue_ix.is_none(), |d| {
                d.child(
                    menu_row_el("menu-enqueue", Icon::Queue, "Add to queue", false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.enqueue_paths(vec![enqueue_path.clone()], cx);
                        }),
                    ),
                )
            })
            .child(
                menu_row_el(
                    "menu-fav",
                    if is_fav {
                        Icon::HeartFilled
                    } else {
                        Icon::Heart
                    },
                    if is_fav {
                        "Remove from Favorites"
                    } else {
                        "Add to Favorites"
                    },
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.toggle_favorite_path(&fav_path, cx);
                })),
            );

        if album_key.is_some() || artist_key.is_some() {
            body =
                body.child(separator())
                    .when_some(album_key, |d, ak| {
                        d.child(
                            menu_row_el("menu-go-album", Icon::Disc, "Go to album", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.navigate(NavView::AlbumDetail(ak.clone()), cx);
                                })),
                        )
                    })
                    .when_some(artist_key, |d, ark| {
                        d.child(
                            menu_row_el("menu-go-artist", Icon::Users, "Go to artist", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.navigate(NavView::ArtistDetail(ark.clone()), cx);
                                })),
                        )
                    });
        }

        // Add / toggle in ALL playlists (scrollable when you have many, with a
        // checkmark showing which playlists already contain this song).
        body = body.child(separator());
        if !self.library_store.playlists.is_empty() {
            let p_acc = palette().accent;
            let mut pl_scroll = div()
                .id("menu-playlists-scroll")
                .max_h(px(184.))
                .overflow_y_scroll()
                .flex()
                .flex_col();
            let mut any_row = false;
            for (pl_ix, pl) in self.library_store.playlists.iter().enumerate() {
                if playlist_row.is_some_and(|(cur_pl, _)| cur_pl == pl_ix) {
                    continue;
                }
                any_row = true;
                let in_pl = pl.tracks.contains(&path);
                let pl_name = if pl.name.is_empty() {
                    "Untitled".to_string()
                } else {
                    pl.name.clone()
                };
                let toggle_path = path.clone();
                let row = div()
                    .id(("menu-add-pl", pl_ix))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .h(px(34.))
                    .rounded_md()
                    .cursor_pointer()
                    .text_sm()
                    .text_color(rgb(if in_pl { p_acc } else { TEXT }))
                    .hover(|s| s.bg(rgb(ROW_HOVER)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(icon(pl.icon.icon(), 16., if in_pl { p_acc } else { MUTED }))
                            .child(div().truncate().child(pl_name)),
                    )
                    .when(in_pl, |d| d.child(icon(Icon::Check, 15., p_acc)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.toggle_path_in_playlist(pl_ix, toggle_path.clone(), cx);
                    }));
                pl_scroll = pl_scroll.child(row);
            }
            if any_row {
                body = body
                    .child(
                        div()
                            .px_3()
                            .pt_1()
                            .pb_0p5()
                            .text_xs()
                            .text_color(rgb(DIM))
                            .child("Playlists"),
                    )
                    .child(pl_scroll);
            }
        }
        body = body.child(
            menu_row_el("menu-new-pl", Icon::Plus, "New playlist with song", false).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.create_playlist(Some(vec![new_pl_path.clone()]), cx);
                }),
            ),
        );

        body = body
            .child(separator())
            .child(
                menu_row_el("menu-edit", Icon::Edit, "Edit tags and cover…", false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.open_tag_editor(edit_path.clone(), cx);
                    }),
                ),
            )
            .child(
                menu_row_el("menu-info", Icon::Info, "Track info…", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.open_track_info(info_path.clone(), cx);
                    },
                )),
            )
            .child(
                menu_row_el("menu-reveal", Icon::Folder, "Show in folder", false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        cx.reveal_path(&reveal_path);
                        cx.notify();
                    }),
                ),
            )
            .child(
                menu_row_el("menu-copy", Icon::Copy, "Copy file path", false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            copy_path.display().to_string(),
                        ));
                        cx.notify();
                    }),
                ),
            );

        if let Some(ix) = queue_ix {
            body = body.child(separator()).child(
                menu_row_el("menu-remove-q", Icon::Trash, "Remove from queue", true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.remove_track(ix, cx);
                    }),
                ),
            );
        } else if let Some((pl_ix, row_ix)) = playlist_row {
            body = body.child(separator()).child(
                menu_row_el("menu-remove-pl", Icon::Trash, "Remove from playlist", true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.remove_from_user_playlist(pl_ix, row_ix, cx);
                    }),
                ),
            );
        } else if self.library_store.standalone_files.contains(&path) {
            let rm_path = path.clone();
            body = body.child(separator()).child(
                menu_row_el("menu-remove-lib", Icon::Trash, "Remove from library", true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.remove_standalone_from_library(&rm_path, cx);
                    }),
                ),
            );
        }

        let body =
            body.on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_context_menu(cx)));

        Some(
            deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(8.))
                    .child(body),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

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

fn gradient_bg(gradient: PlaylistGradient) -> gpui::Background {
    let p = palette();
    let (start, end) = gradient.stops(p.accent, p.row_active);
    linear_gradient(
        135.,
        linear_color_stop(rgb(start), 0.),
        linear_color_stop(rgb(end), 1.),
    )
}

fn render_playlist_cover_box(
    pl: &UserPlaylist,
    grid_thumbs: &[Arc<gpui::Image>],
    custom_img: Option<Arc<gpui::Image>>,
    size: f32,
    radius: f32,
) -> Div {
    let base = div()
        .size(px(size))
        .flex_none()
        .rounded(px(radius))
        .overflow_hidden();

    match &pl.cover_mode {
        PlaylistCoverMode::Image(_) => {
            if let Some(img_arc) = custom_img {
                return base.child(
                    art(img_arc)
                        .size_full()
                        .rounded(px(radius))
                        .object_fit(ObjectFit::Cover),
                );
            }
        }
        PlaylistCoverMode::Grid => {
            if grid_thumbs.len() == 1 {
                return base.child(
                    art(grid_thumbs[0].clone())
                        .size_full()
                        .rounded(px(radius))
                        .object_fit(ObjectFit::Cover),
                );
            } else if grid_thumbs.len() >= 2 {
                let cells: [Arc<gpui::Image>; 4] = match grid_thumbs.len() {
                    2 => [
                        grid_thumbs[0].clone(),
                        grid_thumbs[1].clone(),
                        grid_thumbs[1].clone(),
                        grid_thumbs[0].clone(),
                    ],
                    3 => [
                        grid_thumbs[0].clone(),
                        grid_thumbs[1].clone(),
                        grid_thumbs[2].clone(),
                        grid_thumbs[0].clone(),
                    ],
                    _ => [
                        grid_thumbs[0].clone(),
                        grid_thumbs[1].clone(),
                        grid_thumbs[2].clone(),
                        grid_thumbs[3].clone(),
                    ],
                };
                let half = size / 2.;
                let quad = |t: Arc<gpui::Image>, corner: u8| {
                    let img_el = art(t).size_full().object_fit(ObjectFit::Cover);
                    let img_el = match corner {
                        0 => img_el.rounded_tl(px(radius)),
                        1 => img_el.rounded_tr(px(radius)),
                        2 => img_el.rounded_bl(px(radius)),
                        _ => img_el.rounded_br(px(radius)),
                    };
                    div()
                        .size(px(half))
                        .flex_none()
                        .overflow_hidden()
                        .child(img_el)
                };
                return base
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .h(px(half))
                            .child(quad(cells[0].clone(), 0))
                            .child(quad(cells[1].clone(), 1)),
                    )
                    .child(
                        div()
                            .flex()
                            .h(px(half))
                            .child(quad(cells[2].clone(), 2))
                            .child(quad(cells[3].clone(), 3)),
                    );
            }
        }
        PlaylistCoverMode::Icon => {}
    }

    base.bg(gradient_bg(pl.gradient))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(pl.icon.icon(), size * 0.46, 0xffffff))
}

fn render_album_card(
    ix: usize,
    album: &AlbumSummary,
    cx: &mut Context<MusicPlayer>,
) -> Stateful<Div> {
    let key = album.key.clone();
    let play_indices = album.track_indices.clone();
    let subtitle = match album.year {
        Some(y) => format!("{} · {y}", album.artist),
        None => album.artist.to_string(),
    };

    let cover = div()
        .relative()
        .size(px(scaled(ALBUM_COVER)))
        .rounded_lg()
        .overflow_hidden()
        .map(|d| match album.thumb.clone() {
            Some(t) => d.child(art(t).size_full().rounded_lg().object_fit(ObjectFit::Cover)),
            None => d
                .bg(rgb(TRACK_BG))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::Disc, scaled(56.), DIM)),
        })
        .child(
            div()
                .id(("album-quick-play", ix))
                .absolute()
                .bottom(px(scaled(8.)))
                .right(px(scaled(8.)))
                .size(px(scaled(42.)))
                .rounded_full()
                .bg(rgb(palette().accent))
                .hover(|s| s.bg(rgb(palette().hover)))
                .shadow_md()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::Play, scaled(18.), 0xffffff))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.play_library_list(&play_indices, 0, cx);
                })),
        );

    div()
        .id(("album-card", ix))
        .w(px(album_card_w()))
        .flex_none()
        .p(px(scaled(ALBUM_CARD_PAD)))
        .rounded_xl()
        .bg(rgb(PANEL))
        .border_1()
        .border_color(with_alpha(TRACK_BG, 0.7))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ROW_HOVER)))
        .flex()
        .flex_col()
        .gap_1p5()
        .child(cover)
        .child(
            div()
                .truncate()
                .text_sm()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(album.title.clone()),
        )
        .child(
            div()
                .truncate()
                .text_xs()
                .text_color(rgb(MUTED))
                .child(subtitle),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.navigate(NavView::AlbumDetail(key.clone()), cx);
        }))
}

fn render_artist_card(
    ix: usize,
    artist: &ArtistSummary,
    cx: &mut Context<MusicPlayer>,
) -> Stateful<Div> {
    let key = artist.key.clone();
    let tracks_count = artist.track_indices.len();
    let subtitle = format!(
        "{} {} · {} {}",
        artist.album_count,
        if artist.album_count == 1 {
            "album"
        } else {
            "albums"
        },
        tracks_count,
        if tracks_count == 1 { "song" } else { "songs" }
    );

    div()
        .id(("artist-card", ix))
        .w(px(scaled(ARTIST_CARD_W)))
        .p_3()
        .rounded_xl()
        .bg(rgb(PANEL))
        .border_1()
        .border_color(Hsla::from(rgb(TRACK_BG)))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ROW_HOVER)))
        .flex()
        .items_center()
        .gap_3()
        .child(
            div()
                .size(px(scaled(68.)))
                .flex_none()
                .rounded_lg()
                .overflow_hidden()
                .map(|d| match artist.thumb.clone() {
                    Some(t) => {
                        d.child(art(t).size_full().rounded_lg().object_fit(ObjectFit::Cover))
                    }
                    None => d
                        .bg(rgb(TRACK_BG))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(Icon::Users, scaled(30.), DIM)),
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
                        .truncate()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(artist.name.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(subtitle),
                ),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.navigate(NavView::ArtistDetail(key.clone()), cx);
        }))
}

fn info_section(title: &'static str) -> Div {
    div()
        .pt_2()
        .pb_0p5()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(palette().accent))
        .child(title.to_uppercase())
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.;
    const MB: f64 = KB * 1024.;
    const GB: f64 = MB * 1024.;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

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
    /// Overlay a draggable scrollbar on a scrolling track list. The thumb is
    /// placed from the list's last laid-out bounds; clicking the bare track
    /// jumps there, and dragging the thumb scrolls the list directly.
    fn with_scrollbar(
        &self,
        list: AnyElement,
        target: ScrollTarget,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette();
        let geom = self.scrollbar_geom(target);
        let dragging = self.dragging == Some(SliderKind::Scrollbar(target));
        let group: SharedString = match target {
            ScrollTarget::Library => "scrollbar-library".into(),
            ScrollTarget::Grid => "scrollbar-grid".into(),
            ScrollTarget::Queue => "scrollbar-queue".into(),
        };

        let bar = geom.map(|g| {
            let thumb_group = group.clone();
            div()
                .id(match target {
                    ScrollTarget::Library => "scrollbar-library-track",
                    ScrollTarget::Grid => "scrollbar-grid-track",
                    ScrollTarget::Queue => "scrollbar-queue-track",
                })
                .absolute()
                .right(px(2.))
                .top(px(SCROLLBAR_INSET))
                .bottom(px(SCROLLBAR_INSET))
                .w(px(12.))
                .rounded_full()
                .cursor_default()
                .when(dragging, |d| d.bg(with_alpha(TEXT, 0.06)))
                .hover(|s| s.bg(with_alpha(TEXT, 0.06)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        this.begin_scrollbar_drag(target, ev.position, cx);
                        cx.stop_propagation();
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(g.thumb_top))
                        .h(px(g.thumb_h))
                        .right(px(2.))
                        .w(px(if dragging { 8. } else { 6. }))
                        .rounded_full()
                        .when(dragging, |d| d.bg(rgb(p.accent)))
                        .when(!dragging, |d| {
                            d.bg(with_alpha(TEXT, 0.18))
                                .group_hover(thumb_group, |s| s.bg(with_alpha(TEXT, 0.34)))
                        }),
                )
        });

        div()
            .group(group)
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(list)
            .children(bar)
            .into_any_element()
    }
}

/// Draw a [`TextEdit`] as a one-line field `height` tall: the text with its
/// selection and caret, scrolled sideways to keep the caret in view. Font
/// size, weight and colour come from the parent. What it measures goes into
/// `layout` so mouse clicks can be mapped back to characters. Without
/// `focused` only the start of the text shows.
pub(crate) fn name_field(
    edit: &TextEdit,
    layout: Rc<RefCell<FieldLayout>>,
    accent: u32,
    height: f32,
    focused: bool,
) -> Div {
    let text: SharedString = edit.text().to_string().into();
    let cursor = edit.cursor();
    let sel = edit.selection_range();
    div().w_full().min_w_0().h(px(height)).cursor_text().child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let style = window.text_style();
                let font_size = style.font_size.to_pixels(window.rem_size());
                let run = style.to_run(text.len());
                let line = window
                    .text_system()
                    .shape_line(text.clone(), font_size, &[run], None);
                let caret_x = f32::from(line.x_for_index(cursor));
                let mut l = layout.borrow_mut();
                l.origin_x = f32::from(bounds.origin.x);
                l.top = f32::from(bounds.top());
                l.bottom = f32::from(bounds.bottom());
                l.scroll = if !focused {
                    0.
                } else {
                    scroll_to_caret(
                        l.scroll,
                        caret_x,
                        f32::from(line.width),
                        f32::from(bounds.size.width),
                    )
                };
                let x0 = bounds.origin.x - px(l.scroll);
                let glyph_h = font_size * 1.3;
                let top = bounds.origin.y + (bounds.size.height - glyph_h) / 2.;
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    if focused && !sel.is_empty() {
                        let a = line.x_for_index(sel.start);
                        let b = line.x_for_index(sel.end);
                        window.paint_quad(fill(
                            Bounds::new(point(x0 + a, top), size(b - a, glyph_h)),
                            with_alpha(accent, 0.38),
                        ));
                    }
                    line.paint(
                        point(x0, bounds.origin.y),
                        bounds.size.height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();
                    if focused {
                        window.paint_quad(fill(
                            Bounds::new(point(x0 + px(caret_x - 1.), top), size(px(2.), glyph_h)),
                            Hsla::from(rgb(accent)),
                        ));
                    }
                });
                l.line = Some(line);
            },
        )
        .size_full(),
    )
}

/// A small hover tooltip with one line of text.
pub(crate) struct TextTooltip(pub(crate) SharedString);

impl Render for TextTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .shadow_md()
            .text_xs()
            .text_color(rgb(TEXT))
            .child(self.0.clone())
    }
}

/// Square icon button with a hover tooltip naming what it does.
fn icon_only_btn(id: &'static str, glyph: Icon, tip: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(scaled(40.)))
        .min_w(px(scaled(40.)))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .bg(rgb(BUTTON))
        .hover(|s| s.bg(rgb(BUTTON_HOVER)))
        .cursor_pointer()
        .child(icon(glyph, 19., MUTED))
        .tooltip(move |_, cx| cx.new(|_| TextTooltip(tip.into())).into())
}

pub(crate) fn action_btn(
    id: impl Into<gpui::ElementId>,
    glyph: Icon,
    label: &'static str,
    primary: bool,
) -> Stateful<Div> {
    let p = palette();
    let (bg, hover, fg, icon_fg) = if primary {
        (p.accent, p.hover, 0xffffff, 0xffffff)
    } else {
        (BUTTON, BUTTON_HOVER, TEXT, MUTED)
    };
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .h(px(42.))
        .px_4()
        .rounded_lg()
        .bg(rgb(bg))
        .hover(move |s| s.bg(rgb(hover)))
        .cursor_pointer()
        .text_sm()
        .when(primary, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
        .text_color(rgb(fg))
        .child(icon(glyph, 18., icon_fg))
        .child(label)
}

fn menu_row_el(
    id: impl Into<gpui::ElementId>,
    glyph: Icon,
    label: impl Into<SharedString>,
    danger: bool,
) -> Stateful<Div> {
    let fg = if danger { ERROR } else { TEXT };
    let icon_fg = if danger { ERROR } else { MUTED };
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_3()
        .h(px(34.))
        .px_3()
        .rounded_md()
        .text_sm()
        .text_color(rgb(fg))
        .cursor_pointer()
        .hover(move |s| {
            s.bg(rgb(if danger {
                0x3a2328
            } else {
                palette().row_active
            }))
        })
        .child(icon(glyph, 17., icon_fg))
        .child(label.into())
}

fn empty_placeholder(glyph: Icon, title: &str, hint: &str) -> AnyElement {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_1p5()
        .px_8()
        .text_color(rgb(MUTED))
        .child(icon(glyph, 48., TRACK_BG))
        .child(div().h(px(6.)))
        .child(
            div()
                .text_base()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(TEXT))
                .child(title.to_string()),
        )
        .when(!hint.is_empty(), |d| {
            d.child(
                div()
                    .text_sm()
                    .text_center()
                    .max_w(px(400.))
                    .child(hint.to_string()),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eq_bars_stay_in_range_and_animate() {
        for i in 0..6 {
            let a = eq_bar_level(0.1, i);
            let b = eq_bar_level(0.35, i);
            assert!((0.0..=1.0).contains(&a), "bar {i} out of range: {a}");
            assert!((0.0..=1.0).contains(&b), "bar {i} out of range: {b}");
            assert!((a - b).abs() > 1e-3, "bar {i} did not move");
        }
    }
}
