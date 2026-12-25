//! The dialog to pick a song's lyrics from what LRCLIB has.

use std::path::PathBuf;

use gpui::{
    AnyElement, Context, Div, ElementId, SharedString, Stateful, div, prelude::*, px, relative, rgb,
};

use crate::{
    app::MusicPlayer,
    format::format_time,
    lyrics::{
        self,
        online::{self, Match, Trouble},
    },
    settings::{LyricsLookup, palette},
    theme::{CORNER, MUTED, button_hover, scaled},
    ui::{
        controls::{close_btn, dialog_backdrop, dialog_card},
        dialogs::Dialog,
    },
};

/// The open dialog.
pub(crate) struct LyricsMatches {
    track_id: u64,
    path: PathBuf,
    /// The song's title, artist and length, to compare the matches with.
    song: SharedString,
    /// Where its own lyrics are from, if it has any.
    own: Option<String>,
    /// Those are synced, so only ones that know each word's time are better.
    words_only: bool,
    /// `None` while they're being looked up.
    found: Option<Result<Vec<Match>, Trouble>>,
    /// The full-screen player on a phone shows the ones that are picked.
    then_show: bool,
}

impl Trouble {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Trouble::Unnamed => "Needs a title and artist",
            Trouble::Unreachable => "Couldn't reach LRCLIB",
        }
    }
}

/// "3:20", or "3:20, 13s shorter" if it's not as long as the song.
fn length_label(found: &Match) -> String {
    let length = format_time(found.length);
    let secs = found.longer_by.abs().round();
    if found.fits {
        length
    } else if found.longer_by > 0. {
        format!("{length}, {secs}s longer")
    } else {
        format!("{length}, {secs}s shorter")
    }
}

/// One line of the list: a title with a note under it, and on the right the
/// length and whether it's in use.
fn choice(
    id: impl Into<ElementId>,
    title: String,
    note: String,
    length: Option<String>,
    state: &'static str,
) -> Stateful<Div> {
    let small = || div().text_sm().text_color(rgb(MUTED));
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_4()
        .px_2()
        .py_1p5()
        .rounded(px(CORNER))
        .cursor_pointer()
        .hover(|d| d.bg(button_hover()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().truncate().child(title))
                .child(small().truncate().child(note)),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .items_end()
                .children(length.map(|length| div().text_sm().child(length)))
                .child(
                    small()
                        .when(state == "In use", |d| d.text_color(rgb(palette().accent)))
                        .child(state),
                ),
        )
}

