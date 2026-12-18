//! The bar above each view: history buttons, title, actions and search.

use std::path::PathBuf;

use gpui::{AnyElement, Context, Hsla, MouseButton, MouseDownEvent, div, prelude::*, px, rgb};

use crate::{
    app::{
        MusicPlayer,
        state::{ActiveInput, NavView},
    },
    settings::palette,
    theme::{BG, BUTTON, BUTTON_HOVER, DIM, MUTED, PANEL, TEXT, TRACK_BG, scaled, with_alpha},
    ui::{
        icons::{Icon, icon},
        widgets::{TextTooltip, action_btn, name_field},
    },
};

impl MusicPlayer {
    pub(crate) fn render_topbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let search_focused = self.active_input == Some(ActiveInput::Search);
        let can_back = self.can_go_back();
        let can_fwd = self.can_go_forward();

        let hist_btn = |id: &'static str, glyph: Icon, enabled: bool, tip: &'static str| {
            div()
                .id(id)
                .size(px(34.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_lg()
                .bg(rgb(BG))
                .border_1()
                .border_color(with_alpha(TRACK_BG, 0.7))
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(rgb(BUTTON)))
                        .tooltip(move |_, cx| cx.new(|_| TextTooltip(tip.into())).into())
                })
                .when(!enabled, |d| d.opacity(0.38))
                .child(icon(glyph, 16., if enabled { TEXT } else { DIM }))
        };

        let history_nav = div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                hist_btn("nav-back", Icon::ChevronLeft, can_back, "Back (Alt+←)")
                    .when(can_back, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.go_back(cx)))
                    }),
            )
            .child(
                hist_btn(
                    "nav-forward",
                    Icon::ChevronRight,
                    can_fwd,
                    "Forward (Alt+→)",
                )
                .when(can_fwd, |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.go_forward(cx)))
                }),
            );

        // Views that already render their own big Hero banner below don't repeat
        // the title & count up in the topbar.
        let title_badge: Option<(&str, Option<String>)> = match &self.nav {
            NavView::Songs => {
                let n = self.cached_visible_song_indices().len();
                Some(("Songs", (n > 0).then(|| format!("{n}"))))
            }
            NavView::Albums => {
                let n = self.view_cache.visible_albums().len();
                Some(("Albums", (n > 0).then(|| format!("{n}"))))
            }
            NavView::Artists => {
                let n = self.view_cache.visible_artists().len();
                Some(("Artists", (n > 0).then(|| format!("{n}"))))
            }
            NavView::Favorites => {
                let n = self.cached_visible_song_indices().len();
                Some(("Favorites", (n > 0).then(|| format!("{n}"))))
            }
            NavView::Queue => {
                let meta = match (self.current, self.tracks.len()) {
                    (Some(c), n) if n > 0 => Some(format!("{} / {n}", c + 1)),
                    (_, n) if n > 0 => Some(format!("{n}")),
                    _ => None,
                };
                Some(("Queue", meta))
            }
            NavView::Lyrics => Some(("Lyrics", None)),
            NavView::AlbumDetail(_) | NavView::ArtistDetail(_) | NavView::Playlist(_) => None,
        };

        let left = div()
            .flex()
            .items_center()
            .gap_3()
            .min_w_0()
            .child(history_nav)
            .when_some(title_badge, |d, (title, meta)| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(
                            div()
                                .text_base()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .truncate()
                                .child(title.to_string()),
                        )
                        .when_some(meta, |d, m| {
                            d.child(
                                div()
                                    .flex_none()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(rgb(BG))
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .child(m),
                            )
                        }),
                )
            });

        let placeholder = match &self.nav {
            NavView::Queue => "Filter queue… (Ctrl+F)",
            NavView::Playlist(_) => "Filter playlist… (Ctrl+F)",
            NavView::Favorites => "Filter favorites… (Ctrl+F)",
            _ => "Search library… (Ctrl+F)",
        };

        let search_inner: AnyElement = if search_focused {
            name_field(
                &self.search_edit,
                self.search_layout.clone(),
                p.accent,
                36.,
                true,
            )
            .text_sm()
            .text_color(rgb(TEXT))
            .into_any_element()
        } else if self.search_query.is_empty() {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .text_color(rgb(DIM))
                .child(placeholder)
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_sm()
                .text_color(rgb(TEXT))
                .child(self.search_query.clone())
                .into_any_element()
        };

        let search_box = div()
            .id("search-box")
            .w(px(320.))
            .min_w(px(120.))
            .h(px(40.))
            .px_3()
            .flex()
            .items_center()
            .gap_2()
            .rounded_lg()
            .bg(rgb(BG))
            .border_1()
            .border_color(Hsla::from(rgb(if search_focused {
                p.accent
            } else {
                TRACK_BG
            })))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.search_mouse_down(ev, window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(icon(
                Icon::Search,
                17.,
                if search_focused { p.accent } else { MUTED },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .child(search_inner),
            )
            .when(!self.search_query.is_empty(), |d| {
                d.child(
                    div()
                        .id("clear-search")
                        .size(px(20.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(BUTTON_HOVER)))
                        .child(icon(Icon::Close, 12., MUTED))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.clear_search(cx);
                                cx.stop_propagation();
                            }),
                        ),
                )
            });

        let right_actions = match &self.nav {
            NavView::Queue => {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(!self.tracks.is_empty(), |d| {
                        d.when(self.current.is_some(), |d| {
                            d.child(
                                action_btn("queue-jump-cur", Icon::Play, "Now playing", false)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.scroll_queue_to_current();
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            action_btn("queue-save-pl", Icon::Plus, "Save as playlist", false)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let paths: Vec<PathBuf> =
                                        this.tracks.iter().map(|t| t.path.clone()).collect();
                                    this.create_playlist(Some(paths), cx);
                                })),
                        )
                        .child(
                            action_btn("queue-clear", Icon::Trash, "Clear", false)
                                .on_click(cx.listener(|this, _, _, cx| this.clear_playlist(cx))),
                        )
                    })
            }
            // These play what the list shows, so they follow the search box.
            NavView::Songs | NavView::Favorites => div().flex().items_center().gap_2().when(
                !self.cached_visible_song_indices().is_empty(),
                |d| {
                    d.child(action_btn("songs-play", Icon::Play, "Play", true).on_click(
                        cx.listener(|this, _, _, cx| this.play_visible_library(false, cx)),
                    ))
                    .child(
                        action_btn("songs-shuffle", Icon::Shuffle, "Shuffle", false).on_click(
                            cx.listener(|this, _, _, cx| this.play_visible_library(true, cx)),
                        ),
                    )
                },
            ),
            _ => div().flex().items_center().gap_2(),
        };

        let show_search = self.nav != NavView::Lyrics;

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .h(px(60.))
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            // In a narrow window the search box shrinks before the title does.
            .child(
                div()
                    .flex_1()
                    .min_w(px(scaled(220.)))
                    .flex()
                    .items_center()
                    .child(left),
            )
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(right_actions.flex_none())
                    .when(show_search, |d| d.child(search_box)),
            )
    }
}
