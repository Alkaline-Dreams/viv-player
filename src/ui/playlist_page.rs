//! The page of one user playlist.

use std::{path::PathBuf, rc::Rc};

use gpui::{
    AnyElement, Context, Div, DragMoveEvent, Hsla, MouseButton, MouseDownEvent, ScrollEvent,
    Stateful, div, prelude::*, px, rgb, uniform_list,
};

use crate::{
    app::{
        MusicPlayer,
        selection::RowKey,
        state::{ActiveInput, ContextTarget, PlaylistRowRef, PlaylistViewCache, ScrollTarget},
    },
    files::file_title,
    format::{format_count, format_duration_long},
    history,
    library::{
        PlaylistCoverMode, PlaylistGradient, PlaylistIcon, SongSort, UNKNOWN_ALBUM, UNKNOWN_ARTIST,
        UserPlaylist,
    },
    settings::palette,
    theme::{
        BG, BUTTON, BUTTON_HOVER, CORNER, MUTED, PANEL, TEXT, THUMB, button_hover, row_hover,
        scaled, with_alpha,
    },
    ui::{
        albums::edit_badge,
        color_picker::{self, ColorPickerTarget},
        controls::{close_btn, pill},
        crop_editor::PictureOf,
        icons::{Icon, icon},
        playlist_cover::{playlist_cover_shadow, render_playlist_cover_box, with_gradient},
        song_row::{Credit, SongRow},
        songs::{SongTable, number_width, track_note},
        whole_page::PAGE_COVER,
        widgets::{DraggedTrack, TextTooltip, action_btn, empty_placeholder, name_field},
    },
};

/// Playlist page cover art (square, logical px).
pub(super) const PLAYLIST_HERO_ART: f32 = 216.;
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
    sort: Option<SongSort>,
    now: i64,
}

impl MusicPlayer {
    /// What the open page shows, if it's the one of this playlist, or what it
    /// showed if it was just left.
    pub(crate) fn open_playlist(&self, pl_ix: usize) -> Option<&PlaylistViewCache> {
        let is_it = |cached: &&PlaylistViewCache| cached.pl_ix == pl_ix;
        let open = self.view_cache.playlist.as_ref().filter(is_it);
        open.or_else(|| self.leaving_playlist().filter(is_it))
    }

