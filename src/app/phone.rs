//! What only a phone has: a Back button, and access to files that the user can
//! allow or not.

use std::time::{Duration, Instant};

use gpui::{Context, Point};

use crate::{
    android::files::{self, Access},
    app::MusicPlayer,
    lyrics,
};

/// How long the player waits for Android to turn it upright. It never does if the
/// player shares the screen with another app.
const TURNING_BACK: Duration = Duration::from_secs(1);

impl MusicPlayer {
    /// Only the full-screen player can be held sideways, once it's all the way up.
    /// Leaving it turns the player upright, and the page is there after that.
    pub(crate) fn allow_sideways(&mut self, cx: &mut Context<Self>) {
        let view = &mut self.full_view;
        // A finger that pulls it down may still push it back up.
        let allowed = view.open && (view.slide.is_none() || view.may_turn);
        if std::mem::replace(&mut view.may_turn, allowed) == allowed {
            return;
        }
        crate::android::allow_sideways(allowed);
        if allowed || !self.sideways_phone() {
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TURNING_BACK).await;
            this.update(cx, |this, cx| {
                if this.turning_back() {
                    this.full_view.slide = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
    /// Held sideways, the full-screen player has the whole screen, which stays on.
    pub(crate) fn take_whole_screen(&mut self) {
        let whole = self.full_view.shown() && self.sideways_phone();
        if std::mem::replace(&mut self.full_view.has_screen, whole) == whole {
            return;
        }
        crate::android::take_screen(whole);
        if whole {
            // The lyrics may have been behind the cover.
            self.update_lyric_line();
            self.lyrics_anim.snap_next_frame();
            // The menu is there to begin with.
            self.full_view.menu_woke = None;
            self.pointer = Some((Point::default(), Instant::now()));
        }
    }

    /// The Back button, with nothing open over the page. If there's nowhere to
    /// go back to, Android leaves the app.
    pub(crate) fn press_back(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if self.context_menu.is_some() {
            self.close_context_menu(cx);
        } else if self.open_dropdown.is_some() {
            self.close_dropdown(cx);
        } else if self.lyrics_sync_open {
            self.lyrics_sync_open = false;
        } else if self.selected_count() > 0 {
            self.selection.clear();
        } else if !self.search_query.is_empty() {
            self.clear_search(cx);
        } else if self.can_go_back() {
            self.go_back(cx);
        } else {
            cx.propagate();
        }
    }

    pub(crate) fn prompt_add_library_folder(&mut self, cx: &mut Context<Self>) {
        let (tell, picked) = futures_channel::oneshot::channel();
        // The picker is open for as long as the user likes.
        std::thread::spawn(move || tell.send(files::pick_folder()).ok());
        cx.spawn(async move |this, cx| {
            let Ok(picked) = picked.await else {
                return;
            };
            this.update(cx, |this, cx| {
                match picked {
                    Ok(None) => {}
                    Ok(Some(folder)) if this.library_store.folders.contains(&folder) => {
                        this.notices
                            .problem("That folder is already in the library");
                    }
                    Ok(Some(folder)) => this.add_library_folder(folder, cx),
                    Err(problem) => this.notices.problem(problem),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Back from somewhere else, where the user may have allowed more: look for
    /// what couldn't be read before.
    pub(crate) fn check_file_access(&mut self, cx: &mut Context<Self>) {
        let access = Access::now();
        let before = std::mem::replace(&mut self.file_access, access);
        if access != before {
            cx.notify();
        }
        if access <= before {
            return;
        }
        self.manual_rescan_library(cx);
        if let Some(track) = self.current_track()
            && self.lyrics().is_none()
        {
            let (id, path) = (track.id, track.path.clone());
            let own = cx
                .background_executor()
                .spawn(async move { lyrics::read_own(&path) });
            cx.spawn(async move |this, cx| {
                let own = own.await;
                this.update(cx, |this, cx| {
                    if own.is_some() && this.lyrics().is_none() {
                        this.show_lyrics(id, own, cx);
                    }
                })
                .ok();
            })
            .detach();
        }
    }
}
