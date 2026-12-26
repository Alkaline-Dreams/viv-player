//! The phone's on-screen keyboard. What it types goes to the open text field
//! the way key presses do, so each field only has one way to change.

use std::ops::Range;

use gpui::{
    App, Bounds, Context, InputHandler, IntoElement, KeyDownEvent, Keystroke, Pixels, Point,
    Styled as _, UTF16Selection, WeakEntity, Window, canvas,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ActiveInput, NavView},
    },
    theme::scaled,
    ui::text_edit::TextEdit,
};

#[derive(Default)]
pub(crate) struct PhoneKeyboard {
    /// The field it was last opened for.
    field: Option<ActiveInput>,
    /// The word it's still working on, which it may replace as a whole. In
    /// bytes of the field's text.
    composing: Option<Range<usize>>,
    /// What it takes of the window, and whether that just changed.
    height: Pixels,
    moved: bool,
}

/// The byte that's `units` UTF-16 units into the text, or its end.
fn from_utf16(text: &str, units: usize) -> usize {
    let mut passed = 0;
    for (at, c) in text.char_indices() {
        if passed >= units {
            return at;
        }
        passed += c.len_utf16();
    }
    text.len()
}

fn to_utf16(text: &str, range: &Range<usize>) -> Range<usize> {
    let units = |to: usize| text.get(..to).unwrap_or(text).encode_utf16().count();
    units(range.start)..units(range.end)
}

impl MusicPlayer {
    /// Lets the keyboard type into the open field, and has Android show it.
    pub(crate) fn phone_keyboard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        // Once everything has made room for it, the field may be out of view.
        let height = self.window_insets.bottom;
        if height != self.keyboard.height {
            self.keyboard.height = height;
            self.keyboard.moved = true;
            window.request_animation_frame();
        } else if std::mem::take(&mut self.keyboard.moved) {
            self.show_open_field();
        }
        if self.active_input != self.keyboard.field {
            let had_one = self.keyboard.field.is_some();
            self.keyboard.field = self.active_input.clone();
            self.keyboard.composing = None;
            // It opens for the first field by itself, but isn't told that
            // it's typing into another one.
            if had_one && self.active_input.is_some() {
                gpui_mobile::show_keyboard();
            }
        }
        self.active_input.as_ref()?;
        let (player, focus) = (cx.weak_entity(), self.focus_handle.clone());
        Some(
            canvas(
                |_, _, _| (),
                move |_, (), window, cx| window.handle_input(&focus, Typing(player), cx),
            )
            .absolute()
            .size_0(),
        )
    }

    fn show_open_field(&mut self) {
        match self.active_input {
            Some(ActiveInput::Tag(ix)) => self.scroll_to_tag(ix),
            Some(ActiveInput::LyricLine) => {
                if let Some(ed) = &mut self.lyrics_editor {
                    let line = ed.editing.as_ref().map_or(ed.selected, |(ix, ..)| *ix);
                    ed.list_scroll
                        .scroll_to_item(line, gpui::ScrollStrategy::Center);
                    ed.scroll.sync();
                }
            }
            Some(ActiveInput::PlaylistName(_)) if self.nav == NavView::Library => {
                let field = self.rename_bounds.get();
                let (top, bottom) = (f32::from(field.top()), f32::from(field.bottom()));
                self.sidebar_smooth.bring_into_view(top - 24., bottom + 24.);
            }
            // It's right above the square of colors.
            Some(ActiveInput::ColorHex) if self.show_settings => {
                let below = f32::from(self.color_sv_bounds.get().top());
                self.settings_smooth
                    .bring_into_view(below - scaled(50.), below + 16.);
            }
            _ => {}
        }
    }

    /// The keyboard was closed, which keeps what was typed.
    pub(crate) fn leave_text_field(&mut self, cx: &mut Context<Self>) {
        match self.active_input {
            Some(ActiveInput::PlaylistName(ix)) => self.finish_playlist_rename(ix),
            Some(ActiveInput::LyricLine) => {
                if let Some(ed) = &mut self.lyrics_editor {
                    ed.commit_inline_edit();
                }
            }
            _ => {}
        }
        self.active_input = None;
        cx.notify();
    }

    /// The open field, except for color codes, which are only typed at the end.
    fn open_field(&mut self) -> Option<&mut TextEdit> {
        match self.active_input.as_ref()? {
            ActiveInput::Search => Some(&mut self.search_edit),
            ActiveInput::PickerSearch => Some(&mut self.song_picker.as_mut()?.search),
            ActiveInput::PlaylistName(_) => self.rename_edit.as_mut(),
            ActiveInput::Tag(ix) => {
                let boxes = &mut self.tag_editor.as_mut()?.boxes;
                Some(&mut boxes.get_mut(*ix)?.edit)
            }
            ActiveInput::LyricLine => {
                let (_, edit, _) = self.lyrics_editor.as_mut()?.editing.as_mut()?;
                Some(edit)
            }
            ActiveInput::ColorHex => None,
        }
    }

    /// The open field's text, and what's selected in it.
    fn field_text(&mut self) -> Option<(String, Range<usize>)> {
        if let Some(edit) = self.open_field() {
            return Some((edit.text().to_string(), edit.selection_range()));
        }
        let code = &self.color_picker.as_ref()?.hex_buf;
        Some((code.clone(), code.len()..code.len()))
    }

    fn press(
        &mut self,
        key: &str,
        types: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let press = KeyDownEvent {
            keystroke: Keystroke {
                modifiers: Default::default(),
                key: key.into(),
                key_char: types.map(Into::into),
            },
            is_held: false,
            prefer_character_input: false,
        };
        self.on_key_down(&press, window, cx);
    }

    /// Put `new` in place of `range`, and return where it ended up.
    fn type_over(
        &mut self,
        range: Range<usize>,
        new: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        let (text, _) = self.field_text()?;
        let end = range.end.min(text.len());
        let start = range.start.min(end);
        if let Some(edit) = self.open_field() {
            edit.set_cursor(start, false);
            edit.set_cursor(end, true);
            if new.is_empty() && start < end {
                self.press("backspace", None, window, cx);
            }
        } else {
            for _ in text.get(start..end)?.chars() {
                self.press("backspace", None, window, cx);
            }
        }
        if !new.is_empty() {
            self.press("", Some(new), window, cx);
        }
        let (_, after) = self.field_text()?;
        Some(start..after.end.max(start))
    }

    fn press_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.active_input {
            // Rather than play the first song.
            Some(ActiveInput::Search) => self.leave_text_field(cx),
            // Rather than save the song.
            Some(ActiveInput::Tag(_)) => self.press("tab", None, window, cx),
            _ => self.press("enter", None, window, cx),
        }
    }
}

