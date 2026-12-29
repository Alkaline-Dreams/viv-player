//! The window: puts the views together and routes keys, clicks and drops.

use std::sync::atomic::Ordering as AtomicOrdering;

#[cfg(not(target_os = "android"))]
use gpui::WindowBounds;
use gpui::{
    Background, BoxShadow, Context, DispatchPhase, Div, DragMoveEvent, ExternalPaths, Hsla,
    LongPressEvent, MouseButton, MouseDownEvent, MouseMoveEvent, NavigationDirection, ObjectFit,
    Pixels, ScrollEvent, TouchDragEvent, TouchPhase, Window, canvas, div, linear_color_stop,
    linear_gradient, prelude::*, px, relative, rgb,
};

#[cfg(not(target_os = "android"))]
use crate::settings;
use crate::{
    actions::{
        CloseMenu, FocusSearch, NavBack, NavForward, NextBackground, NextTrack, OpenSettings,
        PlayPause, PrevTrack, Quit, SeekBackward, SeekForward, SelectAll, ToggleFavorite,
        ToggleFullView, ToggleLyrics, ToggleMute, ToggleQueue, ToggleRepeat, ToggleShuffle,
        ToggleTrackInfo, VolumeDown, VolumeUp,
    },
    app::{
        MusicPlayer,
        state::{ActiveInput, NavView, SliderKind},
        tints::Tint,
    },
    settings::palette,
    theme::{
        BASE_REM, BG, CORNER, LINE_ALPHA, MUTED, PANEL, PHONE_ROWS, TEXT, TRACK_BG, UI_SCALE_BITS,
        row_height, scaled, ui_scale, ui_scale_for, with_alpha,
    },
    ui::{
        albums::{ALBUM_HERO_ART, HEADER_PADDING},
        decoded_images::art_at,
        icons::{Icon, icon},
        page_change::Wash,
        player_slide::{SMALL_PLAYER_HEIGHT, TABS_HEIGHT},
        playlist_page::PLAYLIST_HERO_ART,
        topbar::TOPBAR_HEIGHT,
        widgets::{fraction_in, touch_grip},
    },
};

/// What a keyboard shortcut does, while shortcuts are `free` to be used.
fn shortcut<A: 'static>(
    free: bool,
    run: fn(&mut MusicPlayer, &mut Context<MusicPlayer>),
    cx: &mut Context<MusicPlayer>,
) -> impl Fn(&A, &mut Window, &mut gpui::App) + 'static + use<A> {
    let player = cx.weak_entity();
    move |_, _, cx| {
        if free {
            player.update(cx, run).ok();
        }
    }
}

/// Radius of the main view's top left corner.
pub(super) fn view_corner() -> f32 {
    scaled(10.)
}

/// The line between the main view and the title bar and sidebar, around a
/// rounded corner. What's in the view can't be cut off along a curve, so the
/// corner is covered in the sidebar's color.
fn view_frame() -> impl IntoElement {
    const COVER: f32 = 8.;
    let radius = view_corner();
    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top(px(-COVER))
                .left(px(-COVER))
                // Corners can't be rounder than half of what they're on.
                .size(px((COVER + radius) * 2.))
                .border_t(px(COVER))
                .border_l(px(COVER))
                .rounded_tl(px(COVER + radius))
                .border_color(rgb(PANEL)),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .border_t_1()
                .border_l_1()
                .rounded_tl(px(radius))
                .border_color(with_alpha(0xffffff, LINE_ALPHA)),
        )
}

