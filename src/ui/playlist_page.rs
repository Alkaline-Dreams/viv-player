//! The page of one user playlist.

use std::path::PathBuf;

use gpui::{
    AnyElement, ClickEvent, Context, Div, DragMoveEvent, Hsla, MouseButton, MouseDownEvent, Point,
    ScrollEvent, SharedString, div, prelude::*, px, rgb, uniform_list,
};

use crate::{
    app::{
        MusicPlayer,
        selection::RowKey,
        state::{
            ActiveInput, ContextTarget, NavView, PlaylistDrag, PlaylistRowRef, PlaylistViewCache,
            ScrollTarget,
        },
    },
    files::file_title,
    format::{format_count, format_duration_long, format_time},
    library::{
        self, PlaylistCoverMode, PlaylistGradient, PlaylistIcon, UNKNOWN_ALBUM, UNKNOWN_ARTIST,
        UserPlaylist,
    },
    settings::palette,
    theme::{
        ALBUM_WIDTH, BG, BUTTON, BUTTON_HOVER, CORNER, DIM, MUTED, PANEL, ROW_HOVER, SELECTED,
        TEXT, THUMB, TITLE_MIN_WIDTH, row_height, scaled, thumb_size, with_alpha,
    },
    ui::{
        color_picker::{self, ColorPickerTarget},
        icons::{Icon, icon},
        playlist_cover::{render_playlist_cover_box, with_gradient},
        settings_view::pill,
        songs::number_width,
        widgets::{
            DraggedTrack, TextTooltip, action_btn, empty_placeholder, name_field, playing_marker,
            thumbnail,
        },
    },
};

/// Playlist page cover art (square, logical px).
const PLAYLIST_HERO_ART: f32 = 216.;
/// The most icons side by side in the cover picker: half of them, so they
/// make two even rows.
const ICONS_PER_ROW: f32 = PlaylistIcon::ALL.len().div_ceil(2) as f32;

/// The icons, colors and blend buttons in the cover picker (logical px).
const PICKER_ICON: f32 = 48.;
const PICKER_SWATCH: f32 = 40.;
const PICKER_CHIP: f32 = 40.;

/// What every row of the list needs to know about the list.
struct ListLook {
    can_reorder: bool,
    row_count: usize,
    selected_count: usize,
    num_width: f32,
    anim_t: f32,
    playing_path: Option<PathBuf>,
}

impl MusicPlayer {
    pub(crate) fn render_user_playlist(&self, pl_ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(playlist) = self.library_store.playlists.get(pl_ix) else {
            return empty_placeholder("That playlist is gone", "");
        };
        let Some(cached) = self
            .view_cache
            .playlist
            .as_ref()
            .filter(|c| c.pl_ix == pl_ix)
        else {
            return empty_placeholder("That playlist is gone", "");
        };

        let count = cached.total_count;
        let row_count = cached.rows.len();
        let hero = self.render_playlist_hero(pl_ix, playlist, cached, cx);

        if row_count == 0 {
            let empty = if count == 0 {
                empty_placeholder(
                    "Nothing in here yet",
                    "Drag songs onto this playlist in the sidebar, or right-click a song.",
                )
            } else {
                self.no_matches("songs")
            };
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(hero)
                // Gives way to the cover picker in a small window.
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(empty),
                )
                .into_any_element();
        }

