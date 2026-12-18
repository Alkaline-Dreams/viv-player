//! The page of one user playlist.

use gpui::{
    AnyElement, Context, DragMoveEvent, Hsla, MouseButton, MouseDownEvent, Point, ScrollEvent,
    SharedString, div, prelude::*, px, rgb, uniform_list,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ActiveInput, ContextTarget, NavView, PlaylistDrag, ScrollTarget},
    },
    files::file_title,
    format::{format_duration_long, format_time},
    library::{
        self, PlaylistCoverMode, PlaylistGradient, PlaylistIcon, UNKNOWN_ALBUM, UNKNOWN_ARTIST,
    },
    settings::palette,
    theme::{
        BG, BUTTON, BUTTON_HOVER, DIM, MUTED, PANEL, ROW_HOVER, TEXT, TRACK_BG, row_height, scaled,
        thumb_size, with_alpha,
    },
    ui::{
        color_picker::{self, ColorPickerTarget},
        icons::{Icon, icon},
        playlist_cover::{gradient_bg, render_playlist_cover_box},
        widgets::{
            DraggedTrack, TextTooltip, action_btn, empty_placeholder, name_field, playing_marker,
            thumbnail,
        },
    },
};

/// Playlist page cover art (square, logical px).
const PLAYLIST_HERO_ART: f32 = 216.;

impl MusicPlayer {
    pub(crate) fn render_user_playlist(&self, pl_ix: usize, cx: &mut Context<Self>) -> AnyElement {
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
}