impl Render for MusicPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.decoded_images.collect(window, cx);
        self.decoded_images.dispatch_pending(cx);
        // A text field opened without a window at hand (e.g. a new
        // playlist's name) still needs the keyboard.
        if self.active_input.is_some() && !self.focus_handle.is_focused(window) {
            window.focus(&self.focus_handle, cx);
        }
        let insets = window.insets().effective();
        #[cfg(target_os = "android")]
        if insets != self.window_insets {
            log::info!(
                "window insets changed: top={:.1} right={:.1} bottom={:.1} left={:.1}",
                f32::from(insets.top),
                f32::from(insets.right),
                f32::from(insets.bottom),
                f32::from(insets.left),
            );
        }
        self.window_insets = insets;
        self.scale_factor = window.scale_factor().max(1.);
        let viewport = window.viewport_size();
        self.window_width =
            (f32::from(viewport.width) - f32::from(insets.left + insets.right)).max(1.);
        self.window_height =
            (f32::from(viewport.height) - f32::from(insets.top + insets.bottom)).max(1.);
        let scale = ui_scale_for(self.window_width, self.window_height);
        let row_before = row_height();
        if (scale - ui_scale()).abs() > 0.005 {
            UI_SCALE_BITS.store(scale.to_bits(), AtomicOrdering::Relaxed);
            window.set_rem_size(px(BASE_REM * scale));
        }
        PHONE_ROWS.store(self.compact_layout(), AtomicOrdering::Relaxed);
        if row_height() != row_before {
            self.keep_rows_in_view(row_height() / row_before);
        }
        self.table_slide.offset = self.table_slide.offset.min(self.table_overhang());
        #[cfg(not(target_os = "android"))]
        if self.full_view.open != self.full_view.window_is_full {
            self.full_view.window_is_full = self.full_view.open;
            window.toggle_fullscreen();
        }
        #[cfg(not(target_os = "android"))]
        {
            let wb = match window.window_bounds() {
                WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => {
                    settings::SavedWindowBounds {
                        x: f32::from(b.origin.x),
                        y: f32::from(b.origin.y),
                        width: f32::from(b.size.width),
                        height: f32::from(b.size.height),
                        maximized: true,
                    }
                }
                WindowBounds::Windowed(b) => settings::SavedWindowBounds {
                    x: f32::from(b.origin.x),
                    y: f32::from(b.origin.y),
                    width: f32::from(b.size.width),
                    height: f32::from(b.size.height),
                    maximized: false,
                },
            };
            // Full screen, keep the size and place to go back to.
            if wb.width >= 640. && wb.height >= 460. && !window.is_fullscreen() {
                self.settings.window_bounds = Some(wb);
            }
        }
        self.ensure_view_cache();
        self.sync_selection();
        self.leave_lyrics_page();
        self.step_dialogs(window);
        self.step_cover_viewer(window);
        self.step_page_change(window);
        self.step_full_view(window);
        #[cfg(target_os = "android")]
        {
            self.allow_sideways(cx);
            self.take_whole_screen();
        }
        self.step_tints(window, cx);
        self.step_shown_song(window, cx);
        self.step_cover_swipe(window, cx);
        self.keep_turning_cover(window, cx);
        self.step_lyrics(window, cx);
        self.step_lyrics_editor(window);
        self.step_smooth_scroll(window);
        self.sync_window_title(window);
        // The song list says again where the playing song's bars are, if it
        // shows them.
        *self.playing_bars.borrow_mut() = Default::default();
        // And the lyrics where the one being sung is.
        *self.wiped_line.borrow_mut() = None;
        for row in [&self.title_scroll, &self.artist_scroll] {
            row.borrow_mut().redrawing(self.full_view.shown());
        }
        if self.drag.is_some() && !cx.has_active_drag() && !self.song_touch.holding() {
            self.drag = None;
        }
        if self.external_drag_over && !cx.has_active_drag() {
            self.external_drag_over = false;
        }
        self.step_autoscroll(window);
        self.step_song_touch(window);
        self.step_menu_sheet(window);

        // Whether the single-key shortcuts do anything now.
        let free = !self.show_settings && !self.dialog_open() && self.active_input.is_none();

        #[cfg(not(target_os = "android"))]
        let keyboard: Option<Div> = None;
        #[cfg(target_os = "android")]
        let keyboard = self.phone_keyboard(window, cx);
        let leaving_page = self.render_leaving_page(window, cx);
        let leaving_dialogs = self.render_leaving_dialogs(window, cx);
        let out = div()
            .track_focus(&self.focus_handle)
            // While a text field has the keyboard, switch context so the
            // single-key shortcuts (space, S, F, arrows...) don't fire and
            // the keys reach the field instead.
            .key_context(
                if self.active_input.is_some() || self.lyrics_editor.is_some() {
                    "MusicPlayerTyping"
                } else {
                    "MusicPlayer"
                },
            )
            .on_key_down(cx.listener(Self::on_key_down))
            .on_action(shortcut::<PlayPause>(free, Self::toggle_play, cx))
            .on_action(shortcut::<NextTrack>(free, Self::next, cx))
            .on_action(shortcut::<PrevTrack>(free, Self::prev, cx))
            .on_action(shortcut::<SeekForward>(
                free,
                |this, cx| this.seek_relative(5, cx),
                cx,
            ))
            .on_action(shortcut::<SeekBackward>(
                free,
                |this, cx| this.seek_relative(-5, cx),
                cx,
            ))
            .on_action(shortcut::<ToggleLyrics>(free, Self::toggle_lyrics, cx))
            .on_action(shortcut::<ToggleQueue>(free, Self::toggle_queue, cx))
            .on_action(shortcut::<ToggleFullView>(free, Self::toggle_full_view, cx))
            .on_action(shortcut::<NextBackground>(free, Self::next_background, cx))
            .on_action(shortcut::<ToggleMute>(free, Self::toggle_mute, cx))
            .on_action(shortcut::<ToggleFavorite>(
                free,
                Self::toggle_favorite_current,
                cx,
            ))
            .on_action(cx.listener(|this, _: &ToggleTrackInfo, _, cx| {
                if !this.show_settings
                    && this.tag_editor.is_none()
                    && this.crop_editor.is_none()
                    && this.cover_viewer.is_none()
                    && this.lyrics_matches.is_none()
                    && this.song_picker.is_none()
                    && this.playlist_deletion.is_none()
                    && this.active_input.is_none()
                {
                    this.toggle_track_info_current(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                if !this.show_settings && !this.dialog_open() {
                    this.focus_search(window, cx);
                }
            }))
            .on_action(shortcut::<SelectAll>(free, Self::select_all, cx))
            .on_action(cx.listener(|this, _: &CloseMenu, _, cx| {
                if let Some(ActiveInput::PlaylistName(ix)) = this.active_input {
                    this.finish_playlist_rename(ix);
                }
                this.active_input = None;
                if this.open_dropdown.is_some() {
                    this.close_dropdown(cx);
                    return;
                }
                if this.show_credits {
                    this.close_credits(cx);
                    return;
                }
                if this.playlist_deletion.is_some() {
                    this.keep_playlist(cx);
                    return;
                }
                if this.lyrics_matches.is_some() {
                    this.close_lyrics_matches(cx);
                    return;
                }
                if this.song_picker.is_some() {
                    this.back_out_of_song_picker(cx);
                    return;
                }
                if this.cover_viewer.is_some() {
                    this.close_cover_viewer(cx);
                    return;
                }
                if this.crop_editor.is_some() {
                    this.close_crop_editor(cx);
                    return;
                }
                if this.tag_editor.is_some() {
                    this.request_close_tag_editor(cx);
                    return;
                }
                if this.color_picker.is_some() {
                    this.close_color_picker(cx);
                    return;
                }
                let nothing_open = this.context_menu.is_none()
                    && this.info_modal.is_none()
                    && this.picking_playlist_icon.is_none()
                    && !(this.lyrics_sync_open && this.lyrics_showing())
                    && !this.show_settings;
                if nothing_open && this.full_view.open {
                    this.leave_full_view(cx);
                    return;
                }
                #[cfg(target_os = "android")]
                if nothing_open {
                    this.press_back(cx);
                    return;
                }
                if nothing_open {
                    this.selection.clear();
                }
                this.picking_playlist_icon = None;
                this.lyrics_sync_open = false;
                this.close_context_menu(cx);
                this.close_track_info(cx);
                this.close_settings(cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                if this.tag_editor.is_none()
                    && this.crop_editor.is_none()
                    && this.cover_viewer.is_none()
                    && this.lyrics_matches.is_none()
                    && this.song_picker.is_none()
                    && this.playlist_deletion.is_none()
                {
                    this.toggle_settings(cx);
                }
            }))
            .on_action(shortcut::<ToggleShuffle>(free, Self::toggle_shuffle, cx))
            .on_action(shortcut::<ToggleRepeat>(free, Self::toggle_repeat, cx))
            .on_action(shortcut::<VolumeUp>(
                free,
                |this, cx| {
                    let v = this.volume();
                    this.set_volume(v + 0.05, cx);
                },
                cx,
            ))
            .on_action(shortcut::<VolumeDown>(
                free,
                |this, cx| {
                    let v = this.volume();
                    this.set_volume(v - 0.05, cx);
                },
                cx,
            ))
            .on_action(cx.listener(|this, _: &NavBack, _, cx| {
                if !this.show_settings && !this.dialog_open() {
                    this.go_back(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NavForward, _, cx| {
                if !this.show_settings && !this.dialog_open() {
                    this.go_forward(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Quit, _, cx| {
                this.flush_persistence();
                cx.quit();
            }))
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Back),
                cx.listener(|this, _, _, cx| {
                    if !this.show_settings && !this.dialog_open() {
                        this.go_back(cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Navigate(NavigationDirection::Forward),
                cx.listener(|this, _, _, cx| {
                    if !this.show_settings && !this.dialog_open() {
                        this.go_forward(cx);
                    }
                }),
            )
            // Unfocus active text inputs when clicking outside them.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if let Some(ActiveInput::PlaylistName(ix)) = this.active_input {
                        this.finish_playlist_rename(ix);
                        cx.notify();
                    } else if this.active_input.is_some() {
                        this.active_input = None;
                        cx.notify();
                    }
                    // The one on the Stats page. Dialogs keep clicks to themselves.
                    this.close_dropdown(cx);
                }),
            )
            // Dragging external files/folders from Windows Explorer
            .on_drag_move(
                cx.listener(|this, _: &DragMoveEvent<ExternalPaths>, _, cx| {
                    if !this.external_drag_over {
                        this.external_drag_over = true;
                        cx.notify();
                    }
                }),
            )
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, _, cx| {
                this.external_drag_over = false;
                this.ingest_user_paths(dropped.paths().to_vec(), cx);
            }))
            .child(self.track_drags(cx))
            .children(keyboard)
            // Seek hover tracking
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.note_pointer(ev.position, cx);
                if this.dragging.is_none() {
                    let sb = this.seek_bounds.get();
                    let new_hover = if this.can_seek() && sb.contains(&ev.position) {
                        Some(fraction_in(sb, ev.position))
                    } else {
                        None
                    };
                    if new_hover != this.seek_hover {
                        this.seek_hover = new_hover;
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging.is_some() {
                        this.end_drag(cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging.is_some() {
                        this.end_drag(cx);
                    }
                }),
            )
            // Keep the resize cursor while the sidebar edge is being dragged,
            // even when the pointer runs ahead of the thin handle.
            .when(self.dragging == Some(SliderKind::Sidebar), |d| {
                d.cursor_col_resize()
            })
            .relative()
            .size_full()
            .flex()
            .flex_col()
            // The window's color is under it all, with the lyrics' background:
            // see `ui::layers`.
            .text_color(rgb(TEXT))
            .map(|d| {
                let sliding = self.full_view.slide.is_some();
                if self.full_view.open && !sliding {
                    return d.child(self.render_full_view(window, cx));
                }
                let compact = self.compact_layout();
                if sliding && !compact {
                    return d.child(self.render_sideways_slide(window, cx));
                }
                let above = compact.then(|| (insets.top, px(self.whole_page_scrolled())));
                let main_area = div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(self.lyrics_bg.place(self.lyrics_on_screen()))
                    .children(
                        self.page_washes()
                            .into_iter()
                            .map(|(wash, opacity)| render_page_wash(wash, opacity, above)),
                    )
                    .children(leaving_page)
                    .child(self.render_topbar(cx))
                    // The lyrics can only be laid out in one place at a time.
                    .when(!sliding || self.nav != NavView::Lyrics, |d| {
                        d.child(self.render_open_page(window, cx))
                    })
                    .when(!compact, |d| {
                        d.child(view_frame()).child(self.render_sidebar_edge(cx))
                    });
                if sliding {
                    return d.child(self.render_player_slide(main_area, window, cx));
                }
                // Keep all non-fullscreen chrome strictly clear of the status bar,
                // display cutouts, and side navbars. The bottom bar handles `insets.bottom`
                // internally so its PANEL background extends cleanly behind the navbar.
                let clear = |d: Div| d.pt(insets.top).pr(insets.right).pl(insets.left);
                if compact {
                    return clear(d)
                        .child(main_area)
                        .child(self.render_compact_player_bar(cx))
                        .child(self.render_bottom_nav(cx));
                }
                let body = div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.render_sidebar(cx))
                    .child(main_area);
                clear(d).child(body).child(self.render_player_bar(cx))
            })
            .when(self.external_drag_over && !self.dialog_open(), |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_2()
                        .rounded(px(CORNER))
                        .border_2()
                        .border_color(Hsla::from(rgb(palette().accent)))
                        .bg(with_alpha(palette().accent, 0.10))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .px_4()
                                .py_2()
                                .rounded(px(CORNER))
                                .bg(rgb(PANEL))
                                .shadow_lg()
                                .text_sm()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rgb(TEXT))
                                .child("Drop to add to your library"),
                        ),
                )
            })
            .children(self.render_held_song())
            .children(self.render_context_menu(cx))
            .children(leaving_dialogs)
            .children(self.render_open_dialogs(window, cx));
        self.decoded_images.dispatch_pending(cx);
        out
    }
}