        // Dragging arranges the playlist's own order, so only while that shows.
        let can_reorder = self.search_query.trim().is_empty() && playlist.sort.is_none();
        let num_width = number_width(count);
        let look = ListLook {
            can_reorder,
            row_count,
            selected_count: self.selected_count(),
            num_width,
            anim_t: self.anim_origin.elapsed().as_secs_f32(),
            playing_path: self.playing_track_path(),
        };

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
                        Some(this.render_playlist_row(pl_ix, vis_ix, row, &look, cx))
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.library_scroll)
        .flex_1()
        // Shift and the wheel slide the table instead.
        .map(|mut list| {
            list.style().restrict_scroll_to_axis = Some(true);
            list
        })
        .on_drag_move(
            cx.listener(move |this, ev: &DragMoveEvent<DraggedTrack>, _, cx| {
                if !can_reorder || !ev.drag(cx).reorderable {
                    return;
                }
                let (from, many) = (ev.drag(cx).ix, ev.drag(cx).count > 1);
                let drag = this.drag.get_or_insert(PlaylistDrag {
                    from,
                    many,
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
                this.move_user_playlist_tracks(pl_ix, &this.dragged_rows(dragged), gap, cx);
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
            .child(
                div()
                    .flex_none()
                    .child(self.render_sort_header(count, Some(pl_ix), cx)),
            )
            .child(self.with_scrollbar(
                self.sliding_table(list.into_any_element(), cx),
                ScrollTarget::Library,
                cx,
            ))
            .into_any_element()
    }

    /// Cover, title and buttons at the top of the page.
    fn render_playlist_hero(
        &self,
        pl_ix: usize,
        playlist: &UserPlaylist,
        cached: &PlaylistViewCache,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette();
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
        let mut meta_line = format_count(count, "song");
        if !total_dur.is_zero() {
            meta_line = format!("{meta_line}, {}", format_duration_long(total_dur));
        }
        let grid_thumbs = self
            .view_cache
            .playlist_grid_thumbs
            .get(pl_ix)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let custom_img = playlist
            .custom_cover()
            .and_then(|cover| self.playlist_custom_covers.get(&cover).cloned());

        let cover_tile = div()
            .id("pl-hero-icon-tile")
            .group("pl-cover")
            .relative()
            .flex_none()
            .rounded(px(CORNER))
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
                    .rounded(px(CORNER))
                    .overflow_hidden()
                    .child(render_playlist_cover_box(
                        playlist,
                        grid_thumbs,
                        custom_img,
                        scaled(PLAYLIST_HERO_ART),
                    ))
                    .child(
                        div()
                            .absolute()
                            .bottom(px(scaled(10.)))
                            .right(px(scaled(10.)))
                            .size(px(scaled(40.)))
                            .rounded(px(CORNER))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(rgb(PANEL))
                            .opacity(if picking_cover { 1. } else { 0. })
                            .group_hover("pl-cover", |s| s.opacity(1.))
                            .child(icon(
                                if picking_cover {
                                    Icon::Close
                                } else {
                                    Icon::Edit
                                },
                                18.,
                                TEXT,
                            )),
                    ),
            );

        let cover_picker_panel =
            picking_cover.then(|| self.render_cover_picker(pl_ix, playlist, cx));

        div()
            .id("pl-hero")
            .flex()
            .flex_col()
            .px_6()
            .py_5()
            // The cover picker can be taller than a small window.
            .when(picking_cover, |d| {
                d.min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.cover_smooth.handle)
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                        this.cover_smooth.on_scroll(ev.delta.precise());
                        cx.notify();
                    }))
            })
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_end()
                    .gap_5()
                    .child(cover_tile)
                    .child(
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
                                    .rounded(px(CORNER))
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
                                    .rounded(px(CORNER))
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
                                            action_btn("pl-play", Some(Icon::Play), "Play", true)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.play_open_playlist(pl_ix, false, cx);
                                                })),
                                        )
                                        .child(
                                            action_btn(
                                                "pl-shuffle",
                                                Some(Icon::Shuffle),
                                                "Shuffle",
                                                false,
                                            )
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    this.play_open_playlist(pl_ix, true, cx);
                                                }),
                                            ),
                                        ),
                                )
                            }),
                    ),
            )
            .children(cover_picker_panel)
            .into_any_element()
    }

    /// The panel for choosing an icon, gradient, collage or image.
    fn render_cover_picker(
        &self,
        pl_ix: usize,
        playlist: &UserPlaylist,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette();
        let pl_icon = playlist.icon;
        let pl_gradient = playlist.gradient;
        let cover_mode = &playlist.cover_mode;
        let is_icon_mode = matches!(cover_mode, PlaylistCoverMode::Icon);
        let is_grid_mode = matches!(cover_mode, PlaylistCoverMode::Grid);
        let custom_image_name = match cover_mode {
            PlaylistCoverMode::Image(path) => Some(
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string()),
            ),
            _ => None,
        };

        div()
            .flex_none()
            .mt_3()
            .p_3()
            .rounded(px(CORNER))
            .bg(rgb(PANEL))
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
                            .child(pill("pl-mode-icon", "Icon", is_icon_mode).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.set_playlist_cover_mode(
                                        pl_ix,
                                        PlaylistCoverMode::Icon,
                                        cx,
                                    );
                                }),
                            ))
                            .child(pill("pl-mode-grid", "Album covers", is_grid_mode).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.set_playlist_cover_mode(
                                        pl_ix,
                                        PlaylistCoverMode::Grid,
                                        cx,
                                    );
                                }),
                            ))
                            .child(
                                pill(
                                    "pl-mode-image",
                                    if custom_image_name.is_some() {
                                        "Edit Image…"
                                    } else {
                                        "Image…"
                                    },
                                    custom_image_name.is_some(),
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.edit_playlist_image(pl_ix, cx);
                                    },
                                )),
                            ),
                    )
                    .child(
                        div()
                            .id("pl-cover-picker-close")
                            .size(px(scaled(24.)))
                            .rounded(px(CORNER))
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
                let (cell, gap) = (scaled(PICKER_ICON), scaled(6.));
                // Half a cell to spare, so rounding never wraps a row early.
                let row_width = (cell + gap) * ICONS_PER_ROW + cell / 2.;
                d.child(
                    div()
                        .flex()
                        .gap_1p5()
                        .child(picker_label("Icon").h(px(cell)).flex().items_center())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .max_w(px(row_width))
                                .flex()
                                .flex_wrap()
                                .gap(px(gap))
                                .children(PlaylistIcon::ALL.into_iter().enumerate().map(
                                    |(i, choice)| {
                                        let active = choice == pl_icon;
                                        div()
                                            .id(("pick-pl-icon", i))
                                            .size(px(cell))
                                            .rounded(px(CORNER))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .when(active, |d| d.bg(rgb(THUMB)))
                                            .when(!active, |d| d.hover(|s| s.bg(rgb(BUTTON))))
                                            .child(icon(
                                                choice.icon(),
                                                25.,
                                                if active { BG } else { MUTED },
                                            ))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.set_playlist_icon(pl_ix, choice, cx);
                                            }))
                                    },
                                )),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .child(picker_label("Color"))
                        .children(PlaylistGradient::ALL.into_iter().enumerate().map(
                            |(i, grad)| {
                                let active = grad == pl_gradient;
                                div()
                                    .id(("pick-pl-grad", i))
                                    .size(px(scaled(PICKER_SWATCH)))
                                    .rounded(px(CORNER))
                                    .cursor_pointer()
                                    .relative()
                                    .child(with_gradient(
                                        // Reaches under the border.
                                        div()
                                            .absolute()
                                            .top(px(-2.))
                                            .left(px(-2.))
                                            .size(px(scaled(PICKER_SWATCH)))
                                            .rounded(px(CORNER)),
                                        grad,
                                    ))
                                    .border_2()
                                    .border_color(if active {
                                        Hsla::from(rgb(0xffffff))
                                    } else {
                                        with_alpha(0xffffff, 0.)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.set_playlist_gradient(pl_ix, grad, cx);
                                    }))
                            },
                        )),
                )
                .child({
                    let (grad_start, grad_end) = pl_gradient.stops(p.accent);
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
                                .h(px(scaled(PICKER_CHIP)))
                                .px_3()
                                .rounded(px(CORNER))
                                .bg(rgb(if active { BUTTON_HOVER } else { BUTTON }))
                                .hover(|s| s.bg(rgb(BUTTON_HOVER)))
                                .cursor_pointer()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_sm()
                                .text_color(rgb(TEXT))
                                .child(
                                    div()
                                        .size(px(scaled(20.)))
                                        .rounded(px(CORNER))
                                        .bg(rgb(color)),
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
                                .child(picker_label("Blend"))
                                .child(
                                    stop_chip("pl-grad-start", "From", grad_start, editing_start)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_color_picker(start_target, grad_start, cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("pl-grad-swap")
                                        .h(px(scaled(PICKER_CHIP)))
                                        .px_3()
                                        .rounded(px(CORNER))
                                        .bg(rgb(BUTTON))
                                        .hover(|s| s.bg(rgb(BUTTON_HOVER)))
                                        .cursor_pointer()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_color(rgb(MUTED))
                                        .child("⇄")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.swap_playlist_gradient(pl_ix, cx);
                                        })),
                                )
                                .child(
                                    stop_chip("pl-grad-end", "To", grad_end, editing_end).on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.toggle_color_picker(end_target, grad_end, cx);
                                        }),
                                    ),
                                ),
                        )
                        .children(self.render_color_picker(start_target, "Blend from", cx))
                        .children(self.render_color_picker(end_target, "Blend to", cx))
                })
            })
            .when_some(custom_image_name, |d, fname| {
                d.child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .truncate()
                        .child(fname),
                )
            })
    }

    fn render_playlist_row(
        &self,
        pl_ix: usize,
        vis_ix: usize,
        row: &PlaylistRowRef,
        list: &ListLook,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (can_reorder, row_count) = (list.can_reorder, list.row_count);
        let (num_width, anim_t) = (list.num_width, list.anim_t);
        let playing_path = &list.playing_path;
        let orig_ix = row.orig_ix;
        let lib_track = row.lib_ix.and_then(|ix| self.library_tracks.get(ix));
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
        let is_playing_now = is_current && self.is_playing();
        if is_playing_now {
            self.playing_bar_drawn.set(true);
        }
        let is_fav = self.library_store.favorites.contains(&path);
        let row_key = RowKey::PlaylistRow(orig_ix);
        let is_selected = self.selection.contains(&row_key);
        let (key_1, key_2, key_3) = (row_key.clone(), row_key.clone(), row_key.clone());
        let drag_row = row_key.clone();
        let menu_here = self.context_menu.as_ref().is_some_and(|m| match &m.target {
            ContextTarget::Library {
                path: p,
                playlist_row,
            } => p == &path && *playlist_row == Some((pl_ix, orig_ix)),
            ContextTarget::Queue(_)
            | ContextTarget::Selected
            | ContextTarget::SidebarPlaylist(_) => false,
        });
        let being_dragged = self.drag.as_ref().filter(|_| can_reorder).is_some_and(|d| {
            if d.many {
                is_selected
            } else {
                d.from == vis_ix
            }
        });
        let indicator = self.drag.as_ref().filter(|_| can_reorder).and_then(|d| {
            let (from, gap) = (d.from, d.gap?);
            if !d.many && (gap == from || gap == from + 1) {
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
        } else if is_current && self.active {
            Some(Icon::Pause)
        } else {
            None
        };

        let right_path = path.clone();
        let more_path = path.clone();
        let fav_path = path.clone();
        let drag_path = path.clone();
        let row_group: SharedString = format!("upl-tr-{vis_ix}").into();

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
            .when(is_current, |d| d.bg(rgb(SELECTED)))
            .when(!is_current && menu_here, |d| d.bg(rgb(ROW_HOVER)))
            .when(!is_current && !is_selected, |d| {
                d.hover(|s| s.bg(rgb(ROW_HOVER)))
            })
            .when(is_selected, |d| d.bg(rgb(palette().tint)))
            .when(being_dragged, |d| d.opacity(0.35))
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
                    .h(px(scaled(32.)))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(CORNER))
                    .text_sm()
                    .text_color(rgb(if is_current { palette().accent } else { MUTED }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        if this.click_selects(&key_1, ev, cx) {
                            return;
                        }
                        if is_current && this.active {
                            this.toggle_play(cx);
                        } else if let Some(paths) = this
                            .view_cache
                            .playlist
                            .as_ref()
                            .filter(|c| c.pl_ix == pl_ix)
                            .map(|c| c.visible_paths.clone())
                        {
                            this.play_playlist(pl_ix, &paths, vis_ix, false, cx);
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .group_hover(row_group.clone(), |s| s.opacity(0.))
                            .map(|d| match marker {
                                Some(Icon::Play) => {
                                    d.child(playing_marker(anim_t, palette().accent))
                                }
                                Some(m) => d.child(icon(m, 14., palette().accent)),
                                None => d.child(SharedString::from(format!("{}", orig_ix + 1))),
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
            .child(thumbnail(thumb, thumb_size()))
            .child(
                div()
                    .flex_1()
                    .min_w(px(scaled(TITLE_MIN_WIDTH)))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(if is_current { palette().hover } else { TEXT }))
                            .child(title.clone()),
                    )
                    .child(
                        div()
                            .id(("upl-artist", vis_ix))
                            .self_start()
                            .max_w_full()
                            .truncate()
                            .text_sm()
                            .text_color(rgb(if has_real_artist { MUTED } else { DIM }))
                            .when(has_real_artist, |el| {
                                el.hover(|s| s.text_color(rgb(TEXT)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                    )
                                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        if this.click_selects(&key_2, ev, cx) {
                                            return;
                                        }
                                        this.navigate(
                                            NavView::ArtistDetail(artist_key.clone()),
                                            cx,
                                        );
                                    }))
                            })
                            .child(display_artist),
                    ),
            )
            .child(
                div()
                    .id(("upl-album", vis_ix))
                    .w(px(scaled(ALBUM_WIDTH)))
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(rgb(if has_real_album { MUTED } else { DIM }))
                    .when_some(album_key.filter(|_| has_real_album), |el, ak| {
                        el.hover(|s| s.text_color(rgb(TEXT)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|_, _, _, cx| cx.stop_propagation()),
                            )
                            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                if this.click_selects(&key_3, ev, cx) {
                                    return;
                                }
                                this.navigate(NavView::AlbumDetail(ak.clone()), cx);
                            }))
                    })
                    .child(album_label),
            )
            .child(
                div()
                    .w(px(scaled(64.)))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_1()
                    .child(
                        div()
                            .id(("fav-upl", vis_ix))
                            .size(px(scaled(30.)))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(CORNER))
                            .when(!is_fav, |d| {
                                d.opacity(0.)
                                    .group_hover(row_group.clone(), |s| s.opacity(1.))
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
                            .id(("more-upl", vis_ix))
                            .size(px(scaled(30.)))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(CORNER))
                            .opacity(if menu_here { 1. } else { 0. })
                            .group_hover(row_group, |s| s.opacity(1.))
                            .hover(|s| s.bg(rgb(BUTTON)))
                            .child(icon(Icon::More, 16., MUTED))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.open_context_menu(
                                        ContextTarget::Library {
                                            path: more_path.clone(),
                                            playlist_row: Some((pl_ix, orig_ix)),
                                        },
                                        ev.position,
                                        cx,
                                    );
                                }),
                            )
                            .on_click(|_, _, cx| cx.stop_propagation()),
                    ),
            )
            .child(
                div()
                    .w(px(scaled(54.)))
                    .whitespace_nowrap()
                    .flex_none()
                    .text_right()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .child(duration.map(format_time).unwrap_or_default()),
            )
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if this.click_selects(&row_key, ev, cx) {
                    return;
                }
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
                        .right(px(scaled(12.)))
                        .h(px(2.))
                        .rounded(px(CORNER))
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
                    row: drag_row,
                    ix: vis_ix,
                    path: drag_path,
                    count: if is_selected { list.selected_count } else { 1 },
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
            )
            .into_any_element()
    }
}

/// The name of a row in the cover picker.
fn picker_label(label: &'static str) -> Div {
    div()
        .w(px(scaled(64.)))
        .flex_none()
        .whitespace_nowrap()
        .text_sm()
        .text_color(rgb(MUTED))
        .child(label)
}
