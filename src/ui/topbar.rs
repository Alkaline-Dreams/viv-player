//! The bar above each view: history buttons, title, actions and search.

use gpui::{AnyElement, Context, MouseButton, MouseDownEvent, div, prelude::*, px, rems, rgb};

use crate::{
    app::{
        MusicPlayer,
        state::{ActiveInput, NavView},
    },
    settings::palette,
    theme::{CORNER, DIM, LINE_ALPHA, MUTED, TEXT, button_hover, scaled, with_alpha},
    ui::{
        icons::{Icon, icon},
        widgets::{TextTooltip, action_btn, icon_button, name_field},
    },
};

pub(crate) const TOPBAR_HEIGHT: f32 = 60.;

impl MusicPlayer {
    pub(crate) fn render_topbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        let search_focused = self.active_input == Some(ActiveInput::Search);
        let can_back = self.can_go_back();
        let can_fwd = self.can_go_forward();

        let hist_btn = |id: &'static str, glyph: Icon, enabled: bool, tip: &'static str| {
            div()
                .id(id)
                .size(px(scaled(34.)))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(CORNER))
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(button_hover()))
                        .tooltip(move |_, cx| cx.new(|_| TextTooltip(tip.into())).into())
                })
                .when(!enabled, |d| d.opacity(0.5))
                .child(icon(glyph, 20., if enabled { TEXT } else { DIM }))
        };

        let compact = self.compact_layout();
        let arrows = !compact || can_back && !self.nav.is_tab();
        let history_nav = div()
            // Level with the middle of the title's capitals.
            .relative()
            .top(px(1.))
            .flex()
            .items_center()
            .gap_1()
            .when(arrows, |d| {
                d.child(
                    hist_btn("nav-back", Icon::ChevronLeft, can_back, "Back (Alt+←)")
                        .when(can_back, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| this.go_back(cx)))
                        }),
                )
            })
            .when(!compact, |d| {
                d.child(
                    hist_btn(
                        "nav-forward",
                        Icon::ChevronRight,
                        can_fwd,
                        "Forward (Alt+→)",
                    )
                    .when(can_fwd, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.go_forward(cx)))
                    }),
                )
            });

        // Album, artist and playlist pages have their own big title below.
        let title: Option<(&str, Option<String>)> = match &self.nav {
            NavView::Songs | NavView::Favorites | NavView::History(_) => {
                let n = self.cached_visible_song_arc().len();
                let name = match self.nav {
                    NavView::Favorites => "Favorites",
                    NavView::History(_) => "History",
                    _ => "Songs",
                };
                Some((name, (n > 0).then(|| n.to_string())))
            }
            NavView::Albums => {
                let n = self.view_cache.visible_albums().len();
                Some(("Albums", (n > 0).then(|| n.to_string())))
            }
            NavView::Artists => {
                let n = self.view_cache.visible_artists().len();
                Some(("Artists", (n > 0).then(|| n.to_string())))
            }
            NavView::Queue => {
                let place = (!self.tracks.is_empty()).then(|| self.tracks.len().to_string());
                Some(("Queue", place))
            }
            NavView::Library => Some(("Library", None)),
            NavView::Stats => Some(("Stats", None)),
            NavView::Lyrics => Some(("Lyrics", None)),
            NavView::AlbumDetail(_) | NavView::ArtistDetail(_) | NavView::Playlist(_) => None,
        };
        let title_here = title.is_some() && self.nav != NavView::Lyrics;
        // On a phone it's here once that is scrolled out of view.
        let scrolled_title = self.scrolled_title();
        let scrolled = scrolled_title.as_ref().map_or(0., |(_, shown)| *shown);
        let left = div()
            .flex()
            .items_center()
            .gap_3()
            .min_w_0()
            .when(arrows, |d| d.child(history_nav))
            .when_some(title, |d, (title, meta)| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .opacity(self.page_opacity())
                        .child(
                            div()
                                .text_lg()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .truncate()
                                .child(title.to_string()),
                        )
                        .when_some(meta, |d, m| {
                            d.child(
                                div()
                                    .flex_none()
                                    // Smaller text, centered, sits too high:
                                    // stand it on the title's baseline.
                                    .relative()
                                    .top(rems(0.1))
                                    .text_sm()
                                    .text_color(rgb(MUTED))
                                    .child(m),
                            )
                        }),
                )
            })
            .when_some(scrolled_title, |d, (title, shown)| {
                d.child(
                    div()
                        .min_w_0()
                        .text_lg()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .truncate()
                        .opacity(shown)
                        .child(title),
                )
            });

        // In a small window the buttons and the search box have to share.
        let roomy = self.page_width() > scaled(800.);
        let tight = self.page_width() < scaled(620.);
        let has_buttons = matches!(
            self.nav,
            NavView::Songs | NavView::Favorites | NavView::History(_) | NavView::Queue
        );
        let placeholder = match &self.nav {
            _ if has_buttons && !roomy => "Search",
            NavView::Queue => "Search queue",
            NavView::Playlist(_) => "Search playlist",
            NavView::Favorites => "Search favorites",
            NavView::History(_) => "Search history",
            _ => "Search library",
        };

        let search_inner: AnyElement = if search_focused {
            name_field(
                &self.search_edit,
                self.search_layout.clone(),
                p.accent,
                scaled(32.),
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
                .text_color(if self.tints.page.is_some() {
                    // Shows on any cover's color.
                    with_alpha(TEXT, 0.7)
                } else {
                    rgb(DIM).into()
                })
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
            .when(compact, gpui::Styled::w_full)
            .when(!compact, |d| d.w(px(scaled(260.))).min_w(px(scaled(104.))))
            .h(px(scaled(36.)))
            .px_3()
            .flex()
            .items_center()
            .gap_2()
            .rounded(px(CORNER))
            .bg(with_alpha(0x000000, 0.22))
            .border_1()
            .border_color(if search_focused {
                rgb(p.accent).into()
            } else {
                with_alpha(0xffffff, 0.14)
            })
            .cursor_text()
            .when(!search_focused, |d| {
                d.tooltip(|_, cx| cx.new(|_| TextTooltip("Search (Ctrl+F)".into())).into())
            })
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
                if search_focused { TEXT } else { MUTED },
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
                        .size(px(scaled(20.)))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(CORNER))
                        .cursor_pointer()
                        .hover(|s| s.bg(button_hover()))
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
                        d.child(
                            action_btn("queue-clear", None, "Clear", false)
                                .on_click(cx.listener(|this, _, _, cx| this.clear_playlist(cx))),
                        )
                    })
            }
            // These play what the list shows, so they follow the search box.
            NavView::Songs | NavView::Favorites | NavView::History(_) => div()
                .flex()
                .items_center()
                .gap_2()
                .when(!self.cached_visible_song_arc().is_empty(), |d| {
                    d.child(
                        action_btn("songs-play", Some(Icon::Play), "Play", true).on_click(
                            cx.listener(|this, _, _, cx| this.play_visible_library(false, cx)),
                        ),
                    )
                    .child(
                        if tight {
                            icon_button("songs-shuffle", Icon::Shuffle, 36., 18., TEXT)
                                .tooltip(|_, cx| cx.new(|_| TextTooltip("Shuffle".into())).into())
                        } else {
                            action_btn("songs-shuffle", Some(Icon::Shuffle), "Shuffle", false)
                        }
                        .on_click(
                            cx.listener(|this, _, _, cx| this.play_visible_library(true, cx)),
                        ),
                    )
                }),
            NavView::Stats => div().child(self.render_period_dropdown(cx)),
            NavView::Lyrics => self.render_lyrics_actions(cx),
            _ => div().flex().items_center().gap_2(),
        };

        let show_search = !matches!(
            self.nav,
            NavView::Stats | NavView::Lyrics | NavView::Library
        );

        if compact {
            let search_open = show_search && (search_focused || !self.search_query.is_empty());
            let top_right = div()
                .flex_none()
                .flex()
                .items_center()
                .gap_1()
                .when(
                    matches!(self.nav, NavView::Queue | NavView::Stats | NavView::Lyrics),
                    |d| {
                        d.child(if self.nav == NavView::Lyrics {
                            right_actions.min_w_0()
                        } else {
                            right_actions.flex_none()
                        })
                    },
                )
                .when(show_search && !search_open, |d| {
                    d.child(
                        icon_button("compact-search-btn", Icon::Search, 36., 19., TEXT).on_click(
                            cx.listener(|this, _, window, cx| this.focus_search(window, cx)),
                        ),
                    )
                })
                .child(
                    icon_button("compact-settings-btn", Icon::Settings, 36., 19., TEXT)
                        .on_click(cx.listener(|this, _, _, cx| this.open_settings(cx))),
                );

            return div()
                .flex_none()
                .w_full()
                .flex()
                .flex_col()
                .border_b_1()
                .border_color(with_alpha(
                    0xffffff,
                    LINE_ALPHA * if title_here { 1. } else { scrolled },
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_3()
                        .h(px(scaled(52.)))
                        .child(div().flex_1().min_w_0().flex().items_center().child(left))
                        .child(top_right),
                )
                .when(search_open, |d| {
                    d.child(div().px_3().pb_2().w_full().child(search_box))
                });
        }

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .h(px(scaled(TOPBAR_HEIGHT)))
            // Pages with their own header, and the lyrics, carry on up here.
            .when(title_here, |d| {
                d.border_b_1()
                    .border_color(with_alpha(0xffffff, LINE_ALPHA))
            })
            // In a narrow window the search box shrinks before the title does.
            .child(
                div()
                    .flex_1()
                    .min_w(px(scaled(244.)))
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
                    // The name of a lyrics file gives way before its buttons do.
                    .child(if self.nav == NavView::Lyrics {
                        right_actions.min_w_0()
                    } else {
                        right_actions
                            .flex_none()
                            .opacity(self.page_buttons_opacity())
                    })
                    .when(show_search, |d| d.child(search_box)),
            )
    }
}