/// The color at the top of a page: a gradient from left to right, made from
/// its cover or its icon's, or a hint of the accent color without either.
///
/// `opacity` can't be left to the element: it would apply to the color and to
/// what darkens it one by one, and the color would show through at the bottom.
///
/// On a phone, `above` is the height of the status bar, which it starts behind,
/// and how far the page is scrolled.
fn render_page_wash(wash: Wash, opacity: f32, above: Option<(Pixels, Pixels)>) -> Div {
    let (start, end) = wash.colors.unwrap_or_else(|| {
        let accent = Tint::accent().over(BG, 0.16);
        (accent, accent)
    });
    if let Some((above, scrolled)) = above {
        // Mobile GPUs are fill-rate bound: use a single clean vertical gradient
        // instead of 60+ overlapping strips and giant blurred BoxShadow hills.
        let height = scaled(wash.height).round();
        return div()
            .absolute()
            .top(-above - scrolled)
            .left_0()
            .w_full()
            .h(above + px(height))
            .bg(linear_gradient(
                180.,
                linear_color_stop(with_alpha(start, opacity * 0.92), 0.),
                linear_color_stop(with_alpha(BG, 0.), 1.),
            ));
    }
    // In enough parts that none of them shows.
    const PARTS: u8 = 10;
    // Most of the color is in the upper half, and it's nearly gone by the
    // songs.
    let darkness = |t: f32| (t * t * (3. - 2. * t)).powf(1.3) * opacity;
    let dark = |part: u8| with_alpha(BG, darkness(f32::from(part) / f32::from(PARTS)));
    let across = |alpha: f32| {
        linear_gradient(
            90.,
            linear_color_stop(with_alpha(start, alpha), 0.),
            linear_color_stop(with_alpha(end, alpha), 1.),
        )
    };
    // While it fades, the color is in strips that get weaker toward the bottom,
    // by as much as makes up for what is still see-through above them.
    let strips = if opacity < 1. { PARTS * 5 } else { 0 };
    let part_height = scaled(wash.height / f32::from(PARTS));
    let height = part_height * f32::from(PARTS);
    // Large soft shadows, so that one color isn't flat: a hill coming up
    // from the right, and a smaller one in front of it on the left. What
    // casts them is see-through.
    let hill = |left: f32, top: f32, width: f32, alpha: f32| {
        div()
            .absolute()
            .left(relative(left))
            .top(px(height * top))
            .w(relative(width))
            .h(px(height * 1.4))
            .rounded_full()
            .shadow(vec![
                BoxShadow::new(px(0.), px(0.), with_alpha(0x000000, alpha * opacity))
                    .blur_radius(px(height * 0.13)),
            ])
    };
    div()
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h(px(height))
        .overflow_hidden()
        .when(strips == 0, |d| d.bg(across(1.)))
        .children((0..strips).map(|strip| {
            let edge = |strip: u8| (height * f32::from(strip) / f32::from(strips)).round();
            let dark = darkness((f32::from(strip) + 0.5) / f32::from(strips));
            div()
                .absolute()
                .top(px(edge(strip)))
                .left_0()
                .w_full()
                .h(px(edge(strip + 1) - edge(strip)))
                .bg(across((opacity - dark) / (1. - dark)))
        }))
        .when(wash.colors.is_some(), |d| {
            d.child(hill(0.52, 0.06, 0.9, 0.3))
                .child(hill(0.24, 0.36, 1., 0.3))
        })
        .children((0..PARTS).map(|part| {
            div().w_full().h(px(part_height)).bg(linear_gradient(
                180.,
                linear_color_stop(dark(part), 0.),
                linear_color_stop(dark(part + 1), 1.),
            ))
        }))
}

