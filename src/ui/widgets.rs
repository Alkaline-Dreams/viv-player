//! Small building blocks shared by the views.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};

use gpui::{
    AnyElement, Bounds, ContentMask, Context, DispatchPhase, Div, HitboxBehavior, Hsla,
    MouseButton, MouseDownEvent, ObjectFit, Pixels, Point, ShapedLine, SharedString, Stateful,
    TextAlign, TouchDragEvent, TouchPhase, Window, canvas, div, fill, point, prelude::*, px,
    relative, rgb, size,
};

use crate::{
    app::{
        MusicPlayer,
        scrolling::SCROLLBAR_INSET,
        selection::RowKey,
        state::{ScrollTarget, SliderKind},
    },
    audio::playback::Repeat,
    format::format_count,
    settings::palette,
    theme::{
        BUTTON, BUTTON_HOVER, CORNER, DIM, ERROR, MUTED, PANEL, ROW_HOVER, TEXT, THUMB, TRACK_BG,
        button_hover, lerp, scaled, thumb_size, with_alpha,
    },
    ui::{
        cover_shadow::cover_shadow,
        decoded_images::art_at,
        icons::{Icon, icon},
        playing_bars::{BAR_MAX_H, BARS_W, SharedSpot},
        text_edit::{FieldLayout, TextEdit, scroll_to_caret},
    },
};

#[derive(Clone)]
pub(crate) struct DraggedTrack {
    pub(crate) row: RowKey,
    pub(crate) ix: usize,
    pub(crate) path: PathBuf,
    /// How many songs go along: the whole selection, or one.
    pub(crate) count: usize,
    pub(crate) reorderable: bool,
    pub(crate) title: SharedString,
    pub(crate) artist: Option<SharedString>,
    pub(crate) thumb: Option<Arc<gpui::Image>>,
    /// Where in the row it was picked up.
    pub(crate) grab: Point<Pixels>,
}

/// What follows the pointer: the song with its cover, or a pile of songs.
impl Render for DraggedTrack {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let many = self.count > 1;
        let (title, artist) = if many {
            (format_count(self.count, "song").into(), None)
        } else {
            (self.title.clone(), self.artist.clone())
        };
        let side = scaled(44.);
        // The size it has in the list, which is ready to be drawn.
        let cover = thumbnail(self.thumb.clone(), thumb_size()).size(px(side));
        // The songs under the first one stick out at the top right.
        let step = if many { scaled(4.) } else { 0. };
        let under = |nth: f32, color: u32| {
            div()
                .absolute()
                .left(px(step * nth))
                .top(px(step * (2. - nth)))
                .size(px(side))
                .rounded(px(CORNER))
                .bg(rgb(color))
        };
        let pile = div()
            .relative()
            .flex_none()
            .size(px(side + step * 2.))
            .when(many, |d| {
                d.child(under(2., BUTTON_HOVER)).child(under(1., 0x5a5a5a))
            })
            .child(cover.absolute().left_0().bottom_0());
        div()
            .pl(self.grab.x + px(14.))
            .pt(self.grab.y + px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(scaled(10.)))
                    .max_w(px(scaled(300.)))
                    .p(px(scaled(6.)))
                    .pr(px(scaled(14.)))
                    .rounded(px(CORNER))
                    .bg(rgb(ROW_HOVER))
                    .shadow(cover_shadow(scaled(120.)))
                    .text_color(rgb(TEXT))
                    .child(pile)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(div().truncate().text_sm().child(title))
                            .children(artist.map(|artist| {
                                div()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .child(artist)
                            })),
                    ),
            )
    }
}

pub(crate) fn thumbnail(thumb: Option<Arc<gpui::Image>>, size: f32) -> Div {
    let tile = div()
        .size(px(size))
        .flex_none()
        .rounded(px(CORNER))
        .overflow_hidden();
    match thumb {
        Some(thumb) => tile.child(
            art_at(thumb, size)
                .size_full()
                .rounded(px(CORNER))
                .object_fit(ObjectFit::Cover),
        ),
        None => tile
            .bg(rgb(TRACK_BG))
            .flex()
            .items_center()
            .justify_center()
            .child(icon(Icon::Music, size * 0.45, DIM)),
    }
}

