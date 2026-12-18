//! Small building blocks shared by the views.

use std::{cell::Cell, path::PathBuf, rc::Rc, sync::Arc};

use gpui::{
    Bounds, Context, Div, Hsla, ObjectFit, Pixels, Point, SharedString, Stateful, Window, canvas,
    div, prelude::*, px, relative, rgb,
};

use crate::{
    settings::palette,
    theme::{BUTTON, DIM, MUTED, PANEL, TEXT, THUMB, TRACK_BG},
    ui::{
        decoded_images::art,
        icons::{Icon, icon},
    },
};

#[derive(Clone)]
pub(crate) struct DraggedTrack {
    pub(crate) ix: usize,
    pub(crate) path: PathBuf,
    pub(crate) reorderable: bool,
    pub(crate) title: SharedString,
    pub(crate) artist: Option<SharedString>,
    pub(crate) grab: Point<Pixels>,
}

impl Render for DraggedTrack {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .pl(self.grab.x + px(12.))
            .pt((self.grab.y - px(18.)).max(px(0.)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .max_w(px(280.))
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(Hsla::from(rgb(palette().accent)))
                    .shadow_lg()
                    .text_color(rgb(TEXT))
                    .child(icon(Icon::Music, 16., palette().accent))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(div().truncate().text_sm().child(self.title.clone()))
                            .when_some(self.artist.clone(), |d, a| {
                                d.child(div().truncate().text_xs().text_color(rgb(MUTED)).child(a))
                            }),
                    ),
            )
    }
}

pub(crate) fn thumbnail(thumb: Option<Arc<gpui::Image>>, size: f32) -> Div {
    let tile = div()
        .size(px(size))
        .flex_none()
        .rounded(px(5.))
        .overflow_hidden();
    match thumb {
        Some(thumb) => tile.child(
            art(thumb)
                .size_full()
                .rounded(px(5.))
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

pub(crate) fn slider(
    id: &'static str,
    fraction: f32,
    track_height: f32,
    enabled: bool,
    active: bool,
    bounds: Rc<Cell<Bounds<Pixels>>>,
) -> Stateful<Div> {
    const HIT_HEIGHT: f32 = 22.;
    let thumb = if active { 17. } else { 15. };
    let fraction = fraction.clamp(0.0, 1.0);

    div()
        .id(id)
        .relative()
        .h(px(HIT_HEIGHT))
        .flex()
        .items_center()
        .when(enabled, |d| d.cursor_pointer())
        .child(
            div()
                .w_full()
                .h(px(track_height))
                .rounded_full()
                .bg(rgb(TRACK_BG))
                .child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .rounded_full()
                        .bg(rgb(if enabled { palette().accent } else { TRACK_BG })),
                ),
        )
        .when(enabled, |d| {
            d.child(
                div()
                    .absolute()
                    .left(relative(fraction))
                    .top(px((HIT_HEIGHT - thumb) / 2.))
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

pub(crate) fn round_button(
    id: &'static str,
    glyph: Icon,
    diameter: f32,
    icon_size: f32,
    bg: u32,
    hover: u32,
    fg: u32,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(diameter))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(rgb(bg))
        .hover(move |s| s.bg(rgb(hover)))
        .cursor_pointer()
        .child(icon(glyph, icon_size, fg))
}

pub(crate) fn mode_button(id: &'static str, glyph: Icon, on: bool) -> Stateful<Div> {
    round_button(
        id,
        glyph,
        42.,
        21.,
        PANEL,
        BUTTON,
        if on { palette().accent } else { MUTED },
    )
    .relative()
    .when(on, |d| {
        d.child(
            div()
                .absolute()
                .bottom(px(1.))
                .left(px(19.))
                .size(px(4.))
                .rounded_full()
                .bg(rgb(palette().accent)),
        )
    })
}
