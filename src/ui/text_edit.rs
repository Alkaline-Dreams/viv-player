//! A small single-line text editing model: a string with a cursor and a
//! selection, driven by keys and the mouse. [`FieldLayout`] holds what the
//! last drawn frame measured, to map clicks back to characters.

use gpui::{Keystroke, ShapedLine, px};

/// What a keystroke did, so the caller can react (save, close, clipboard).
#[derive(Debug, PartialEq, Eq)]
pub enum EditOutcome {
    /// The text changed.
    Changed,
    /// Only the cursor or selection moved.
    Moved,
    /// Enter: accept the text.
    Commit,
    /// Escape: throw the edit away.
    Cancel,
    /// Ctrl+C / Ctrl+X: put this on the clipboard (Ctrl+X also changed the text).
    Copy(String),
    /// Ctrl+V: the caller should read the clipboard and call [`TextEdit::insert`].
    Paste,
    /// Not an editing key.
    Ignored,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    text: String,
    /// Byte offset of the caret.
    cursor: usize,
    /// Byte offset of the other end of the selection (== cursor when none).
    anchor: usize,
    max_chars: usize,
}

impl TextEdit {
    /// Start editing `text` with all of it selected, so typing replaces it.
    pub fn new_selected(text: &str, max_chars: usize) -> Self {
        Self {
            text: text.to_string(),
            cursor: text.len(),
            anchor: 0,
            max_chars,
        }
    }