/// Height of a slider, which can be grabbed a little above and below its track.
pub(crate) const SLIDER_HEIGHT: f32 = 22.;

pub(crate) fn slider(
    id: &'static str,
    fraction: f32,
    track_height: f32,
    enabled: bool,
    active: bool,
    track: Hsla,
    bounds: Rc<Cell<Bounds<Pixels>>>,
) -> Stateful<Div> {
    let thumb = if active { 17. } else { 15. };
    let fraction = fraction.clamp(0.0, 1.0);

    div()
        .id(id)
        .relative()
        .h(px(SLIDER_HEIGHT))
        .flex()
        .items_center()
        .when(enabled, gpui::Styled::cursor_pointer)
        .child(
            div()
                .w_full()
                .h(px(track_height))
                .rounded(px(CORNER))
                .bg(track)
                .child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .rounded(px(CORNER))
                        .when(enabled, |d| d.bg(rgb(palette().accent))),
                ),
        )
        .when(enabled, |d| {
            d.child(
                div()
                    .absolute()
                    .left(relative(fraction))
                    .top(px((SLIDER_HEIGHT - thumb) / 2.))
                    .ml(px(-thumb / 2.))
                    .size(px(thumb))
                    .rounded_full()
                    .bg(rgb(THUMB)),
            )
        })
        .child(
            canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
                .absolute()
                .size_full(),
        )
}

/// How far outside of a slider a finger can grab it. Its thumb sticks out at the
/// ends.
pub(crate) const SLIDER_GRIP: f32 = 10.;

/// Lets a finger drag what this is put in, which would scroll otherwise.
/// `begin` is what pressing it with the mouse does. It can also be grabbed this
/// far outside of it.
pub(crate) fn touch_grip<
    F: Fn(&mut MusicPlayer, Point<Pixels>, &mut Context<MusicPlayer>) + 'static,
>(
    around: f32,
    begin: F,
    cx: &mut Context<MusicPlayer>,
) -> impl IntoElement + use<F> {
    let player = cx.weak_entity();
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |ev: &TouchDragEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble
                    || ev.phase != TouchPhase::Started
                    || !hitbox.is_hovered(window)
                {
                    return;
                }
                let grabbed = player.update(cx, |this, cx| {
                    begin(this, ev.position, cx);
                    this.dragging.is_some()
                });
                if grabbed.unwrap_or(false) {
                    // Which claims the touch.
                    window.prevent_default();
                    cx.stop_propagation();
                }
            });
        },
    )
    .absolute()
    .inset(px(-around))
}

pub(crate) fn fraction_in(bounds: Bounds<Pixels>, point: Point<Pixels>) -> f32 {
    let width = f32::from(bounds.size.width);
    if width <= 0. {
        return 0.;
    }
    (f32::from(point.x - bounds.origin.x) / width).clamp(0.0, 1.0)
}

pub(crate) fn fraction_y_in(bounds: Bounds<Pixels>, point: Point<Pixels>) -> f32 {
    let height = f32::from(bounds.size.height);
    if height <= 0. {
        return 0.;
    }
    (f32::from(point.y - bounds.origin.y) / height).clamp(0.0, 1.0)
}

/// An icon with no box around it until the pointer is over it.
pub(crate) fn icon_button(
    id: &'static str,
    glyph: Icon,
    size: f32,
    icon_size: f32,
    color: u32,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(scaled(size)))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(CORNER))
        .hover(|s| s.bg(button_hover()))
        .cursor_pointer()
        .child(icon(glyph, scaled(icon_size), color))
}

/// Shuffle or repeat: lit while it's on.
pub(crate) fn mode_button(id: &'static str, glyph: Icon, on: bool) -> Stateful<Div> {
    icon_button(
        id,
        glyph,
        40.,
        20.,
        if on { palette().accent } else { MUTED },
    )
}

/// The repeat button's icon and tooltip.
pub(crate) fn repeat_look(repeat: Repeat) -> (Icon, &'static str) {
    match repeat {
        Repeat::Off => (Icon::Repeat, "Repeat off (R)"),
        Repeat::All => (Icon::Repeat, "Repeat all (R)"),
        Repeat::One => (Icon::RepeatOne, "Repeat one song (R)"),
    }
}

