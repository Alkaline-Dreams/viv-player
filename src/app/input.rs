//! Typing: the search box, playlist names and colour codes.

use gpui::{ClipboardItem, Context, KeyDownEvent, MouseDownEvent, Window};

use crate::{
    app::{
        MusicPlayer,
        state::{ActiveInput, NavView, SliderKind},
    },
    ui::{
        color_picker,
        text_edit::{self, EditOutcome},
    },
};

impl MusicPlayer {
    /// A text field was tapped. The phone's keyboard comes back for that if it was
    /// closed.
    pub(crate) fn note_field_tap(&mut self) {
        #[cfg(target_os = "android")]
        {
            self.keyboard.tapped = true;
        }
    }

    /// Stop typing, and keep what was typed.
    pub(crate) fn leave_text_field(&mut self, cx: &mut Context<Self>) {
        match self.active_input.take() {
            Some(ActiveInput::PlaylistName(ix)) => self.finish_playlist_rename(ix),
            Some(ActiveInput::LyricLine) => {
                if let Some(ed) = &mut self.lyrics_editor {
                    ed.commit_inline_edit();
                }
            }
            Some(_) => {}
            None => return,
        }
        cx.notify();
    }

    pub(crate) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ActiveInput::PlaylistName(ix)) = self.active_input {
            self.finish_playlist_rename(ix);
        }
        self.full_view.open = false;
        if self.nav == NavView::Lyrics {
            self.navigate(self.last_non_lyrics_view.clone(), cx);
        }
        self.search_edit.select_all();
        self.active_input = Some(ActiveInput::Search);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub(crate) fn clear_search(&mut self, cx: &mut Context<Self>) {
        if !self.search_query.is_empty() || !self.search_edit.text().is_empty() {
            self.search_edit.clear();
            self.search_query.clear();
            *self.search_layout.borrow_mut() = Default::default();
            self.invalidate_search_cache();
            self.reset_library_scroll();
            cx.notify();
        }
    }

    pub(crate) fn search_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ActiveInput::PlaylistName(ix)) = self.active_input {
            self.finish_playlist_rename(ix);
        }
        self.note_field_tap();
        let was_focused = self.active_input == Some(ActiveInput::Search);
        self.active_input = Some(ActiveInput::Search);
        window.focus(&self.focus_handle, cx);
        let at = self
            .search_layout
            .borrow()
            .index_at(f32::from(ev.position.x));
        if let Some(i) = at {
            match ev.click_count {
                0 | 1 => {
                    self.search_edit.set_cursor(i, ev.modifiers.shift);
                    self.dragging = Some(SliderKind::SearchSelect);
                }
                2 => self.search_edit.select_word_at(i),
                _ => self.search_edit.select_all(),
            }
        } else if !was_focused {
            self.search_edit
                .set_cursor(self.search_edit.text().len(), false);
        }
        cx.notify();
    }

    /// Open the name editor for playlist ix, with the whole name selected.
    pub(crate) fn begin_playlist_rename(&mut self, ix: usize) {
        if let Some(ActiveInput::PlaylistName(cur)) = self.active_input
            && cur != ix
        {
            self.finish_playlist_rename(cur);
        }
        let Some(pl) = self.library_store.playlists.get(ix) else {
            return;
        };
        *self.rename_layout.borrow_mut() = Default::default();
        self.rename_edit = Some(text_edit::TextEdit::new_selected(&pl.name, 80));
        self.active_input = Some(ActiveInput::PlaylistName(ix));
    }

    /// Accept the typed name. A blank name keeps the old one.
    pub(crate) fn finish_playlist_rename(&mut self, ix: usize) {
        if let Some(edit) = self.rename_edit.take()
            && let Some(pl) = self.library_store.playlists.get_mut(ix)
        {
            let name = edit.text().trim();
            if !name.is_empty() && name != pl.name {
                pl.name = name.to_string();
                self.library_dirty = true;
            }
        }
        if self.active_input == Some(ActiveInput::PlaylistName(ix)) {
            self.active_input = None;
        }
    }

    /// Mouse press in the name field: place the caret (shift extends the
    /// selection) and start drag-selecting; double-click selects a word,
    /// triple-click everything.
    pub(crate) fn rename_mouse_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        self.note_field_tap();
        cx.notify();
        let at = self
            .rename_layout
            .borrow()
            .index_at(f32::from(ev.position.x));
        let (Some(i), Some(edit)) = (at, self.rename_edit.as_mut()) else {
            return;
        };
        match ev.click_count {
            0 | 1 => {
                edit.set_cursor(i, ev.modifiers.shift);
                self.dragging = Some(SliderKind::TextSelect);
            }
            2 => edit.select_word_at(i),
            _ => edit.select_all(),
        }
    }

    /// Throw the typed name away.
    pub(crate) fn cancel_playlist_rename(&mut self) {
        self.rename_edit = None;
        if self.dragging == Some(SliderKind::TextSelect) {
            self.dragging = None;
        }
        if matches!(self.active_input, Some(ActiveInput::PlaylistName(_))) {
            self.active_input = None;
        }
    }

    pub(crate) fn on_key_down(
        &mut self,
        ev: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(target_os = "android")]
        if ev.keystroke.key == "escape" && self.active_input.is_some() {
            self.leave_text_field(cx);
            cx.stop_propagation();
            return;
        }
        if self.lyrics_editor_key_down(ev, cx) {
            cx.stop_propagation();
            return;
        }
        if self.crop_editor.is_some() && ev.keystroke.key == "enter" {
            self.save_crop(cx);
            cx.stop_propagation();
            return;
        }
        let Some(input) = self.active_input.clone() else {
            return;
        };
        let ks = &ev.keystroke;
        let key = ks.key.as_str();

        if let ActiveInput::Tag(ix) = input {
            self.tag_key_down(ix, ks, cx);
            cx.stop_propagation();
            return;
        }

        if input == ActiveInput::PickerSearch {
            self.picker_key_down(ks, cx);
            cx.stop_propagation();
            return;
        }

        if let ActiveInput::PlaylistName(ix) = input {
            let Some(edit) = self.rename_edit.as_mut() else {
                self.active_input = None;
                return;
            };
            match edit.handle_key(ks) {
                EditOutcome::Commit => self.finish_playlist_rename(ix),
                EditOutcome::Cancel => self.cancel_playlist_rename(),
                EditOutcome::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                EditOutcome::Paste => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        edit.insert(text.trim());
                    }
                }
                EditOutcome::Changed | EditOutcome::Moved | EditOutcome::Ignored => {}
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if input == ActiveInput::Search {
            let mut text_changed = false;
            match self.search_edit.handle_key(ks) {
                EditOutcome::Commit => {
                    self.active_input = None;
                    self.ensure_view_cache();
                    let visible = self.cached_visible_song_arc();
                    if !visible.is_empty()
                        && matches!(
                            self.nav,
                            NavView::Songs | NavView::Favorites | NavView::History(_)
                        )
                    {
                        if self.nav == NavView::Favorites {
                            self.play_favorites_list(&visible, 0, false, cx);
                        } else {
                            self.play_library_list(&visible, 0, cx);
                        }
                    }
                }
                EditOutcome::Cancel => {
                    if !self.search_query.is_empty() {
                        self.clear_search(cx);
                    } else {
                        self.active_input = None;
                    }
                }
                EditOutcome::Copy(text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    if self.search_edit.text() != self.search_query {
                        text_changed = true;
                    }
                }
                EditOutcome::Paste => {
                    if let Some(pasted) = cx.read_from_clipboard().and_then(|c| c.text())
                        && self.search_edit.insert(pasted.trim())
                    {
                        text_changed = true;
                    }
                }
                EditOutcome::Changed => text_changed = true,
                EditOutcome::Moved | EditOutcome::Ignored => {}
            }
            if text_changed {
                self.search_query = self.search_edit.text().to_string();
                self.invalidate_search_cache();
                self.reset_library_scroll();
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if key == "escape" {
            if let Some(cp) = self.color_picker.as_mut() {
                cp.hex_buf = color_picker::format_hex(cp.rgb());
            }
            self.active_input = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if key == "enter" {
            if let Some(raw) = self.color_picker.as_ref().map(|p| p.hex_buf.clone()) {
                if let Some(c) = color_picker::parse_hex(&raw) {
                    self.apply_color_picker_rgb(c, cx);
                } else if let Some(cp) = self.color_picker.as_mut() {
                    cp.hex_buf = color_picker::format_hex(cp.rgb());
                }
            }
            self.active_input = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }

        if input == ActiveInput::ColorHex {
            let mut updated_hex: Option<String> = None;
            if let Some(cp) = self.color_picker.as_mut() {
                if key == "backspace" {
                    if ks.modifiers.control {
                        cp.hex_buf.clear();
                    } else {
                        cp.hex_buf.pop();
                    }
                    updated_hex = Some(cp.hex_buf.clone());
                } else if (ks.modifiers.control || ks.modifiers.platform)
                    && key.eq_ignore_ascii_case("v")
                {
                    if let Some(pasted) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        let cleaned: String = pasted
                            .trim()
                            .chars()
                            .filter(|c| *c == '#' || c.is_ascii_hexdigit())
                            .take(7)
                            .collect();
                        if !cleaned.is_empty() {
                            cp.hex_buf = cleaned.to_ascii_uppercase();
                            updated_hex = Some(cp.hex_buf.clone());
                        }
                    }
                } else if !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform {
                    let typed = ks
                        .key_char
                        .as_deref()
                        .or_else(|| (key.chars().count() == 1).then_some(key));
                    if let Some(s) = typed {
                        for ch in s.chars() {
                            if (ch == '#' && cp.hex_buf.is_empty())
                                || (ch.is_ascii_hexdigit() && cp.hex_buf.len() < 7)
                            {
                                cp.hex_buf.push(ch.to_ascii_uppercase());
                            }
                        }
                        updated_hex = Some(cp.hex_buf.clone());
                    }
                }
            } else {
                self.active_input = None;
                return;
            }
            if let Some(raw) = updated_hex {
                let digits = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
                if digits.len() == 6
                    && let Some(c) = color_picker::parse_hex(&raw)
                    && let Some(cp) = self.color_picker.as_mut()
                {
                    let target = cp.target;
                    let (h, s, v) = color_picker::rgb_to_hsv(c);
                    if s > 0.001 && v > 0.001 {
                        cp.h = h;
                    }
                    cp.s = s;
                    cp.v = v;
                    self.apply_color_to_target(target, c, cx);
                }
            }
            cx.stop_propagation();
            cx.notify();
        }
    }
}