    pub fn new_empty(max_chars: usize) -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            anchor: 0,
            max_chars,
        }
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.anchor = 0;
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    fn selection(&self) -> (usize, usize) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
    }

    pub fn has_selection(&self) -> bool {
        self.cursor != self.anchor
    }

    /// Byte offset of the caret.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The selected byte range (empty when nothing is selected).
    pub fn selection_range(&self) -> std::ops::Range<usize> {
        let (lo, hi) = self.selection();
        lo..hi
    }

    /// The text split for drawing: before the selection, the selection, and
    /// after it, plus whether the caret sits at the selection's start.
    #[cfg(test)]
    pub fn segments(&self) -> (&str, &str, &str, bool) {
        let (lo, hi) = self.selection();
        (
            &self.text[..lo],
            &self.text[lo..hi],
            &self.text[hi..],
            self.cursor == lo && self.has_selection(),
        )
    }

    /// Snap a byte offset to the nearest character boundary at or before it.
    fn boundary(&self, i: usize) -> usize {
        let mut i = i.min(self.text.len());
        while !self.text.is_char_boundary(i) {
            i -= 1;
        }
        i
    }

    /// Put the caret at byte offset `i` (from a mouse click); with `extend`
    /// the selection stretches to it instead (shift-click, dragging).
    pub fn set_cursor(&mut self, i: usize, extend: bool) {
        self.cursor = self.boundary(i);
        if !extend {
            self.anchor = self.cursor;
        }
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
    }

    /// Select the word around byte offset `i` (double-click).
    pub fn select_word_at(&mut self, i: usize) {
        let i = self.boundary(i);
        let is_word = |c: char| !c.is_whitespace();
        let mut lo = i;
        while lo > 0 && self.text[..lo].ends_with(is_word) {
            lo = self.prev_char(lo);
        }
        let mut hi = i;
        while hi < self.text.len() && self.text[hi..].starts_with(is_word) {
            hi = self.next_char(hi);
        }
        self.anchor = lo;
        self.cursor = hi;
    }

    fn delete_selection(&mut self) -> bool {
        let (lo, hi) = self.selection();
        if lo == hi {
            return false;
        }
        self.text.replace_range(lo..hi, "");
        self.cursor = lo;
        self.anchor = lo;
        true
    }

    /// Type or paste text over the selection. Control characters (newlines,
    /// tabs) are dropped and the length limit is kept. Returns true if
    /// anything changed.
    pub fn insert(&mut self, s: &str) -> bool {
        let mut changed = self.delete_selection();
        let room = self.max_chars.saturating_sub(self.text.chars().count());
        let clean: String = s.chars().filter(|c| !c.is_control()).take(room).collect();
        if !clean.is_empty() {
            self.text.insert_str(self.cursor, &clean);
            self.cursor += clean.len();
            self.anchor = self.cursor;
            changed = true;
        }
        changed
    }

    fn prev_char(&self, i: usize) -> usize {
        self.text[..i]
            .char_indices()
            .next_back()
            .map_or(0, |(j, _)| j)
    }

    fn next_char(&self, i: usize) -> usize {
        self.text[i..]
            .chars()
            .next()
            .map_or(i, |c| i + c.len_utf8())
    }

    /// Start of the word before `i` (skipping spaces first).
    fn prev_word(&self, i: usize) -> usize {
        let mut j = i;
        while j > 0 && self.text[..j].ends_with(char::is_whitespace) {
            j = self.prev_char(j);
        }
        while j > 0 && !self.text[..j].ends_with(char::is_whitespace) {
            j = self.prev_char(j);
        }
        j
    }

    /// End of the word after `i` (skipping spaces first).
    fn next_word(&self, i: usize) -> usize {
        let mut j = i;
        while j < self.text.len() && self.text[j..].starts_with(char::is_whitespace) {
            j = self.next_char(j);
        }
        while j < self.text.len() && !self.text[j..].starts_with(char::is_whitespace) {
            j = self.next_char(j);
        }
        j
    }

    fn move_to(&mut self, to: usize, extend: bool) -> EditOutcome {
        self.cursor = to;
        if !extend {
            self.anchor = to;
        }
        EditOutcome::Moved
    }

    pub fn handle_key(&mut self, ks: &Keystroke) -> EditOutcome {
        let m = &ks.modifiers;
        let ctrl = m.control || m.platform;
        let shift = m.shift;
        match ks.key.as_str() {
            "enter" => return EditOutcome::Commit,
            "escape" => return EditOutcome::Cancel,
            "left" => {
                let to = if ctrl {
                    self.prev_word(self.cursor)
                } else if self.has_selection() && !shift {
                    self.selection().0
                } else {
                    self.prev_char(self.cursor)
                };
                return self.move_to(to, shift);
            }
            "right" => {
                let to = if ctrl {
                    self.next_word(self.cursor)
                } else if self.has_selection() && !shift {
                    self.selection().1
                } else {
                    self.next_char(self.cursor)
                };
                return self.move_to(to, shift);
            }
            "home" | "up" => return self.move_to(0, shift),
            "end" | "down" => return self.move_to(self.text.len(), shift),
            "backspace" => {
                if !self.delete_selection() {
                    let from = if ctrl {
                        self.prev_word(self.cursor)
                    } else {
                        self.prev_char(self.cursor)
                    };
                    if from == self.cursor {
                        return EditOutcome::Moved;
                    }
                    self.text.replace_range(from..self.cursor, "");
                    self.cursor = from;
                    self.anchor = from;
                }
                return EditOutcome::Changed;
            }
            "delete" => {
                if !self.delete_selection() {
                    let to = if ctrl {
                        self.next_word(self.cursor)
                    } else {
                        self.next_char(self.cursor)
                    };
                    if to == self.cursor {
                        return EditOutcome::Moved;
                    }
                    self.text.replace_range(self.cursor..to, "");
                }
                return EditOutcome::Changed;
            }
            _ => {}
        }
        if ctrl && !m.alt {
            return match ks.key.to_ascii_lowercase().as_str() {
                "a" => {
                    self.anchor = 0;
                    self.cursor = self.text.len();
                    EditOutcome::Moved
                }
                "c" if self.has_selection() => {
                    let (lo, hi) = self.selection();
                    EditOutcome::Copy(self.text[lo..hi].to_string())
                }
                "x" if self.has_selection() => {
                    let (lo, hi) = self.selection();
                    let cut = self.text[lo..hi].to_string();
                    self.delete_selection();
                    EditOutcome::Copy(cut)
                }
                "v" => EditOutcome::Paste,
                _ => EditOutcome::Ignored,
            };
        }
        if m.alt {
            return EditOutcome::Ignored;
        }
        let typed = match ks.key_char.as_deref() {
            Some(s) => Some(s),
            None if ks.key == "space" => Some(" "),
            None if ks.key.chars().count() == 1 => Some(ks.key.as_str()),
            None => None,
        };
        match typed {
            Some(s) if self.insert(s) => EditOutcome::Changed,
            Some(_) => EditOutcome::Moved,
            None => EditOutcome::Ignored,
        }
    }
}