/// Height (0..=1) of one of the bars beside the playing song at `t` seconds.
pub(crate) fn eq_bar_level(t: f32, index: usize) -> f32 {
    // Distinct incommensurate frequencies per bar so it feels organic.
    const PARAMS: [(f32, f32, f32, f32); 6] = [
        (7.3, 13.1, 0.0, 1.1),
        (9.4, 15.7, 1.6, 2.4),
        (6.6, 12.3, 3.1, 0.7),
        (8.3, 14.3, 0.9, 2.7),
        (6.9, 16.1, 2.3, 0.4),
        (9.1, 11.7, 3.8, 1.8),
    ];
    let (f1, f2, p1, p2) = PARAMS[index % PARAMS.len()];
    let wave = 0.55 * (t * f1 + p1).sin() + 0.45 * (t * f2 + p2).sin();
    let norm = (wave * 0.5 + 0.5).clamp(0., 1.);
    norm * norm.sqrt()
}

/// An upright line in the accent color along the left edge of what it's in.
pub(crate) fn accent_edge(height: f32) -> Div {
    div()
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .flex()
        .items_center()
        .child(
            div()
                .w(px(3.))
                .h(px(height))
                .rounded(px(CORNER))
                .bg(rgb(palette().accent)),
        )
}

/// Play icon framed by 3 small equalizer bars above and below it. With a
/// `spot`, the bars are left to [`super::playing_bars::PlayingBars`] to draw and move, and this says
/// where they go. Without one they stand still, as at `t` seconds.
pub(crate) fn playing_marker(t: f32, color: u32, spot: Option<SharedSpot>) -> Div {
    const BAR_MIN_H: f32 = 2.5;
    let bar_color = with_alpha(color, 0.85);
    let moving = spot.is_some();
    let bars = |offset: usize, grow_up: bool| {
        div()
            .flex()
            .gap(px(3.))
            .w(px(BARS_W))
            .h(px(BAR_MAX_H))
            .map(|d| {
                if grow_up {
                    d.items_end()
                } else {
                    d.items_start()
                }
            })
            .when(!moving, |d| {
                d.children((0..3).map(|i| {
                    let h = lerp(BAR_MIN_H, BAR_MAX_H, eq_bar_level(t, offset + i));
                    div().w(px(3.)).h(px(h)).rounded(px(CORNER)).bg(bar_color)
                }))
            })
    };

    div()
        .relative()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(3.5))
        .child(bars(0, true))
        .child(icon(Icon::Play, 16., color))
        .child(bars(3, false))
        .children(spot.map(|spot| {
            canvas(
                |_, _, _| {},
                move |bounds, (), window, _| {
                    let mut spot = spot.borrow_mut();
                    spot.marker = Some(bounds);
                    spot.visible = Some(window.content_mask().bounds);
                    spot.color = color;
                },
            )
            .absolute()
            .inset_0()
        }))
}

/// Lay out one line of text in the font it's drawn in, and how large that is.
fn shape_field(text: SharedString, window: &Window) -> (ShapedLine, Pixels) {
    let style = window.text_style();
    let font_size = style.font_size.to_pixels(window.rem_size());
    let run = style.to_run(text.len());
    let line = window
        .text_system()
        .shape_line(text, font_size, &[run], None);
    (line, font_size)
}

/// Goes over text that turns into a [`name_field`] when it's clicked, so that
/// the click can already put the caret where it was.
pub(crate) fn field_measure(
    text: SharedString,
    layout: Rc<RefCell<FieldLayout>>,
) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let mut l = layout.borrow_mut();
            l.origin_x = f32::from(bounds.origin.x);
            l.line = Some(shape_field(text, window).0);
        },
    )
    .absolute()
    .inset_0()
}

