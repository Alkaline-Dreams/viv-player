//! The window: puts the views together and routes keys, clicks and drops.

use std::sync::atomic::Ordering as AtomicOrdering;

use gpui::{
    Context, DispatchPhase, DragMoveEvent, ExternalPaths, Hsla, MouseButton, MouseMoveEvent,
    NavigationDirection, Window, WindowBounds, canvas, div, prelude::*, px, rgb,
};

use crate::{
    actions::{
        CloseMenu, FocusSearch, NavBack, NavForward, NextTrack, OpenSettings, PlayPause, PrevTrack,
        Quit, SeekBackward, SeekForward, SelectAll, ToggleFavorite, ToggleFullView, ToggleLyrics,
        ToggleMute, ToggleQueue, ToggleRepeat, ToggleShuffle, ToggleTrackInfo, VolumeDown,
        VolumeUp,
    },
    app::{
        MusicPlayer,
        state::{ActiveInput, NavView, SliderKind},
    },
    settings::{self, palette},
    theme::{
        BASE_REM, BG, CORNER, ERROR, PANEL, TEXT, UI_SCALE_BITS, ui_scale, ui_scale_for_width,
        with_alpha,
    },
    ui::widgets::fraction_in,
};

impl Render for MusicPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.decoded_images.collect(window, cx);
        self.decoded_images.dispatch_pending(cx);
        // A text field opened without a window at hand (e.g. a new
        // playlist's name) still needs the keyboard.
        if self.active_input.is_some() && !self.focus_handle.is_focused(window) {
            window.focus(&self.focus_handle, cx);
        }
        let scale = ui_scale_for_width(f32::from(window.viewport_size().width));
        if (scale - ui_scale()).abs() > 0.005 {
            UI_SCALE_BITS.store(scale.to_bits(), AtomicOrdering::Relaxed);
            window.set_rem_size(px(BASE_REM * scale));
        }
        self.window_width = f32::from(window.viewport_size().width);
        self.table_slide.offset = self.table_slide.offset.min(self.table_overhang());
        if self.full_view.open != self.full_view.window_is_full {
            self.full_view.window_is_full = self.full_view.open;
            window.toggle_fullscreen();
        }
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
        self.ensure_view_cache();
        self.sync_selection();
        self.step_shown_song(window, cx);
        self.step_lyrics(window, cx);
        self.step_lyrics_editor(window);
        self.step_smooth_scroll(window);
        self.sync_window_title(window);
        // Only drive per-frame redraws for the 3-bar playing indicator when
        // the playing track row was actually rendered on screen last frame
        // (avoids burning 60-144 FPS when scrolled away or on another view).
        let shows_playing_bars = !matches!(
            self.nav,
            NavView::Lyrics | NavView::Albums | NavView::Artists
        );
        let was_bar_visible = self.playing_bar_drawn.replace(false);
        if shows_playing_bars && self.is_playing() && was_bar_visible {
            window.request_animation_frame();
        }
        if self.drag.is_some() && !cx.has_active_drag() {
            self.drag = None;
        }
        if self.external_drag_over && !cx.has_active_drag() {
            self.external_drag_over = false;
        }
        self.step_autoscroll(window);

        let shortcuts_free =
            !self.show_settings && !self.dialog_open() && self.active_input.is_none();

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
            .on_action(cx.listener(move |this, _: &PlayPause, _, cx| {
                if shortcuts_free {
                    this.toggle_play(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &NextTrack, _, cx| {
                if shortcuts_free {
                    this.next(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &PrevTrack, _, cx| {
                if shortcuts_free {
                    this.prev(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &SeekForward, _, cx| {
                if shortcuts_free {
                    this.seek_relative(5, cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &SeekBackward, _, cx| {
                if shortcuts_free {
                    this.seek_relative(-5, cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &ToggleLyrics, _, cx| {
                if shortcuts_free {
                    this.toggle_lyrics(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &ToggleQueue, _, cx| {
                if shortcuts_free {
                    this.toggle_queue(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &ToggleFullView, _, cx| {
                if shortcuts_free {
                    this.toggle_full_view(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &ToggleMute, _, cx| {
                if shortcuts_free {
                    this.toggle_mute(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &ToggleFavorite, _, cx| {
                if shortcuts_free {
                    this.toggle_favorite_current(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleTrackInfo, _, cx| {
                if !this.show_settings
                    && this.tag_editor.is_none()
                    && this.crop_editor.is_none()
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
            .on_action(cx.listener(move |this, _: &SelectAll, _, cx| {
                if shortcuts_free {
                    this.select_all(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseMenu, _, cx| {
                if let Some(ActiveInput::PlaylistName(ix)) = this.active_input {
                    this.finish_playlist_rename(ix);
                }
                this.active_input = None;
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
                    && !this.show_settings;
                if nothing_open && this.full_view.open {
                    this.toggle_full_view(cx);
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
                if this.tag_editor.is_none() && this.crop_editor.is_none() {
                    this.toggle_settings(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &ToggleShuffle, _, cx| {
                if shortcuts_free {
                    this.toggle_shuffle(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &ToggleRepeat, _, cx| {
                if shortcuts_free {
                    this.toggle_repeat(cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &VolumeUp, _, cx| {
                if shortcuts_free {
                    let v = this.volume();
                    this.set_volume(v + 0.05, cx);
                }
            }))
            .on_action(cx.listener(move |this, _: &VolumeDown, _, cx| {
                if shortcuts_free {
                    let v = this.volume();
                    this.set_volume(v - 0.05, cx);
                }
            }))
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
            // Seek hover tracking
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.note_pointer(ev.position);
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
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .map(|d| {
                if self.full_view.open {
                    return d.child(self.render_full_view(window, cx));
                }
                d.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .child(self.render_sidebar(cx))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .min_h_0()
                                .flex()
                                .flex_col()
                                .child(self.render_topbar(cx))
                                .child(self.render_main_view(window, cx)),
                        ),
                )
                .when_some(self.status.clone(), |d, status| {
                    d.child(
                        div()
                            .px_4()
                            .py_1()
                            .bg(rgb(PANEL))
                            .text_xs()
                            .text_color(rgb(ERROR))
                            .child(status),
                    )
                })
                .child(self.render_player_bar(cx))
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
            .children(self.render_context_menu(cx))
            .children(self.render_track_info(cx))
            .children(self.render_tag_editor(cx))
            .children(self.render_crop_editor(window, cx))
            .children(self.render_lyrics_editor(cx))
            .children(self.render_settings(cx));
        self.decoded_images.dispatch_pending(cx);
        out
    }
}

impl MusicPlayer {
    /// Follow the pointer during a drag, wherever it goes. An open dialog
    /// keeps the pointer from everything under it, so this listens to the
    /// window itself.
    fn track_drags(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let player = cx.weak_entity();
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
            },
        )
        .absolute()
        .size_0()
    }
}