/// Where a drawn text field put its text last frame: enough to turn a
/// pointer x back into a character, and to keep the caret scrolled into
/// view when the text is wider than the field.
#[derive(Default)]
pub struct FieldLayout {
    /// Window x of the field's left edge.
    pub origin_x: f32,
    /// How far the text is scrolled left, in pixels.
    pub scroll: f32,
    /// Window y of the field's top and bottom edges.
    pub top: f32,
    pub bottom: f32,
    pub line: Option<ShapedLine>,
}

impl FieldLayout {
    /// Byte offset of the character boundary nearest window x-coordinate `x`.
    pub fn index_at(&self, x: f32) -> Option<usize> {
        let line = self.line.as_ref()?;
        Some(line.closest_index_for_x(px(x - self.origin_x + self.scroll)))
    }
}

/// New horizontal scroll for a field `width` wide showing text `text_w`
/// wide, so a caret at `caret_x` (in text coordinates) stays visible.
pub fn scroll_to_caret(scroll: f32, caret_x: f32, text_w: f32, width: f32) -> f32 {
    const MARGIN: f32 = 3.;
    let mut s = scroll;
    if caret_x - s > width - MARGIN {
        s = caret_x - width + MARGIN;
    }
    if caret_x - s < 0. {
        s = caret_x;
    }
    s.clamp(0., (text_w + MARGIN - width).max(0.))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(s: &'static str) -> Keystroke {
        Keystroke::parse(s).unwrap_or_else(|_| panic!("bad keystroke {s}"))
    }

    fn typed(ch: &str) -> Keystroke {
        Keystroke {
            key: ch.to_string(),
            key_char: Some(ch.to_string()),
            modifiers: Default::default(),
        }
    }

    fn type_str(e: &mut TextEdit, s: &str) {
        for c in s.chars() {
            let c = c.to_string();
            if c == " " {
                let mut k = key("space");
                k.key_char = Some(" ".into());
                e.handle_key(&k);
            } else {
                e.handle_key(&typed(&c));
            }
        }
    }

    #[test]
    fn typing_replaces_the_initial_selection() {
        let mut e = TextEdit::new_selected("Playlist 1", 80);
        type_str(&mut e, "Road trip");
        assert_eq!(e.text(), "Road trip");
        assert!(!e.has_selection());
    }

    #[test]
    fn single_letter_shortcut_keys_type_normally() {
        let mut e = TextEdit::new_selected("", 80);
        type_str(&mut e, "smurf liq");
        assert_eq!(e.text(), "smurf liq");
    }

    #[test]
    fn cursor_moves_and_edits_in_the_middle() {
        let mut e = TextEdit::new_selected("Chill", 80);
        e.handle_key(&key("end"));
        e.handle_key(&key("left"));
        e.handle_key(&key("left"));
        type_str(&mut e, "XY");
        assert_eq!(e.text(), "ChiXYll");
        e.handle_key(&key("backspace"));
        e.handle_key(&key("delete"));
        assert_eq!(e.text(), "ChiXl");
        e.handle_key(&key("home"));
        type_str(&mut e, "> ");
        assert_eq!(e.text(), "> ChiXl");
    }

    #[test]
    fn word_jumps_and_word_delete() {
        let mut e = TextEdit::new_selected("late night drive", 80);
        e.handle_key(&key("end"));
        e.handle_key(&key("ctrl-backspace"));
        assert_eq!(e.text(), "late night ");
        e.handle_key(&key("ctrl-left"));
        e.handle_key(&key("ctrl-left"));
        assert_eq!(e.segments().0, "");
        e.handle_key(&key("ctrl-right"));
        type_str(&mut e, "!");
        assert_eq!(e.text(), "late! night ");
    }

    #[test]
    fn shift_selects_and_typing_replaces_selection() {
        let mut e = TextEdit::new_selected("abcdef", 80);
        e.handle_key(&key("home"));
        e.handle_key(&key("shift-right"));
        e.handle_key(&key("shift-right"));
        assert_eq!(e.segments(), ("", "ab", "cdef", false));
        type_str(&mut e, "Z");
        assert_eq!(e.text(), "Zcdef");
        e.handle_key(&key("ctrl-a"));
        assert_eq!(
            e.handle_key(&key("ctrl-c")),
            EditOutcome::Copy("Zcdef".into())
        );
        assert_eq!(
            e.handle_key(&key("ctrl-x")),
            EditOutcome::Copy("Zcdef".into())
        );
        assert_eq!(e.text(), "");
    }

    #[test]
    fn unicode_is_edited_by_whole_characters() {
        let mut e = TextEdit::new_selected("café ☕", 80);
        e.handle_key(&key("end"));
        e.handle_key(&key("backspace"));
        e.handle_key(&key("backspace"));
        e.handle_key(&key("backspace"));
        assert_eq!(e.text(), "caf");
        e.handle_key(&key("left"));
        e.handle_key(&key("shift-right"));
        assert_eq!(e.segments().1, "f");
    }

    #[test]
    fn insert_respects_limit_and_drops_control_chars() {
        let mut e = TextEdit::new_selected("", 5);
        assert!(e.insert("ab\ncd\tefgh"));
        assert_eq!(e.text(), "abcde");
        assert!(!e.insert("z"));
    }

    #[test]
    fn scroll_keeps_caret_in_view() {
        // Fits: never scrolls.
        assert_eq!(scroll_to_caret(0., 50., 80., 100.), 0.);
        // Caret past the right edge: scroll just enough.
        assert_eq!(scroll_to_caret(0., 150., 200., 100.), 53.);
        // Caret moved back left of the view: follow it.
        assert_eq!(scroll_to_caret(53., 20., 200., 100.), 20.);
        // Text got shorter: no empty space past its end.
        assert_eq!(scroll_to_caret(120., 90., 90., 100.), 0.);
    }

    #[test]
    fn mouse_placement_selection_and_word_select() {
        let mut e = TextEdit::new_selected("lofi beats ☕", 80);
        e.set_cursor(2, false);
        assert_eq!(e.segments(), ("lo", "", "fi beats ☕", false));
        // Shift-click / drag extends from the anchor.
        e.set_cursor(7, true);
        assert_eq!(e.segments().1, "fi be");
        // Mid-character offsets snap back to the character's start.
        e.set_cursor(12, false);
        assert_eq!(e.cursor(), 11);
        e.select_word_at(7);
        assert_eq!(e.segments().1, "beats");
        e.select_word_at(4);
        assert_eq!(e.segments().1, "lofi");
        e.select_all();
        assert_eq!(e.selection_range(), 0..e.text().len());
    }

    #[test]
    fn enter_and_escape_report_commit_and_cancel() {
        let mut e = TextEdit::new_selected("x", 80);
        assert_eq!(e.handle_key(&key("enter")), EditOutcome::Commit);
        assert_eq!(e.handle_key(&key("escape")), EditOutcome::Cancel);
        assert_eq!(e.handle_key(&key("ctrl-v")), EditOutcome::Paste);
    }
}