/// Draw a [`TextEdit`] as a one-line field `height` tall: the text with its
/// selection and caret, scrolled sideways to keep the caret in view. Font
/// size, weight and colour come from the parent. What it measures goes into
/// `layout` so mouse clicks can be mapped back to characters. Without
/// `focused` only the start of the text shows.
pub(crate) fn name_field(
    edit: &TextEdit,
    layout: Rc<RefCell<FieldLayout>>,
    accent: u32,
    height: f32,
    focused: bool,
) -> Div {
    let text: SharedString = edit.text().to_string().into();
    let cursor = edit.cursor();
    let sel = edit.selection_range();
    div().w_full().min_w_0().h(px(height)).cursor_text().child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let (line, font_size) = shape_field(text, window);
                let caret_x = f32::from(line.x_for_index(cursor));
                let mut l = layout.borrow_mut();
                l.origin_x = f32::from(bounds.origin.x);
                l.top = f32::from(bounds.top());
                l.bottom = f32::from(bounds.bottom());
                l.scroll = if !focused {
                    0.
                } else {
                    scroll_to_caret(
                        l.scroll,
                        caret_x,
                        f32::from(line.width),
                        f32::from(bounds.size.width),
                    )
                };
                let x0 = bounds.origin.x - px(l.scroll);
                let glyph_h = font_size * 1.3;
                let top = bounds.origin.y + (bounds.size.height - glyph_h) / 2.;
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    if focused && !sel.is_empty() {
                        let a = line.x_for_index(sel.start);
                        let b = line.x_for_index(sel.end);
                        window.paint_quad(fill(
                            Bounds::new(point(x0 + a, top), size(b - a, glyph_h)),
                            with_alpha(accent, 0.38),
                        ));
                    }
                    line.paint(
                        point(x0, bounds.origin.y),
                        bounds.size.height,
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    )
                    .ok();
                    if focused {
                        window.paint_quad(fill(
                            Bounds::new(point(x0 + px(caret_x - 1.), top), size(px(2.), glyph_h)),
                            Hsla::from(rgb(accent)),
                        ));
                    }
                });
                l.line = Some(line);
            },
        )
        .size_full(),
    )
}

/// A small hover tooltip with one line of text.
pub(crate) struct TextTooltip(pub(crate) SharedString);

impl Render for TextTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .rounded(px(CORNER))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .shadow_md()
            .text_xs()
            .text_color(rgb(TEXT))
            .child(self.0.clone())
    }
}

/// A button with a label. `glyph` is for the few where a picture says it
/// faster than the word, like Play.
pub(crate) fn action_btn(
    id: impl Into<gpui::ElementId>,
    glyph: Option<Icon>,
    label: impl Into<SharedString>,
    primary: bool,
) -> Stateful<Div> {
    let p = palette();
    let (bg, hover, fg) = if primary {
        (p.accent, p.hover, p.on_accent)
    } else {
        (BUTTON, BUTTON_HOVER, TEXT)
    };
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .gap_1p5()
        .h(px(scaled(36.)))
        .px_3()
        .rounded(px(CORNER))
        .bg(rgb(bg))
        .hover(move |s| s.bg(rgb(hover)))
        .cursor_pointer()
        .text_sm()
        .whitespace_nowrap()
        .when(primary, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
        .text_color(rgb(fg))
        .children(glyph.map(|g| icon(g, 15., fg)))
        .child(label.into())
}

/// A quieter button for actions you need now and then: just the words.
pub(crate) fn text_btn(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .h(px(scaled(36.)))
        .px_2()
        .rounded(px(CORNER))
        .cursor_pointer()
        .text_sm()
        .whitespace_nowrap()
        .text_color(rgb(MUTED))
        .hover(|s| s.text_color(rgb(TEXT)))
        .child(label.into())
}

pub(crate) fn menu_row_el(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    danger: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(scaled(32.)))
        .px_3()
        .rounded(px(CORNER))
        .text_sm()
        .text_color(rgb(if danger { ERROR } else { TEXT }))
        .cursor_pointer()
        .hover(|s| s.bg(button_hover()))
        .child(label.into())
}

/// What a list says when there is nothing in it.
pub(crate) fn empty_placeholder(
    title: impl Into<SharedString>,
    hint: impl Into<SharedString>,
) -> AnyElement {
    let hint: SharedString = hint.into();
    div()
        .flex_1()
        .flex()
        .flex_col()
        .gap_1()
        .px_6()
        .py_5()
        .child(div().child(title.into()))
        .when(!hint.is_empty(), |d| {
            d.child(
                div()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .max_w(px(scaled(520.)))
                    .child(hint),
            )
        })
        .into_any_element()
}
impl MusicPlayer {
    /// What a list says when the search box filters everything out.
    pub(crate) fn no_matches(&self, what: &str) -> AnyElement {
        empty_placeholder(
            format!(
                "No {what} match \u{201c}{}\u{201d}",
                self.search_query.trim()
            ),
            "",
        )
    }