struct Typing(WeakEntity<MusicPlayer>);

impl Typing {
    fn with<T>(
        &self,
        cx: &mut App,
        f: impl FnOnce(&mut MusicPlayer, &mut Context<MusicPlayer>) -> Option<T>,
    ) -> Option<T> {
        self.0.update(cx, f).ok().flatten()
    }
}

impl InputHandler for Typing {
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<UTF16Selection> {
        self.with(cx, |player, _| {
            let (text, selected) = player.field_text()?;
            Some(UTF16Selection {
                range: to_utf16(&text, &selected),
                reversed: false,
            })
        })
    }

    fn marked_text_range(&mut self, _: &mut Window, cx: &mut App) -> Option<Range<usize>> {
        self.with(cx, |player, _| {
            let (text, _) = player.field_text()?;
            Some(to_utf16(&text, player.keyboard.composing.as_ref()?))
        })
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<String> {
        self.with(cx, |player, _| {
            let (text, _) = player.field_text()?;
            let range = from_utf16(&text, range.start)..from_utf16(&text, range.end);
            *adjusted = Some(to_utf16(&text, &range));
            text.get(range).map(Into::into)
        })
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.with(cx, |player, cx| {
            let (text, selected) = player.field_text()?;
            let composing = player.keyboard.composing.take();
            let over = match range {
                // It doesn't know what's selected, so its backspace comes as
                // the character before that.
                Some(_) if new.is_empty() && !selected.is_empty() => selected,
                Some(range) => from_utf16(&text, range.start)..from_utf16(&text, range.end),
                None => composing.unwrap_or(selected),
            };
            let mut lines = new.split('\n');
            let first = lines.next().unwrap_or_default();
            if !(first.is_empty() && new.starts_with('\n')) {
                player.type_over(over, first, window, cx);
            }
            for line in lines {
                player.press_enter(window, cx);
                if !line.is_empty() {
                    let (_, selected) = player.field_text()?;
                    player.type_over(selected, line, window, cx);
                }
            }
            Some(())
        });
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        _: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.with(cx, |player, cx| {
            let (text, selected) = player.field_text()?;
            let composing = player.keyboard.composing.take();
            let over = range
                .map(|r| from_utf16(&text, r.start)..from_utf16(&text, r.end))
                .or(composing)
                .unwrap_or(selected);
            let typed = player.type_over(over, new, window, cx)?;
            player.keyboard.composing = (!typed.is_empty()).then_some(typed);
            Some(())
        });
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut App) {
        self.with(cx, |player, _| player.keyboard.composing.take());
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<Bounds<Pixels>> {
        None
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut App,
    ) -> Option<usize> {
        None
    }
}
