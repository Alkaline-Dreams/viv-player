//! The History page: what was played lately, the most, and not for long.

use gpui::{AnyElement, Context, div, prelude::*};

use crate::{
    app::{
        MusicPlayer,
        state::{HistoryList, NavView},
    },
    theme::{LINE_ALPHA, with_alpha},
    ui::{controls::pill, widgets::empty_placeholder},
};

impl MusicPlayer {
    pub(crate) fn render_history(&self, open: HistoryList, cx: &mut Context<Self>) -> AnyElement {
        if self.library_tracks.is_empty() {
            return self.render_empty_library(cx);
        }
        let compact = self.compact_layout();
        let tabs = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .map(|d| {
                if compact {
                    d.gap_1p5().px_3()
                } else {
                    d.gap_1().px_4()
                }
            })
            .py_2()
            .border_b_1()
            .border_color(with_alpha(0xffffff, LINE_ALPHA))
            .children(HistoryList::ALL.into_iter().enumerate().map(|(i, list)| {
                pill(("history-list", i), list.label(), list == open).on_click(
                    cx.listener(move |this, _, _, cx| this.navigate(NavView::History(list), cx)),
                )
            }));

        let songs = self.view_cache.history_songs();
        let list = if !songs.is_empty() {
            self.render_library_track_list(songs, false, false, None, cx)
        } else if !self.search_query.trim().is_empty() {
            self.no_matches("songs")
        } else if open == HistoryList::Forgotten {
            empty_placeholder(
                "No forgotten favorites",
                "Songs you love but haven't played in three months.",
            )
        } else {
            empty_placeholder(
                "Nothing played yet",
                "Songs show up here once you've heard half of them.",
            )
        };

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(tabs)
            .child(list)
            .into_any_element()
    }
}