    pub(crate) fn render_user_playlist(&self, pl_ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(playlist) = self.library_store.playlists.get(pl_ix) else {
            return empty_placeholder("That playlist is gone", "");
        };
        let Some(cached) = self.open_playlist(pl_ix) else {
            return empty_placeholder("That playlist is gone", "");
        };

        let count = cached.total_count;
        let row_count = cached.rows.len();
        let hero = self.render_playlist_hero(pl_ix, playlist, cached, cx);

        if row_count == 0 {
            let empty = if count == 0 {
                empty_placeholder(
                    "Nothing in here yet",
                    if cfg!(target_os = "android") {
                        "Tap the dots next to a song to add it."
                    } else {
                        "Drag songs onto this playlist in the sidebar, or right-click a song."
                    },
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
            sort: playlist.sort,
            now: history::now_ms(),
        };

        let list = uniform_list(
            "user-playlist-list",
            row_count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                let Some(cached) = this.open_playlist(pl_ix) else {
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
                this.drag_songs_over(ev, cx);
                this.update_drop_gap_for(row_count, &this.library_scroll.clone());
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

        if self.compact_layout() {
            let sort_bar = self.render_sort_header(count, SongTable::Playlist(pl_ix), cx);
            let header = div().flex().flex_col().child(hero).child(sort_bar);
            return self.with_header(header.into_any_element(), list);
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(hero)
            .child(div().flex_none().child(self.render_sort_header(
                count,
                SongTable::Playlist(pl_ix),
                cx,
            )))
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
            .and_then(|cover| self.custom_covers.get(&cover).cloned());

        let compact = self.compact_layout();
        let cover_px = scaled(if compact {
            PAGE_COVER
        } else {
            self.header_cover(PLAYLIST_HERO_ART, 0.)
        });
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
                    .size(px(cover_px))
                    .child(playlist_cover_shadow(
                        playlist,
                        grid_thumbs,
                        custom_img.as_ref(),
                        cover_px,
                    ))
                    .child(render_playlist_cover_box(
                        playlist,
                        grid_thumbs,
                        custom_img,
                        cover_px,
                    ))
                    .child(edit_badge("pl-cover", picking_cover, compact)),
            );

        let cover_picker_panel =
            picking_cover.then(|| self.render_cover_picker(pl_ix, playlist, cx));

        div()
            .id("pl-hero")
            .flex()
            .flex_col()
            .map(|d| {
                if compact {
                    d.px_4().py_4()
                } else {
                    d.px_6().py_5()
                }
            })
            // The cover picker can be taller than a small window.
            .when(picking_cover && !(compact && row_count > 0), |d| {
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
                    .map(|d| {
                        if compact {
                            d.flex_col().items_center().gap_3()
                        } else {
                            d.items_end().gap_5()
                        }
                    })
                    .child(cover_tile)
                    .child(
                        div()
                            .map(|d| {
                                if compact {
                                    d.w_full().items_center().text_center()
                                } else {
                                    d.flex_1().min_w_0()
                                }
                            })
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(match rename_edit {
                                // Editing: an input box in place of the title.
                                Some(edit) => div()
                                    .id("pl-title-edit")
                                    .when(!compact, |d| d.ml(px(-10.)))
                                    .when(compact, gpui::Styled::w_full)
                                    .px(px(8.))
                                    .py_0p5()
                                    .rounded(px(CORNER))
                                    .bg(rgb(BUTTON))
                                    .border_2()
                                    .border_color(Hsla::from(rgb(p.accent)))
                                    .map(|d| if compact { d.text_2xl() } else { d.text_3xl() })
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
                                        scaled(if compact { 38. } else { 46. }),
                                        true,
                                    ))
                                    .into_any_element(),
                                // Hover shows it's editable; click to rename.
                                None => {
                                    div()
                                        .id("pl-title")
                                        .group("pl-title")
                                        .when(!compact, |d| d.self_start().ml(px(-10.)))
                                        .max_w_full()
                                        .px(px(8.))
                                        .py_0p5()
                                        .flex()
                                        .items_center()
                                        .map(|d| if compact { d.gap_2() } else { d.gap_3() })
                                        .rounded(px(CORNER))
                                        .border_2()
                                        .border_color(gpui::transparent_black())
                                        .cursor_text()
                                        .hover(|s| s.bg(row_hover()))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .map(|d| {
                                                    if compact {
                                                        d.text_2xl()
                                                    } else {
                                                        d.text_3xl()
                                                    }
                                                })
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .child(title_str),
                                        )
                                        .child(
                                            div()
                                                .flex_none()
                                                .opacity(if compact { 0.6 } else { 0. })
                                                .group_hover("pl-title", |s| s.opacity(1.))
                                                .child(icon(
                                                    Icon::Edit,
                                                    if compact { 16. } else { 20. },
                                                    MUTED,
                                                )),
                                        )
                                        .tooltip(|_, cx| {
                                            cx.new(|_| TextTooltip("Click to rename".into())).into()
                                        })
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.start_renaming_playlist(pl_ix, window, cx);
                                        }))
                                        .into_any_element()
                                }
                            })
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(with_alpha(TEXT, 0.8))
                                    .child(meta_line),
                            )
                            .when(row_count > 0, |d| {
                                d.child(
                                    div()
                                        .pt_3()
                                        .flex()
                                        .flex_wrap()
                                        .when(compact, gpui::Styled::justify_center)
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
                                        this.edit_picture(PictureOf::Playlist(pl_ix), cx);
                                    },
                                )),
                            ),
                    )
                    .child(
                        close_btn("pl-cover-picker-close", 24.).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.toggle_playlist_icon_picker(pl_ix, cx);
                            },
                        )),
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
                                            .when(!active, |d| d.hover(|s| s.bg(button_hover())))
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
        ix: usize,
        row: &PlaylistRowRef,
        list: &ListLook,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let track = row.lib_ix.and_then(|ix| self.library_tracks.get(ix));
        let path = track.map_or_else(|| row.fallback_path.clone(), |t| t.path.clone());
        let row = SongRow {
            ix,
            key: RowKey::PlaylistRow(row.orig_ix),
            number: (row.orig_ix + 1).to_string().into(),
            number_width: list.num_width,
            title: track.map_or_else(|| file_title(&path).into(), |t| t.title.clone()),
            artist: track.map_or_else(|| Credit::unknown(UNKNOWN_ARTIST), Credit::artist_of),
            album: Some(track.map_or_else(|| Credit::unknown(UNKNOWN_ALBUM), Credit::album_of)),
            note: track.and_then(|t| track_note(t, list.sort, list.now)),
            note_last: false,
            duration: track.and_then(|t| t.duration),
            thumb: track.and_then(|t| t.thumb.clone()),
            is_current: list.playing_path.as_ref() == Some(&path),
            menu: ContextTarget::Library {
                path: path.clone(),
                playlist_row: Some((pl_ix, row.orig_ix)),
            },
            reorder_in: list.can_reorder.then_some(list.row_count),
            selected_count: list.selected_count,
            anim_t: list.anim_t,
            play: Rc::new(move |this, cx| {
                if let Some(paths) = this.open_playlist(pl_ix).map(|c| c.visible_paths.clone()) {
                    this.play_playlist(pl_ix, &paths, ix, false, cx);
                }
            }),
            path,
        };
        self.render_song_row(row, cx)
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
