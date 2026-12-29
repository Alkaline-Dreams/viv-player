//! Picking songs from the library to add to a playlist.

use std::{cell::RefCell, collections::HashSet, path::PathBuf, rc::Rc};

use gpui::{
    AnyElement, ClipboardItem, Context, Div, Keystroke, MouseButton, MouseDownEvent, ScrollEvent,
    SharedString, Stateful, div, point, prelude::*, px, relative, rgb, uniform_list,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ActiveInput, ScrollTarget, SliderKind},
    },
    format::format_count,
    library::{self, LibraryTrack, SongSort},
    settings::palette,
    theme::{DIM, MUTED, row_height, row_hover, scaled, thumb_size},
    ui::{
        controls::{checkbox, close_btn, dialog_backdrop, dialog_card, page_bar, search_box},
        dialogs::Dialog,
        text_edit::{EditOutcome, FieldLayout, TextEdit},
        widgets::{action_btn, empty_placeholder, thumbnail},
    },
};

/// On a phone it's a page rather than a window.
const FULL_PAGE: bool = cfg!(target_os = "android");

pub(crate) struct SongPicker {
    playlist: usize,
    name: SharedString,
    /// What the playlist has already.
    has: Rc<HashSet<PathBuf>>,
    /// In the order they were picked, which is how they're added.
    picked: Rc<Vec<PathBuf>>,
    pub(crate) search: TextEdit,
    pub(crate) search_layout: Rc<RefCell<FieldLayout>>,
    /// The songs that match the search. The library can change meanwhile, so
    /// they're looked up again when they're drawn.
    shown: Rc<[PathBuf]>,
}

/// The songs of the library that match `query`, in the order Songs has them.
fn matching(
    tracks: &[LibraryTrack],
    query: &str,
    sort: SongSort,
    ascending: bool,
) -> Rc<[PathBuf]> {
    let mut found: Vec<usize> = (0..tracks.len())
        .filter(|&ix| library::matches_query(&tracks[ix], query))
        .collect();
    library::sort_track_indices(tracks, &mut found, sort, ascending);
    found.iter().map(|&ix| tracks[ix].path.clone()).collect()
}

/// Pick a song, or leave it out again. One the playlist has stays as it is.
fn toggle_pick(picked: &mut Vec<PathBuf>, has: &HashSet<PathBuf>, song: PathBuf) {
    if has.contains(&song) {
        return;
    }
    match picked.iter().position(|path| *path == song) {
        Some(ix) => {
            picked.remove(ix);
        }
        None => picked.push(song),
    }
}

impl MusicPlayer {
    pub(crate) fn open_song_picker(&mut self, pl_ix: usize, cx: &mut Context<Self>) {
        self.context_menu = None;
        if let Some(ActiveInput::PlaylistName(ix)) = self.active_input {
            self.finish_playlist_rename(ix);
        }
        let Some(playlist) = self.library_store.playlists.get(pl_ix) else {
            return;
        };
        self.song_picker = Some(SongPicker {
            playlist: pl_ix,
            name: match playlist.name.as_str() {
                "" => "Untitled".into(),
                name => name.to_string().into(),
            },
            has: Rc::new(playlist.tracks.iter().cloned().collect()),
            picked: Rc::default(),
            search: TextEdit::new_empty(80),
            search_layout: Rc::default(),
            shown: Rc::from([]),
        });
        // On a phone the keyboard would cover half of the songs.
        self.active_input = (!FULL_PAGE).then_some(ActiveInput::PickerSearch);
        self.search_song_picker();
        cx.notify();
    }

    pub(crate) fn close_song_picker(&mut self, cx: &mut Context<Self>) {
        if self.dismiss(Dialog::SongPicker) {
            if self.active_input == Some(ActiveInput::PickerSearch) {
                self.active_input = None;
            }
            cx.notify();
        }
    }

    /// Escape or Back: first out of the search, then out of here.
    pub(crate) fn back_out_of_song_picker(&mut self, cx: &mut Context<Self>) {
        match &self.song_picker {
            Some(picker) if !picker.search.text().is_empty() => self.clear_picker_search(cx),
            _ => self.close_song_picker(cx),
        }
    }

    fn clear_picker_search(&mut self, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.song_picker {
            picker.search.clear();
            *picker.search_layout.borrow_mut() = Default::default();
            self.search_song_picker();
            cx.notify();
        }
    }

