//! What only a phone has: a Back button, and access to files that the user can
//! allow or not.

use gpui::Context;

use crate::{android::files::Access, app::MusicPlayer, lyrics};

impl MusicPlayer {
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