impl MusicPlayer {
    /// The color at the top of the open page. The lyrics have none.
    pub(super) fn page_wash(&self) -> Option<Wash> {
        (self.nav != NavView::Lyrics).then(|| Wash {
            colors: self.tints.page,
            height: match self.tints.page {
                Some(_) => self.page_header_height() + 130.,
                None => 320.,
            },
        })
    }

    /// From the top of the view to what's under the page's header (unscaled).
    fn page_header_height(&self) -> f32 {
        let cover = match &self.nav {
            NavView::AlbumDetail(_) => self.header_cover(ALBUM_HERO_ART, 0.),
            NavView::ArtistDetail(_) => self.artist_header().picture,
            _ => self.header_cover(PLAYLIST_HERO_ART, 0.),
        };
        TOPBAR_HEIGHT + cover + HEADER_PADDING
    }

    /// Follow the pointer during a drag, wherever it goes. An open dialog
    /// keeps the pointer from everything under it, so this listens to the
    /// window itself.
    fn track_drags(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let player = cx.weak_entity();
        let (touched, held, slid) = (player.clone(), player.clone(), player.clone());
        let pressed = player.clone();
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    player
                        .update(cx, |this, cx| {
                            if this.dragging.is_none() {
                                if this.lyrics_editor.is_some() {
                                    this.update_lyrics_waveform_hover(ev.position, cx);
                                }
                                return;
                            }
                            if ev.pressed_button == Some(MouseButton::Left) {
                                this.update_drag(ev.position, cx);
                            } else {
                                this.end_drag(cx);
                            }
                        })
                        .ok();
                });
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        pressed
                            .update(cx, |this, cx| this.note_touch(ev.position, cx))
                            .ok();
                    }
                });
                window.on_mouse_event(move |ev: &LongPressEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        held.update(cx, |this, cx| this.hold_song(ev, cx)).ok();
                    }
                });
                window.on_mouse_event(move |ev: &ScrollEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture
                        && slid
                            .update(cx, |this, cx| {
                                this.pull_menu(ev, cx)
                                    || this.pan_player(ev, cx)
                                    || this.slide_song(ev, cx)
                            })
                            .unwrap_or(false)
                    {
                        cx.stop_propagation();
                    }
                });
                // See `touch_grip`.
                let player = touched;
                window.on_mouse_event(move |ev: &TouchDragEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    player
                        .update(cx, |this, cx| {
                            if ev.phase == TouchPhase::Started {
                                this.full_view.menu_seen = this.buttons_opacity() > 0.5;
                            }
                            this.note_touch(ev.position, cx);
                            match ev.phase {
                                _ if this.dragging.is_none() => {}
                                TouchPhase::Started => {}
                                TouchPhase::Moved => this.update_drag(ev.position, cx),
                                TouchPhase::Ended => this.end_drag(cx),
                                TouchPhase::Cancelled => {
                                    this.seek_preview = None;
                                    this.let_go_of_cover();
                                    this.let_go_of_player(cx);
                                    this.let_go_of_viewer();
                                    this.end_drag(cx);
                                }
                            }
                        })
                        .ok();
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// The playing song's color behind the small player and the tabs, from left to
    /// right. See `song_shade`.
    fn song_color(&self) -> Background {
        let color = |amount| rgb(self.tints.song.over(PANEL, amount));
        linear_gradient(
            90.,
            linear_color_stop(color(0.55), 0.),
            linear_color_stop(color(0.2), 1.),
        )
    }

    /// Goes over that color, which runs out from the top of the small player to the
    /// bottom of the tabs. This is for the part of them that starts at `top` and is
    /// this high.
    fn song_shade(&self, top: f32, height: f32) -> Div {
        let whole = SMALL_PLAYER_HEIGHT + TABS_HEIGHT + f32::from(self.window_insets.bottom);
        let shade = |at: f32| with_alpha(PANEL, (at / whole).min(1.));
        div().absolute().inset_0().bg(linear_gradient(
            180.,
            linear_color_stop(shade(top), 0.),
            linear_color_stop(shade(top + height), 1.),
        ))
    }

    /// Compact touch-friendly mini-player bar used on narrow phone screens.
    pub(super) fn render_compact_player_bar(&self, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let track = self.current_track();
        let playing = self.is_playing();
        let progress = self.duration.filter(|d| !d.is_zero()).map_or(0., |d| {
            (self.position.as_secs_f32() / d.as_secs_f32()).clamp(0., 1.)
        });
        let thumb = track.and_then(|t| t.thumb.clone());
        let title: gpui::SharedString = track
            .map(|t| t.title.clone())
            .unwrap_or_else(|| "Nothing playing".into());
        let artist: gpui::SharedString = track.and_then(|t| t.artist.clone()).unwrap_or_default();

        div()
            .relative()
            .flex_none()
            .w_full()
            .h(px(SMALL_PLAYER_HEIGHT))
            .bg(self.song_color())
            .child(self.song_shade(0., SMALL_PLAYER_HEIGHT))
            .border_t_1()
            .border_color(with_alpha(0xffffff, LINE_ALPHA))
            .flex()
            .flex_col()
            // Under those of the buttons.
            .child(touch_grip(0., Self::grab_player, cx))
            // Slim playback progress hairline along the top edge.
            .child(
                div()
                    .w_full()
                    .h(px(2.))
                    .bg(rgb(TRACK_BG))
                    .child(div().h_full().w(relative(progress)).bg(rgb(p.accent))),
            )
            .child(
                div()
                    .h(px(62.))
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .id("compact-now-playing")
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_full_view(cx)))
                            .child(
                                div()
                                    .size(px(44.))
                                    .flex_none()
                                    .rounded(px(CORNER))
                                    .overflow_hidden()
                                    .bg(rgb(TRACK_BG))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .map(|tile| match thumb {
                                        Some(img) => tile.child(
                                            art_at(img, 44.)
                                                .size_full()
                                                .object_fit(ObjectFit::Cover),
                                        ),
                                        None => tile.child(icon(Icon::Music, 20., MUTED)),
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .truncate()
                                            .child(title),
                                    )
                                    .when(!artist.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(MUTED))
                                                .truncate()
                                                .child(artist),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("compact-play-pause")
                            .relative()
                            .child(touch_grip(
                                0.,
                                |this, at, cx| this.grab_player_button(at, Self::toggle_play, cx),
                                cx,
                            ))
                            .size(px(44.))
                            .rounded(px(CORNER))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_play(cx)))
                            .child(icon(
                                if playing { Icon::Pause } else { Icon::Play },
                                22.,
                                TEXT,
                            )),
                    )
                    .child(
                        div()
                            .id("compact-next")
                            .relative()
                            .child(touch_grip(
                                0.,
                                |this, at, cx| this.grab_player_button(at, Self::next, cx),
                                cx,
                            ))
                            .size(px(44.))
                            .rounded(px(CORNER))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.next(cx)))
                            .child(icon(Icon::Next, 20., TEXT)),
                    ),
            )
    }

    /// Touch bottom navigation bar replacing the sidebar on narrow phone screens.
    pub(super) fn render_bottom_nav(&self, cx: &mut Context<Self>) -> Div {
        let p = palette();
        let tab =
            |id: &'static str, label: &'static str, glyph: Icon, target: NavView, active: bool| {
                let color = if active { p.accent } else { MUTED };
                div()
                    .id(id)
                    .flex_1()
                    .h(px(56.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_0p5()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.navigate(target.clone(), cx)))
                    .child(icon(glyph, 20., color))
                    .child(div().text_xs().text_color(rgb(color)).child(label))
            };

        let height = px(TABS_HEIGHT) + self.window_insets.bottom;
        div()
            .relative()
            .flex_none()
            .w_full()
            .bg(self.song_color())
            .child(self.song_shade(SMALL_PLAYER_HEIGHT, f32::from(height)))
            .h(height)
            .pb(self.window_insets.bottom)
            .flex()
            .items_center()
            .child(tab(
                "nav-tab-songs",
                "Songs",
                Icon::Music,
                NavView::Songs,
                self.nav == NavView::Songs,
            ))
            .child(tab(
                "nav-tab-albums",
                "Albums",
                Icon::Disc,
                NavView::Albums,
                matches!(self.nav, NavView::Albums | NavView::AlbumDetail(_)),
            ))
            .child(tab(
                "nav-tab-artists",
                "Artists",
                Icon::Users,
                NavView::Artists,
                matches!(self.nav, NavView::Artists | NavView::ArtistDetail(_)),
            ))
            .child(tab(
                "nav-tab-library",
                "Library",
                Icon::Folder,
                NavView::Library,
                matches!(
                    self.nav,
                    NavView::Library
                        | NavView::Favorites
                        | NavView::History(_)
                        | NavView::Stats
                        | NavView::Playlist(_)
                ),
            ))
            .child(tab(
                "nav-tab-queue",
                "Queue",
                Icon::Queue,
                NavView::Queue,
                self.nav == NavView::Queue,
            ))
    }
}