    /// Find the songs again, and show them from the top.
    fn search_song_picker(&mut self) {
        let (sort, ascending) = (self.settings.song_sort, self.settings.song_sort_asc);
        if let Some(picker) = &mut self.song_picker {
            picker.shown = matching(&self.library_tracks, picker.search.text(), sort, ascending);
            self.picker_smooth.handle.set_offset(point(px(0.), px(0.)));
            self.picker_smooth.sync();
        }
    }

    pub(crate) fn picker_key_down(&mut self, ks: &Keystroke, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.song_picker else {
            self.active_input = None;
            return;
        };
        let before = picker.search.text().to_string();
        match picker.search.handle_key(ks) {
            EditOutcome::Commit => self.active_input = None,
            EditOutcome::Cancel => {
                self.back_out_of_song_picker(cx);
                return;
            }
            EditOutcome::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            EditOutcome::Paste => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    picker.search.insert(text.trim());
                }
            }
            EditOutcome::Changed | EditOutcome::Moved | EditOutcome::Ignored => {}
        }
        if self
            .song_picker
            .as_ref()
            .is_some_and(|picker| picker.search.text() != before)
        {
            self.search_song_picker();
        }
        cx.notify();
    }

    fn picker_search_mouse_down(&mut self, ev: &MouseDownEvent, cx: &mut Context<Self>) {
        self.note_field_tap();
        let Some(picker) = &mut self.song_picker else {
            return;
        };
        self.active_input = Some(ActiveInput::PickerSearch);
        let at = picker
            .search_layout
            .borrow()
            .index_at(f32::from(ev.position.x));
        if let Some(i) = at {
            match ev.click_count {
                0 | 1 => {
                    picker.search.set_cursor(i, ev.modifiers.shift);
                    self.dragging = Some(SliderKind::PickerSelect);
                }
                2 => picker.search.select_word_at(i),
                _ => picker.search.select_all(),
            }
        }
        cx.notify();
    }

    pub(crate) fn picker_drag_select(&mut self, x: f32, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.song_picker {
            let at = picker.search_layout.borrow().index_at(x);
            if let Some(i) = at {
                picker.search.set_cursor(i, true);
                cx.notify();
            }
        }
    }

    fn pick_song(&mut self, song: PathBuf, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.song_picker {
            toggle_pick(Rc::make_mut(&mut picker.picked), &picker.has, song);
            cx.notify();
        }
    }

    fn add_picked_songs(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = &self.song_picker else {
            return;
        };
        let (playlist, picked) = (picker.playlist, picker.picked.clone());
        if picked.is_empty() {
            return;
        }
        self.close_song_picker(cx);
        for song in picked.iter() {
            self.add_path_to_playlist(playlist, song.clone(), cx);
        }
    }

    pub(crate) fn render_song_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let picker = self.song_picker.as_ref()?;
        let count = picker.picked.len();
        let add = action_btn(
            "picker-add",
            None,
            match count {
                0 => "Add".into(),
                _ if FULL_PAGE => format!("Add {count}"),
                _ => format!("Add {}", format_count(count, "song")),
            },
            true,
        )
        .when(count == 0, |b| b.opacity(0.45))
        .on_click(cx.listener(|this, _, _, cx| this.add_picked_songs(cx)));

        let search = search_box(
            "picker-search",
            &picker.search,
            picker.search_layout.clone(),
            self.active_input == Some(ActiveInput::PickerSearch),
            "Search library",
            rgb(DIM).into(),
        )
        .w_full()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.picker_search_mouse_down(ev, cx);
                cx.stop_propagation();
            }),
        )
        .when(!picker.search.text().is_empty(), |d| {
            d.child(close_btn("picker-search-clear", 22.).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.clear_picker_search(cx);
                    cx.stop_propagation();
                }),
            ))
        });
        let search = div()
            .flex_none()
            .map(|d| if FULL_PAGE { d.px_3() } else { d.px_5() })
            .py_2()
            .child(search);

        let list = if picker.shown.is_empty() {
            let query = picker.search.text().trim();
            empty_placeholder(
                if query.is_empty() {
                    "No songs in the library yet".to_string()
                } else {
                    format!("No songs match \u{201c}{query}\u{201d}")
                },
                "",
            )
        } else {
            self.render_songs_to_pick(picker, cx)
        };

        if FULL_PAGE {
            let bar = page_bar(
                "picker-back",
                "Add songs",
                Some(picker.name.clone()),
                Self::close_song_picker,
                cx,
            );
            let page = div()
                .id("song-picker-page")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.active_input = None;
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .child(bar.child(add))
                .child(search)
                .child(list);
            return Some(self.place_page(Dialog::SongPicker, page));
        }

        let title = div()
            .flex_none()
            .flex()
            .items_start()
            .justify_between()
            .gap_4()
            .px_5()
            .pt_5()
            .pb_1()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Add songs"),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .child(picker.name.clone()),
                    ),
            )
            .child(
                close_btn("picker-close", 30.)
                    .mr(px(scaled(-7.)))
                    .on_click(cx.listener(|this, _, _, cx| this.close_song_picker(cx))),
            );
        let footer = div()
            .flex_none()
            .flex()
            .justify_end()
            .px_5()
            .py_4()
            .child(add);
        let card = dialog_card("song-picker-card", |_, _| {}, cx)
            .w(px(scaled(600.)))
            .max_w(relative(0.94))
            .h(relative(0.85))
            .child(title)
            .child(search)
            .child(list)
            .child(footer);
        // A stray click shouldn't lose what was picked.
        let backdrop = dialog_backdrop(
            "song-picker-backdrop",
            |this, cx| {
                let picker = this.song_picker.as_ref();
                if picker.is_some_and(|picker| picker.picked.is_empty()) {
                    this.close_song_picker(cx);
                }
            },
            cx,
        );
        Some(self.place_dialog(Dialog::SongPicker, backdrop, card))
    }

    fn render_songs_to_pick(&self, picker: &SongPicker, cx: &mut Context<Self>) -> AnyElement {
        // The rows are made later on, when this may be closed and fading out.
        let (shown, picked, has) = (
            picker.shown.clone(),
            picker.picked.clone(),
            picker.has.clone(),
        );
        let list = uniform_list(
            "songs-to-pick",
            shown.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|ix| {
                        let path = &shown[ix];
                        let has = has.contains(path);
                        this.render_song_to_pick(ix, path, has, has || picked.contains(path), cx)
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.picker_scroll)
        .flex_1()
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
            this.picker_smooth.on_scroll(ev.delta.precise());
            cx.notify();
        }));
        self.with_scrollbar(list.into_any_element(), ScrollTarget::Picker, cx)
    }

    /// `has` is for one that's in the playlist already.
    fn render_song_to_pick(
        &self,
        ix: usize,
        path: &PathBuf,
        has: bool,
        ticked: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let row = div()
            .id(("song-to-pick", ix))
            .w_full()
            .h(px(row_height()))
            .flex()
            .items_center()
            .gap_3()
            .map(|d| if FULL_PAGE { d.px_4() } else { d.pl_5().pr_7() });
        // It was just removed from the library.
        let Some(&lib_ix) = self.library_by_path.get(path) else {
            return row;
        };
        let song = &self.library_tracks[lib_ix];
        let mut line = song.display_artist().to_string();
        if let Some(album) = &song.album {
            line.push_str(&format!(" · {album}"));
        }
        let pick = path.clone();
        row.child(checkbox(ticked, palette().accent))
            .child(thumbnail(song.thumb.clone(), thumb_size()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(song.title.clone()))
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .child(line),
                    ),
            )
            .map(|d| {
                if has {
                    d.opacity(0.4)
                } else {
                    d.cursor_pointer()
                        .hover(|s| s.bg(row_hover()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pick_song(pick.clone(), cx);
                        }))
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_are_added_in_the_order_they_are_picked() {
        let has = HashSet::from([PathBuf::from("had")]);
        let mut picked = Vec::new();
        for song in ["b", "had", "a", "c", "b"] {
            toggle_pick(&mut picked, &has, song.into());
        }
        // "b" was picked and left out again.
        assert_eq!(picked, [PathBuf::from("a"), PathBuf::from("c")]);
    }

    #[test]
    fn only_matching_songs_are_shown_in_order() {
        let tracks: Vec<LibraryTrack> = ["Beta", "Alpha", "Gamma", "Delta"]
            .into_iter()
            .map(|title| {
                let mut track = LibraryTrack::new(PathBuf::from(title));
                track.title = title.into();
                track
            })
            .collect();
        let titles = |query, ascending| -> Vec<String> {
            matching(&tracks, query, SongSort::Title, ascending)
                .iter()
                .map(|path| path.display().to_string())
                .collect()
        };
        assert_eq!(titles("", true), ["Alpha", "Beta", "Delta", "Gamma"]);
        assert_eq!(titles("ta", false), ["Delta", "Beta"]);
        assert!(titles("omega", true).is_empty());
    }
}