    /// Overlay a draggable scrollbar on a scrolling list that fills the space
    /// left. The thumb is placed from the list's last laid-out bounds; clicking
    /// the bare track jumps there, and dragging the thumb scrolls the list
    /// directly.
    pub(crate) fn with_scrollbar(
        &self,
        list: AnyElement,
        target: ScrollTarget,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.scrollbar_frame(list, target, cx)
            .flex_1()
            .into_any_element()
    }

    /// The list with its scrollbar, as tall as the list unless squeezed.
    pub(crate) fn scrollbar_frame(
        &self,
        list: AnyElement,
        target: ScrollTarget,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.compact_layout() {
            return div().relative().min_h_0().flex().flex_col().child(list);
        }
        let p = palette();
        let geom = self.scrollbar_geom(target);
        // A list that was just opened hasn't been laid out yet, so where the
        // thumb goes is known only once it has. Draw again then (but avoid a
        // busy-loop if a squeezed/minimized container legitimately lays out to 0px).
        let bounds = self.scroll_handle_for(target).bounds();
        if bounds.size.width <= px(0.) && bounds.size.height <= px(0.) && self.window_width > 0. {
            let me = cx.entity_id();
            cx.defer(move |cx| cx.notify(me));
        }
        let dragging = self.dragging == Some(SliderKind::Scrollbar(target));
        let group: SharedString = match target {
            ScrollTarget::Library => "scrollbar-library".into(),
            ScrollTarget::Grid => "scrollbar-grid".into(),
            ScrollTarget::Queue => "scrollbar-queue".into(),
            ScrollTarget::Credits => "scrollbar-credits".into(),
            ScrollTarget::Settings => "scrollbar-settings".into(),
            ScrollTarget::Stats => "scrollbar-stats".into(),
            ScrollTarget::Picker => "scrollbar-picker".into(),
        };

        let bar = geom.map(|g| {
            let thumb_group = group.clone();
            div()
                .id(match target {
                    ScrollTarget::Library => "scrollbar-library-track",
                    ScrollTarget::Grid => "scrollbar-grid-track",
                    ScrollTarget::Queue => "scrollbar-queue-track",
                    ScrollTarget::Credits => "scrollbar-credits-track",
                    ScrollTarget::Settings => "scrollbar-settings-track",
                    ScrollTarget::Stats => "scrollbar-stats-track",
                    ScrollTarget::Picker => "scrollbar-picker-track",
                })
                .absolute()
                .right(px(2.))
                .top(px(SCROLLBAR_INSET))
                .bottom(px(SCROLLBAR_INSET))
                .w(px(12.))
                .rounded(px(CORNER))
                .cursor_default()
                .when(dragging, |d| d.bg(with_alpha(TEXT, 0.06)))
                .hover(|s| s.bg(with_alpha(TEXT, 0.06)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        this.begin_scrollbar_drag(target, ev.position, cx);
                        cx.stop_propagation();
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(g.thumb_top))
                        .h(px(g.thumb_h))
                        .right(px(2.))
                        .w(px(if dragging { 8. } else { 6. }))
                        .rounded(px(CORNER))
                        .when(dragging, |d| d.bg(rgb(p.accent)))
                        .when(!dragging, |d| {
                            d.bg(with_alpha(TEXT, 0.18))
                                .group_hover(thumb_group, |s| s.bg(with_alpha(TEXT, 0.34)))
                        }),
                )
        });

        div()
            .group(group)
            .relative()
            .min_h_0()
            .flex()
            .flex_col()
            .child(list)
            .children(bar)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eq_bars_stay_in_range_and_animate() {
        for i in 0..6 {
            let a = eq_bar_level(0.1, i);
            let b = eq_bar_level(0.35, i);
            assert!((0.0..=1.0).contains(&a), "bar {i} out of range: {a}");
            assert!((0.0..=1.0).contains(&b), "bar {i} out of range: {b}");
            assert!((a - b).abs() > 1e-3, "bar {i} did not move");
        }
    }
}
