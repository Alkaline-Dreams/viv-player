//! The Queue view.

use std::rc::Rc;

use gpui::{AnyElement, Context, DragMoveEvent, ScrollEvent, prelude::*, uniform_list};

use crate::{
    app::{
        MusicPlayer,
        selection::RowKey,
        state::{ContextTarget, ScrollTarget},
    },
    library::{UNKNOWN_ALBUM, UNKNOWN_ARTIST},
    ui::{
        song_row::{Credit, SongRow},
        songs::number_width,
        widgets::{DraggedTrack, empty_placeholder},
    },
};

impl MusicPlayer {
    pub(crate) fn render_queue(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.tracks.is_empty() {
            return empty_placeholder(
                "The queue is empty",
                if cfg!(target_os = "android") {
                    "Play something."
                } else {
                    "Play something, or drop audio files here."
                },
            );
        }

        let can_reorder = self.search_query.trim().is_empty();
        // Avoid allocating a `(0..tracks.len())` Vec every frame when unfiltered.
        let visible_indices: Option<Vec<usize>> =
            (!can_reorder).then(|| self.visible_queue_indices());
        let row_count = visible_indices.as_ref().map_or(self.tracks.len(), Vec::len);

        if row_count == 0 {
            return self.no_matches("songs in the queue");
        }

        let num_width = number_width(self.tracks.len());
        let anim_t = self.anim_origin.elapsed().as_secs_f32();
        let selected_count = self.selected_count();

        let show_album = !self.compact_layout() && self.table_overhang() == 0.;
        let list = uniform_list(
            "playlist",
            row_count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|vis_ix| {
                        let ix = visible_indices.as_ref().map_or(vis_ix, |v| v[vis_ix]);
                        let track = &this.tracks[ix];
                        let is_current = this.current == Some(ix);
                        let in_library = this.library_by_path.get(&track.path);
                        let in_library = in_library.map(|&ix| &this.library_tracks[ix]);
                        let artist = Credit {
                            label: match &track.artist {
                                Some(artist) => artist.clone(),
                                None if track.tags_loaded => UNKNOWN_ARTIST.into(),
                                None => "".into(),
                            },
                            known: track.artist.is_some(),
                            page: in_library.and_then(|t| Credit::artist_of(t).page),
                        };
                        let album = Credit {
                            label: track.album.clone().unwrap_or_else(|| UNKNOWN_ALBUM.into()),
                            known: track.album.is_some(),
                            page: in_library.and_then(|t| Credit::album_of(t).page),
                        };
                        let note = (track.by_hand && !is_current).then(|| match ix {
                            0 | 1 => "Up next".to_string(),
                            n => format!("Up next, {n}"),
                        });
                        let row = SongRow {
                            ix,
                            key: RowKey::Queued(track.id),
                            path: track.path.clone(),
                            number: (ix + 1).to_string().into(),
                            number_width: num_width,
                            title: track.title.clone(),
                            artist,
                            album: show_album.then_some(album),
                            note,
                            note_last: false,
                            duration: track.duration,
                            thumb: track.thumb.clone(),
                            is_current,
                            menu: ContextTarget::Queue(track.id),
                            reorder_in: can_reorder.then_some(this.tracks.len()),
                            selected_count,
                            anim_t,
                            play: Rc::new(move |this, cx| this.play_index(ix, cx)),
                        };
                        this.render_song_row(row, cx)
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.playlist_scroll)
        .flex_1()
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
                this.update_drop_gap();
            }),
        )
        .on_drop(cx.listener(move |this, dragged: &DraggedTrack, _, cx| {
            if can_reorder
                && dragged.reorderable
                && let Some(gap) = this.drag.take().and_then(|d| d.gap)
            {
                this.move_tracks(&this.dragged_rows(dragged), gap, cx);
            } else {
                this.drag = None;
            }
            cx.notify();
        }))
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
            this.close_context_menu(cx);
            this.playlist_smooth.on_scroll(ev.delta.precise());
            cx.notify();
        }));
        self.with_scrollbar(list.into_any_element(), ScrollTarget::Queue, cx)
    }
}