impl MusicPlayer {
    /// Look up the playing song and show what there is to pick from. With
    /// `then_show`, a phone turns to the lyrics once they're picked.
    pub(crate) fn open_lyrics_matches(&mut self, then_show: bool, cx: &mut Context<Self>) {
        let Some(track) = self.current_track() else {
            return;
        };
        let (track_id, path) = (track.id, track.path.clone());
        let mut song = track.title.to_string();
        if let Some(artist) = &track.artist {
            song.push_str(&format!(" · {artist}"));
        }
        if let Some(length) = self.duration {
            song.push_str(&format!(" · {}", format_time(length)));
        }
        self.context_menu = None;
        self.lyrics_sync_open = false;
        self.lyrics_matches = Some(LyricsMatches {
            track_id,
            path: path.clone(),
            song: song.into(),
            own: None,
            words_only: false,
            found: None,
            then_show,
        });
        cx.notify();
        let own = cx.background_executor().spawn({
            let path = path.clone();
            async move { lyrics::read_own(&path) }
        });
        let task = cx
            .background_executor()
            .spawn(async move { online::matches(&path) });
        cx.spawn(async move |this, cx| {
            let own = own.await;
            this.update(cx, |this, cx| {
                if let Some(open) = &mut this.lyrics_matches
                    && open.track_id == track_id
                {
                    open.words_only = own.as_ref().is_some_and(|own| own.lyrics.is_synced());
                    open.own = own.map(|own| own.describe());
                    cx.notify();
                }
            })
            .ok();
            let mut found = task.await;
            this.update(cx, |this, cx| {
                if let Some(open) = &mut this.lyrics_matches
                    && open.track_id == track_id
                    && open.found.is_none()
                {
                    if open.words_only
                        && let Ok(found) = &mut found
                    {
                        found.retain(|found| found.lyrics.has_words());
                    }
                    open.found = Some(found);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn close_lyrics_matches(&mut self, cx: &mut Context<Self>) {
        if self.dismiss(Dialog::LyricsMatches) {
            cx.notify();
        }
    }

    fn pick_lyrics_match(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(open) = &self.lyrics_matches else {
            return;
        };
        let (track_id, path, then_show) = (open.track_id, open.path.clone(), open.then_show);
        let picked = match &open.found {
            Some(Ok(found)) => found.get(ix).cloned(),
            _ => None,
        };
        self.dismiss(Dialog::LyricsMatches);
        if let Some(picked) = picked {
            self.use_found_lyrics(track_id, path, picked, true, cx);
            if then_show {
                self.full_view.lyrics_asked = Some(track_id);
                self.go_on_to_lyrics(cx);
            }
        }
        cx.notify();
    }

    fn pick_own_lyrics(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = &self.lyrics_matches {
            let (track_id, path) = (open.track_id, open.path.clone());
            self.dismiss(Dialog::LyricsMatches);
            self.use_own_lyrics(track_id, path, cx);
            cx.notify();
        }
    }

    pub(crate) fn render_lyrics_matches(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.lyrics_matches.as_ref()?;
        let muted = |text: SharedString| div().text_sm().text_color(rgb(MUTED)).child(text);
        let loaded = self
            .meta
            .as_ref()
            .filter(|_| {
                self.current_track()
                    .is_some_and(|track| track.id == open.track_id)
            })
            .and_then(|meta| meta.lyrics.as_ref());
        // The song's lyrics now, if they came from here.
        let current = loaded
            .filter(|loaded| loaded.is_online())
            .map(|loaded| &loaded.lyrics);

        let header = div()
            .flex()
            .items_start()
            .justify_between()
            .gap_4()
            .px_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Lyrics from LRCLIB"),
                    )
                    .child(muted(open.song.clone()).truncate()),
            )
            .child(
                close_btn("lyrics-matches-close", 30.)
                    .mr(px(scaled(-7.)))
                    .on_click(cx.listener(|this, _, _, cx| this.close_lyrics_matches(cx))),
            );

        let note = |text: &'static str| muted(text.into()).px_2().py_2().into_any_element();
        let list = match &open.found {
            None => note("Looking for lyrics…"),
            Some(Err(trouble)) => note(trouble.label()),
            Some(Ok(found)) if found.is_empty() => note(if open.words_only {
                "No word-synced lyrics found"
            } else {
                "No lyrics found"
            }),
            Some(Ok(found)) => div()
                .flex()
                .flex_col()
                .children(found.iter().enumerate().map(|(i, found)| {
                    let in_use = current == Some(&found.lyrics);
                    let from = match found.album.as_str() {
                        "" => found.artist.clone(),
                        album => format!("{} · {album}", found.artist),
                    };
                    let state = if found.lyrics.has_words() {
                        "Word-synced"
                    } else if found.lyrics.is_synced() {
                        "Synced"
                    } else {
                        "Not synced"
                    };
                    choice(
                        ("lyrics-match", i),
                        found.title.clone(),
                        from,
                        Some(length_label(found)),
                        if in_use { "In use" } else { state },
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_lyrics_match(i, cx)))
                }))
                .into_any_element(),
        };

        // Without any of these, there's nothing it would change.
        let kept = self.library_store.no_lyrics_lookup.contains(&open.path);
        let matters = open.own.is_some()
            || current.is_some()
            || kept
            || open.then_show
            || self.settings.lyrics_lookup != LyricsLookup::Off;
        let own = matters.then(|| {
            let (title, note) = match &open.own {
                Some(own) => ("The song's own lyrics", own.clone()),
                None => ("No lyrics", "Don't look for any for this song".into()),
            };
            let in_use = current.is_none() && (loaded.is_some() || kept);
            choice(
                "lyrics-own",
                title.into(),
                note,
                None,
                if in_use { "In use" } else { "" },
            )
            .on_click(cx.listener(|this, _, _, cx| this.pick_own_lyrics(cx)))
        });
        let card = dialog_card("lyrics-matches-card", |_, _| {}, cx)
            .w(px(scaled(560.)))
            .max_w(relative(0.94))
            .max_h(relative(0.9))
            .overflow_y_scroll()
            .px_3()
            .py_5()
            .gap_3()
            .child(header)
            .child(div().flex().flex_col().child(list).children(own));
        let backdrop = dialog_backdrop("lyrics-matches-backdrop", Self::close_lyrics_matches, cx);
        Some(self.place_dialog(Dialog::LyricsMatches, backdrop, card))
    }
}
