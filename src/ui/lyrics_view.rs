//! The Lyrics page.

use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, FontWeight, ObjectFit, Pixels, ScrollEvent,
    SharedString, Stateful, TextStyle, Window, canvas, div, point, prelude::*, px, relative,
};

use crate::{
    app::{MusicPlayer, ShownSong, lyrics::Lookup, state::NavView},
    lyrics::{
        LoadedLyrics, Lyrics, anim,
        sweep::{self, EdgeFade, Sweep},
    },
    tags::metadata::LARGE_COVER_PX,
    theme::{CORNER, TEXT, lerp, scaled, ui_scale, with_alpha},
    ui::{
        cover_shadow::{Spot, keep_shadow, stretched_shadow_at},
        decoded_images::{keep_large_art_at, large_art_at, prepare_large_art},
        icons::{Icon, icon_tinted},
        lyrics_wipe::WipedLine,
        topbar::TOPBAR_HEIGHT,
    },
};

/// How long the page can take to reach its final size after opening.
const SETTLING: Duration = Duration::from_millis(500);

/// How large an image of this size is in a square, all of it showing.
fn fit((width, height): (u32, u32), side: f32) -> (f32, f32) {
    let (width, height) = (width.max(1) as f32, height.max(1) as f32);
    let scale = side / width.max(height);
    ((width * scale).round(), (height * scale).round())
}

/// The song's cover at `side` pixels, or a music note if there is none.
pub(crate) fn cover_square(song: &ShownSong, side: f32) -> Div {
    stretched_cover(song, side, side)
}

/// Like [`cover_square`], but the image is the one for `drawn_side`, so that a
/// cover that changes its size doesn't need a new one each time.
pub(crate) fn stretched_cover(song: &ShownSong, side: f32, drawn_side: f32) -> Div {
    let square = div().size(px(side)).flex_none().rounded(px(CORNER));
    let just_opened = song.opened.is_some_and(|at| at.elapsed() < SETTLING);
    match song.cover.clone() {
        Some(cover) => {
            let (width, height) = fit(song.cover_size, side);
            let spot = Spot {
                left: 0.,
                top: 0.,
                width,
                height,
            };
            square.flex().items_center().justify_center().child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(width))
                    .h(px(height))
                    .child(stretched_shadow_at(&cover, spot, side, drawn_side))
                    .child(
                        large_art_at(cover, drawn_side, just_opened)
                            .size_full()
                            .object_fit(ObjectFit::Fill)
                            .rounded(px(CORNER)),
                    ),
            )
        }
        None => square
            .flex()
            .items_center()
            .justify_center()
            .bg(with_alpha(0x000000, 0.25))
            .child(icon_tinted(Icon::Music, side * 0.3, with_alpha(TEXT, 0.5))),
    }
}

/// Have all that [`stretched_cover`] draws ready for a cover at this size.
pub(super) fn keep_cover(
    song: &ShownSong,
    drawn_side: f32,
    window: &mut Window,
    cx: &mut Context<MusicPlayer>,
) {
    if let Some(cover) = &song.cover {
        let (width, height) = fit(song.cover_size, drawn_side);
        keep_shadow(cover, width.max(height), drawn_side);
        keep_large_art_at(cover, drawn_side, window, cx);
    }
}

/// A button that lets the moving background through, as tall as the others in
/// the bar above a page.
pub(crate) fn lyrics_button(id: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .h(px(scaled(36.)))
        .px_3()
        .rounded(px(CORNER))
        .cursor_pointer()
        .text_sm()
        .whitespace_nowrap()
        .bg(with_alpha(0x000000, 0.25))
        .hover(|s| s.bg(with_alpha(0x000000, 0.5)))
        .child(label)
}

