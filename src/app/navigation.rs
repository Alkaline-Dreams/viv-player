//! Moving between views, and opening menus and dialogs.

use std::path::PathBuf;

use gpui::{Context, Pixels, Point, point, px};

use crate::{
    app::{
        MusicPlayer,
        state::{ActiveInput, ContextMenu, ContextTarget, InfoModalState, NavView},
    },
    tags::metadata,
    ui::{color_picker::ColorPickerTarget, dialogs::Dialog},
};

/// How a page is reached.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Going {
    There,
    Back,
    Forward,
}

impl MusicPlayer {
    pub(crate) fn can_go_back(&self) -> bool {
        !self.nav_back_stack.is_empty()
    }

    pub(crate) fn can_go_forward(&self) -> bool {
        !self.nav_forward_stack.is_empty()
    }

    pub(crate) fn go_back(&mut self, cx: &mut Context<Self>) {
        let Some(prev) = self.nav_back_stack.pop() else {
            return;
        };
        let cur = self.nav.clone();
        self.nav_forward_stack.push(cur);
        self.navigate_internal(prev, Going::Back, cx);
    }

    pub(crate) fn go_forward(&mut self, cx: &mut Context<Self>) {
        let Some(next) = self.nav_forward_stack.pop() else {
            return;
        };
        let cur = self.nav.clone();
        self.nav_back_stack.push(cur);
        self.navigate_internal(next, Going::Forward, cx);
    }

    pub(crate) fn navigate(&mut self, target: NavView, cx: &mut Context<Self>) {
        self.navigate_internal(target, Going::There, cx);
    }

    fn navigate_internal(&mut self, target: NavView, going: Going, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.drag = None;
        if target == NavView::Lyrics && self.compact_layout() {
            if !self.full_view.open {
                self.toggle_full_view(cx);
            }
            self.ask_for_lyrics(cx);
            return;
        }
        // Going somewhere means seeing it.
        if self.full_view.open && self.phone_player() {
            self.toggle_full_view(cx);
        }
        self.full_view.open = false;
        if self
            .picking_playlist_icon
            .is_some_and(|ix| target != NavView::Playlist(ix))
        {
            self.picking_playlist_icon = None;
        }
        if let Some(cp) = &self.color_picker
            && matches!(
                cp.target,
                ColorPickerTarget::PlaylistGradientStart(ix)
                    | ColorPickerTarget::PlaylistGradientEnd(ix)
                    if target != NavView::Playlist(ix)
            )
        {
            self.color_picker = None;
            if self.active_input == Some(ActiveInput::ColorHex) {
                self.active_input = None;
            }
        }
        if let ActiveInput::PlaylistName(ix) =
            &self.active_input.clone().unwrap_or(ActiveInput::Search)
            && self.active_input == Some(ActiveInput::PlaylistName(*ix))
            && target != NavView::Playlist(*ix)
        {
            self.finish_playlist_rename(*ix);
        }
        if target == NavView::Lyrics {
            if self.nav != NavView::Lyrics {
                self.last_non_lyrics_view = self.nav.clone();
            }
            self.lyrics_anim.snap_next_frame();
        } else {
            self.last_non_lyrics_view = target.clone();
        }
        if self.nav != target {
            self.begin_page_change(&target, going == Going::Back);
            if going == Going::There {
                if self.compact_layout() && target.is_tab() {
                    // The tabs are where things start. Android's Back goes to the
                    // first one, and from there out of the app.
                    self.nav_back_stack.clear();
                    if target != NavView::Songs {
                        self.nav_back_stack.push(NavView::Songs);
                    }
                } else {
                    self.nav_back_stack.push(self.nav.clone());
                    if self.nav_back_stack.len() > 64 {
                        self.nav_back_stack.remove(0);
                    }
                }
                self.nav_forward_stack.clear();
            }
            // While it fades out it's still needed.
            if self.nav == NavView::Stats && self.page_change.is_none() {
                self.drop_stats();
            }
            self.nav = target.clone();
            self.table_slide.offset = 0.;
            self.open_dropdown = None;
            if target == NavView::Stats {
                self.stats_smooth.handle.set_offset(point(px(0.), px(0.)));
                self.stats_smooth.sync();
                self.load_stats(cx);
            }
            if target == NavView::Queue {
                self.scroll_queue_to_current();
            } else {
                self.reset_library_scroll();
            }
        }
        cx.notify();
    }

    pub(crate) fn scroll_queue_to_current(&mut self) {
        if let Some(cur) = self.current {
            self.playlist_scroll
                .scroll_to_item(cur, gpui::ScrollStrategy::Center);
        } else {
            self.playlist_scroll
                .0
                .borrow()
                .base_handle
                .set_offset(point(px(0.), px(0.)));
        }
        self.playlist_smooth.sync();
    }

    pub(crate) fn open_track_info(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.dismiss(Dialog::Settings);
        self.info_modal = Some(InfoModalState::Loading(path.clone()));
        self.info_smooth.handle.set_offset(point(px(0.), px(0.)));
        self.info_smooth.sync();
        cx.notify();

        let task = cx.background_executor().spawn({
            let path = path.clone();
            async move { metadata::read_info(&path) }
        });
        cx.spawn(async move |this, cx| {
            let info = task.await;
            this.update(cx, |this, cx| {
                if matches!(&this.info_modal, Some(InfoModalState::Loading(p)) if p == &path) {
                    this.info_modal = Some(InfoModalState::Ready(Box::new(info)));
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn close_track_info(&mut self, cx: &mut Context<Self>) {
        if self.dismiss(Dialog::TrackInfo) {
            cx.notify();
        }
    }

    pub(crate) fn toggle_track_info_current(&mut self, cx: &mut Context<Self>) {
        if self.info_modal.is_some() {
            self.close_track_info(cx);
        } else if let Some(path) = self.playing_track_path() {
            self.open_track_info(path, cx);
        }
    }

    pub(crate) fn reset_library_scroll(&mut self) {
        self.library_scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(0.)));
        self.library_smooth.sync();
        self.grid_scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(0.)));
        self.grid_smooth.sync();
        self.artist_albums_smooth
            .handle
            .set_offset(point(px(0.), px(0.)));
        self.artist_albums_smooth.sync();
    }

    pub(crate) fn open_context_menu(
        &mut self,
        target: ContextTarget,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        // The phone's keyboard would be in front of it.
        self.leave_text_field(cx);
        let target = self.menu_target(target);
        self.context_menu = Some(ContextMenu { target, position });
        cx.notify();
    }

    pub(crate) fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.context_menu.take().is_some() {
            cx.notify();
        }
    }
}