/// Takes up the room of `text`, for `paint` to paint it over that.
fn painted_text(
    text: SharedString,
    paint: impl FnOnce(&SharedString, Bounds<Pixels>, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .relative()
        .w_full()
        .child(div().opacity(0.).child(text.clone()))
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, cx| paint(&text, bounds, window, cx),
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
}

/// How far from the edge of the lyrics a tap can be, past the width of the text.
const BESIDE_LYRIC: f32 = 48.;

/// How wide a lyric would be in one row.
fn text_width(text: &SharedString, size: f32, window: &Window) -> Pixels {
    let style = TextStyle {
        font_weight: FontWeight::BOLD,
        ..window.text_style()
    };
    let run = style.to_run(text.len());
    window
        .text_system()
        .shape_line(text.clone(), px(size), &[run], None)
        .width
}

/// A lyric whose rows fade near the edges of the view.
fn fading_text(text: SharedString, fade: EdgeFade) -> Div {
    painted_text(text, move |text, bounds, window, cx| {
        sweep::paint_faded(text, fade, bounds, window, cx);
    })
}

const LYRIC_ALPHA_UPCOMING: f32 = 0.40;

const LYRIC_ALPHA_SUNG: f32 = 0.24;

const LYRIC_ALPHA_UNSUNG: f32 = 0.55;

const LYRIC_ALPHA_HOVER: f32 = 0.70;

/// Height of the fade at the top and bottom, in text sizes: about two lines, so
/// that the last line fades most and its neighbor slightly.
const SYNCED_FADE: f32 = 4.;
const PLAIN_FADE: f32 = 3.;
/// Most of the view's height that each fade gets, to keep the middle clear.
const MAX_FADE: f32 = 0.3;

/// For songs without lyrics: how many times taller than wide the view has to be
/// for the names to go under the cover instead of beside it.
pub(crate) const STACK_NAMES_AT: f32 = 1.2;

/// Any less and the tails of letters like y and g are cut off.
pub(crate) const NAME_LINE_HEIGHT: f32 = 1.4;

/// Longest the previous song stays up while the next one loads.
const LONGEST_WAIT: Duration = Duration::from_millis(500);

impl MusicPlayer {
    /// Pick the song to show: the playing one once its lyrics and large cover
    /// are ready. If that takes long, its small cover for now.
    pub(crate) fn step_shown_song(&mut self, window: &mut Window, cx: &mut App) {
        let track = self.current.and_then(|ix| self.tracks.get(ix));
        let Some(track) = track.filter(|_| self.lyrics_on_screen()) else {
            self.shown_song = None;
            self.song_wait = None;
            return;
        };
        let meta = self.meta.as_ref();
        let has_lyrics = match (meta, &self.shown_song) {
            (Some(meta), _) => meta.lyrics.is_some(),
            (None, Some(shown)) => shown.has_lyrics,
            (None, None) => true,
        };
        // The page shows the lyrics alone.
        let cover_hidden = has_lyrics && !self.full_view.shown();
        let target_cover = meta.map(|m| m.large_art.as_ref().map(|c| c.id));
        if let Some(shown) = &mut self.shown_song
            && shown.track.id == track.id
            && shown.has_lyrics == has_lyrics
            && target_cover.is_some_and(|id| id == shown.cover.as_ref().map(|c| c.id))
        {
            // Already displaying this exact track & cover; skip re-pinning the
            // full 1000px GPUI asset so the smooth-scaled RenderImage can be
            // the sole resident copy. Its names may have been read or edited.
            shown.track = track.clone();
            self.song_wait = None;
            return;
        }
        // There's no previous song to leave up while this one's cover is
        // decoded, so it's decoded as it's drawn.
        let opened = self.shown_song.is_none().then(Instant::now);
        let ready = meta.filter(|meta| match &meta.large_art {
            Some(cover) if !cover_hidden && opened.is_none() => {
                prepare_large_art(cover, window, cx)
            }
            _ => true,
        });
        if ready.is_some() {
            self.song_wait = None;
        } else if self.song_wait.get_or_insert_with(Instant::now).elapsed() < LONGEST_WAIT {
            return;
        }
        let cover = match ready {
            Some(meta) => meta.large_art.clone(),
            None => track.thumb.clone(),
        };
        let song = ShownSong {
            opened,
            ..ShownSong::new(track.clone(), cover, has_lyrics)
        };
        let id = song.track.id;
        if let Some(old) = self.shown_song.replace(song)
            && old.track.id != id
        {
            self.cover_changed(old);
        }
    }

    /// The Lyrics page is open and shows the cover, because the song has no
    /// lyrics.
    pub(crate) fn page_shows_cover(&self) -> bool {
        self.nav == NavView::Lyrics
            && self.lyrics().is_none()
            && self.shown_song.as_ref().is_some_and(|s| !s.has_lyrics)
    }

    pub(crate) fn render_lyrics(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let wrap = |content: AnyElement| {
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(content)
                .into_any_element()
        };

        let unloaded = self.meta.is_none() && self.meta_loading.is_none();
        if self.current.is_none() || (!self.active && unloaded) {
            return wrap(
                div()
                    .relative()
                    .px_10()
                    .py_8()
                    .text_color(with_alpha(TEXT, 0.9))
                    .child("Nothing playing")
                    .into_any_element(),
            );
        }
        let Some(loaded) = self.meta.as_ref().and_then(|meta| meta.lyrics.as_ref()) else {
            return wrap(match &self.shown_song {
                Some(song) if !song.has_lyrics => div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .top(px((self.line_drift(0) * scaled(28.)).round()))
                    .opacity(self.leaving_opacity() * self.line_entering(0))
                    .child(self.render_now_playing(song, window))
                    .into_any_element(),
                // Only for a moment, so a message would just flash by.
                _ => div().into_any_element(),
            });
        };

        let content = div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(div().flex_1().min_h_0().child(self.render_lyric_lines(
                loaded,
                1.,
                (0., 0.),
                cx,
            )))
            .children(self.render_lyrics_sync_panel(cx))
            .into_any_element();

        wrap(content)
    }

    /// Where the lyrics are from and the buttons to change them, for the bar
    /// above the page. They're only there while the pointer moves.
    pub(crate) fn render_lyrics_actions(&self, cx: &mut Context<Self>) -> Div {
        let edit = |label: &'static str| {
            lyrics_button("lyrics-edit-open", label)
                .text_color(with_alpha(TEXT, 0.85))
                .on_click(cx.listener(|this, _, window, cx| this.open_lyrics_editor(window, cx)))
        };
        let opacity = if self.compact_layout() {
            1.
        } else {
            self.buttons_opacity()
        };
        let actions = div()
            .flex()
            .items_center()
            .gap_2()
            .opacity(opacity * self.page_opacity());
        let note = |text: String| {
            div()
                .min_w_0()
                .max_w(px(scaled(300.)))
                .mr_1()
                .truncate()
                .text_sm()
                .text_color(with_alpha(TEXT, 0.6))
                .child(text)
        };
        let loaded = self.meta.as_ref().and_then(|meta| meta.lyrics.as_ref());
        if self.current.is_none() || opacity == 0. {
            return actions;
        }
        match (loaded, &self.shown_song) {
            (Some(loaded), _) => {
                let edit = edit("Edit");
                // Their source, or how looking for synced ones went.
                let source = match self.current_lookup().filter(|_| !loaded.lyrics.is_synced()) {
                    None => loaded.describe(),
                    Some(Lookup::Looking) => "Looking for synced lyrics…".into(),
                    Some(Lookup::NotFound) => "No synced lyrics found".into(),
                    Some(Lookup::Failed(trouble)) => trouble.label().into(),
                };
                actions
                    .child(note(source))
                    .children(self.render_lyrics_sync_button(cx))
                    .when(loaded.is_online() || !loaded.lyrics.has_words(), |d| {
                        let label = if loaded.is_online() {
                            "Change"
                        } else {
                            "Find online"
                        };
                        d.child(
                            lyrics_button("lyrics-change", label)
                                .text_color(with_alpha(TEXT, 0.85))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_lyrics_matches(false, cx);
                                })),
                        )
                    })
                    .child(edit)
            }
            (None, Some(song)) if !song.has_lyrics => {
                let lookup = self.current_lookup();
                let news = lookup.map(|lookup| match lookup {
                    Lookup::Looking => "Looking for lyrics…",
                    Lookup::NotFound => "No lyrics found",
                    Lookup::Failed(trouble) => trouble.label(),
                });
                let find = (lookup != Some(Lookup::Looking)).then(|| {
                    lyrics_button("lyrics-find", "Find online")
                        .text_color(with_alpha(TEXT, 0.85))
                        .on_click(cx.listener(|this, _, _, cx| this.open_lyrics_matches(false, cx)))
                });
                actions
                    .children(news.map(|news| note(news.into())))
                    .children(find)
                    .child(edit("Create lyrics"))
            }
            _ => actions,
        }
    }
    /// The scrolling lyrics. Their text is `zoom` times the usual size. They fade
    /// out where something is in front of them, at the top and at the bottom.
    pub(crate) fn render_lyric_lines(
        &self,
        loaded: &LoadedLyrics,
        zoom: f32,
        (above, below): (f32, f32),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let anim = &self.lyrics_anim;
        // Lines fade out themselves near the top and bottom. A tinted overlay
        // would show as a band against the moving backdrop.
        let view = anim.scroll.bounds();
        let seen = Bounds::from_corners(
            view.origin + point(px(0.), px(above)),
            view.bottom_right() - point(px(0.), px(below)),
        );
        let edges = |height: f32| EdgeFade {
            view: seen,
            height: height.min(f32::from(seen.size.height) * MAX_FADE),
        };

        let leaving = self.leaving_opacity();
        // Each line comes in on its own. What's around it stays put, as the lines'
        // places say how far to scroll.
        let entering = |ix: usize, text_size: f32, line: Div| {
            let entering = self.line_entering(ix);
            if entering >= 1. {
                return line;
            }
            let drift = px((self.line_drift(ix) * text_size).round());
            line.top(drift).opacity(entering)
        };

        let list = div()
            .id("lyrics")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&anim.scroll)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                this.lyrics_anim.release_scroll();
                this.lyrics_smooth.on_scroll(ev.delta.precise());
                cx.notify();
            }))
            .flex()
            .flex_col()
            .map(|d| {
                if self.compact_layout() || self.sideways_phone() && self.full_view.open {
                    d.px_5()
                } else {
                    d.px_10()
                }
            });

        match &loaded.lyrics {
            Lyrics::Synced(lines) => {
                let view_h = view.size.height;
                let current = anim.current();
                let sweep = self.current_sweep();
                let lyric_size = (self.settings.lyrics_size.px() * ui_scale() * zoom).round();
                let edges = edges(lyric_size * SYNCED_FADE);

                list.opacity(if anim.placed() { leaving } else { 0. })
                    .pt(view_h * anim::ANCHOR)
                    .pb(view_h * (1. - anim::ANCHOR))
                    .children(lines.iter().enumerate().map(|(i, line)| {
                        let rest = if current.is_some_and(|c| i < c) {
                            LYRIC_ALPHA_SUNG
                        } else {
                            LYRIC_ALPHA_UPCOMING
                        };
                        let emphasis = anim.emphasis(i);
                        let progress = match current {
                            Some(c) if i < c => 1.,
                            Some(c) if i == c => sweep.as_ref().map_or(1., Sweep::progress),
                            _ => 0.,
                        };
                        let lit = lerp(rest, 1.0, emphasis);
                        let unlit = lerp(rest, LYRIC_ALPHA_UNSUNG, emphasis);
                        let base = if progress >= 1. { lit } else { unlit };
                        let time = line.time;
                        let text: SharedString = line.text.clone().into();
                        let entering = |text: Div| entering(i, lyric_size, text);

                        div()
                            .id(("lyric", i))
                            .w_full()
                            .py(px((lyric_size * 0.4).round()))
                            .text_size(px(lyric_size))
                            .line_height(relative(1.3))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(with_alpha(TEXT, base))
                            .cursor_pointer()
                            .when(emphasis < 0.5, |d| {
                                d.hover(|s| s.text_color(with_alpha(TEXT, LYRIC_ALPHA_HOVER)))
                            })
                            .map(|d| {
                                if line.text.is_empty() {
                                    let entering = self.line_entering(i);
                                    d.opacity(
                                        anim.line_opacity(i, edges.view, edges.height) * entering,
                                    )
                                    .child(icon_tinted(
                                        Icon::Music,
                                        lyric_size,
                                        with_alpha(TEXT, lerp(unlit, lit, progress)),
                                    ))
                                } else if emphasis > 0.
                                    && progress > 0.
                                    && let Some(sweep) = self.sweep_of(i)
                                {
                                    let unlit = with_alpha(TEXT, unlit);
                                    if current == Some(i) && self.wipe_floats() {
                                        let layer = self.wiped_line.clone();
                                        let colors = (unlit, with_alpha(TEXT, lit));
                                        return d.child(painted_text(
                                            line.text.clone().into(),
                                            move |text, bounds, window, _| {
                                                *layer.borrow_mut() = Some(WipedLine {
                                                    ix: i,
                                                    text: text.clone(),
                                                    style: window.text_style(),
                                                    bounds,
                                                    fade: edges,
                                                    emphasis,
                                                    colors,
                                                    swept: None,
                                                });
                                            },
                                        ));
                                    }
                                    let lit = (progress < 1.).then(|| with_alpha(TEXT, lit));
                                    d.child(entering(painted_text(
                                        line.text.clone().into(),
                                        move |text, bounds, window, cx| {
                                            let style = window.text_style();
                                            // It's another one under the pointer.
                                            let lit = lit.unwrap_or(style.color);
                                            sweep::paint_swept(
                                                text,
                                                &style,
                                                &sweep,
                                                emphasis,
                                                (unlit, lit),
                                                edges,
                                                bounds,
                                                window,
                                                cx,
                                            );
                                        },
                                    )))
                                } else {
                                    d.child(entering(fading_text(line.text.clone().into(), edges)))
                                }
                            })
                            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                                if !(this.full_view.open && this.sideways_phone()) {
                                    this.seek_to_lyric(time, cx);
                                    return;
                                }
                                cx.stop_propagation();
                                // What's to the right of the text isn't for it.
                                let start = this.lyrics_anim.scroll.bounds().left();
                                let width = text_width(&text, lyric_size, window);
                                let on_it = ev.position().x < start + width + px(BESIDE_LYRIC);
                                this.tap_sideways(ev.position(), on_it.then_some(time), cx);
                            }))
                    }))
            }
            Lyrics::Plain(lines) => {
                let plain_size = (self.settings.lyrics_size.plain_px() * ui_scale() * zoom).round();
                let edges = edges(plain_size * PLAIN_FADE);
                list.opacity(leaving)
                    .py(px(edges.height))
                    .children(lines.iter().enumerate().map(|(i, line)| {
                        div()
                            .id(("lyric", i))
                            .w_full()
                            .text_size(px(plain_size))
                            .line_height(relative(1.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(with_alpha(TEXT, 0.85))
                            .child(entering(
                                i,
                                plain_size,
                                fading_text(
                                    if line.is_empty() {
                                        " ".into()
                                    } else {
                                        line.clone().into()
                                    },
                                    edges,
                                ),
                            ))
                    }))
            }
        }
    }

    /// The cover with the song's title, artist and album to its right, or under
    /// it in a tall window. For songs without lyrics.
    fn render_now_playing(&self, song: &ShownSong, window: &Window) -> AnyElement {
        let track = &song.track;
        let view = self.lyrics_bg.view_size();
        let scale = ui_scale();
        let margin = (40. * scale).round();
        let gap = (36. * scale).round();

        let (view_w, view_h) = (
            f32::from(view.width),
            f32::from(view.height) - scaled(TOPBAR_HEIGHT),
        );
        let stacked = view_h > view_w * STACK_NAMES_AT;
        // Never drawn with more pixels than it has been loaded with.
        let max_side = LARGE_COVER_PX as f32 / window.scale_factor();

        // Beside the cover, the names get about half the width.
        let room_w = view_w - 2. * margin - if stacked { 0. } else { gap };
        let room_h = view_h - 2. * margin;
        // A cover as tall as the page would be overwhelming in a large window.
        let side = if stacked {
            room_w.min(room_h)
        } else {
            (room_w * 0.45).min(room_h * 0.7)
        }
        .min(max_side);
        // The names grow with the cover.
        let title_size = (side * 0.075).clamp(22. * scale, 44. * scale).round();
        let detail_size = (title_size * 0.6).max(16. * scale).round();
        let line_gap = (detail_size * 0.2).round();
        let (title_lines, detail_lines) = if stacked { (2, 1) } else { (4, 2) };
        // Under the cover, they need their height kept free.
        let names_h =
            2. * title_size * NAME_LINE_HEIGHT + 2. * (detail_size * NAME_LINE_HEIGHT + line_gap);
        let side = if stacked {
            side.min(room_h - gap - names_h)
        } else {
            side
        }
        .floor();
        if side <= 0. {
            return div().into_any_element();
        }
        let detail = |text: &Option<SharedString>, alpha: f32| {
            text.clone().map(|text| {
                div()
                    .line_clamp(detail_lines)
                    .text_size(px(detail_size))
                    .line_height(relative(NAME_LINE_HEIGHT))
                    .text_color(with_alpha(TEXT, alpha))
                    .child(text)
            })
        };
        let names = div()
            // The same for every song, so that the cover stays where it is.
            .map(|d| {
                if stacked {
                    d.w(px(room_w)).h(px(names_h))
                } else {
                    d.w(px((room_w - side).min(side)))
                }
            })
            .flex()
            .flex_col()
            .gap(px(line_gap))
            .when(stacked, gpui::Styled::text_center)
            .child(
                div()
                    .line_clamp(title_lines)
                    .text_size(px(title_size))
                    .line_height(relative(NAME_LINE_HEIGHT))
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(with_alpha(TEXT, 1.))
                    .child(track.title.clone()),
            )
            .children(detail(&track.artist, 0.9))
            .children(detail(&track.album, 0.7));

        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .when(stacked, gpui::Styled::flex_col)
            .items_center()
            .justify_center()
            .gap(px(gap))
            .child(cover_square(song, side))
            .child(names)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn covers_keep_their_shape() {
        assert_eq!(fit((1000, 1000), 480.), (480., 480.));
        assert_eq!(fit((1000, 500), 480.), (480., 240.));
        assert_eq!(fit((300, 400), 480.), (360., 480.));
    }
}
