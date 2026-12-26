//! The controls that settings and dialogs are made of: switches, steppers,
//! dropdowns, and the rows they sit in.

use std::{cell::RefCell, rc::Rc};

use gpui::{
    Context, Div, Hsla, MouseButton, SharedString, Stateful, deferred, div, prelude::*, px,
    relative, rgb,
};

use crate::{
    app::MusicPlayer,
    settings::palette,
    theme::{
        BG, BUTTON, BUTTON_HOVER, CORNER, DIM, LINE_ALPHA, MUTED, PANEL, TEXT, THUMB, TRACK_BG,
        button_hover, scaled, text_on, with_alpha,
    },
    ui::{
        icons::{Icon, icon},
        text_edit::{FieldLayout, TextEdit},
        widgets::{icon_button, name_field},
    },
};

/// The title over a group of rows.
pub(crate) fn section(title: &'static str) -> Div {
    div()
        .pt_5()
        .pb_1()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(title)
}

/// A setting: label on the left, its control on the right.
pub(crate) fn row(label: &'static str, control: impl IntoElement) -> Div {
    row_with_note(label, None, control)
}

/// A [`row`] with how things stand under its label.
pub(crate) fn row_with_note(
    label: &'static str,
    note: Option<String>,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .py_1p5()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(div().text_sm().child(label))
                .children(note.map(|note| div().text_xs().text_color(rgb(MUTED)).child(note))),
        )
        .child(div().flex_none().child(control))
}

/// Stacked setting row for narrow screens: label above, control underneath.
pub(crate) fn row_stacked(
    label: &'static str,
    note: Option<String>,
    control: impl IntoElement,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .py_2()
        .child(
            div()
                .flex()
                .flex_col()
                .child(div().text_sm().child(label))
                .children(note.map(|note| div().text_xs().text_color(rgb(MUTED)).child(note))),
        )
        .child(control)
}

/// How far along something is.
pub(crate) fn progress_bar(done: usize, total: usize) -> Div {
    div()
        .my_1()
        .h(px(scaled(4.)))
        .rounded(px(CORNER))
        .overflow_hidden()
        .bg(rgb(TRACK_BG))
        .child(
            div()
                .h_full()
                .w(relative(done as f32 / total.max(1) as f32))
                .bg(rgb(palette().accent)),
        )
}

/// An on/off switch.
pub(crate) fn toggle(id: &'static str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .w(px(scaled(44.)))
        .h(px(scaled(24.)))
        .rounded(px(CORNER))
        .cursor_pointer()
        .bg(rgb(if on { palette().accent } else { BUTTON_HOVER }))
        .child(
            div()
                .absolute()
                .top(px(scaled(3.)))
                .left(px(scaled(if on { 23. } else { 3. })))
                .size(px(scaled(18.)))
                .rounded(px(CORNER))
                .bg(rgb(if on { palette().on_accent } else { MUTED })),
        )
}

/// A box that has a tick in it or not. What it's next to is what's clicked.
pub(crate) fn checkbox(ticked: bool, color: u32) -> Div {
    div()
        .flex_none()
        .size(px(scaled(22.)))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(CORNER))
        .border_2()
        .border_color(rgb(if ticked { color } else { DIM }))
        .when(ticked, |d| {
            d.bg(rgb(color))
                .child(icon(Icon::Check, 15., text_on(color)))
        })
}

/// A box to search in. Without `focused` it only shows what was typed.
pub(crate) fn search_box(
    id: &'static str,
    edit: &TextEdit,
    layout: Rc<RefCell<FieldLayout>>,
    focused: bool,
    placeholder: &'static str,
    placeholder_color: Hsla,
) -> Stateful<Div> {
    let accent = palette().accent;
    let text = if focused {
        name_field(edit, layout, accent, scaled(32.), true)
            .text_sm()
            .text_color(rgb(TEXT))
    } else {
        let (text, color): (SharedString, Hsla) = match edit.text() {
            "" => (placeholder.into(), placeholder_color),
            typed => (typed.to_string().into(), rgb(TEXT).into()),
        };
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_sm()
            .text_color(color)
            .child(text)
    };
    div()
        .id(id)
        .h(px(scaled(36.)))
        .px_3()
        .flex()
        .items_center()
        .gap_2()
        .rounded(px(CORNER))
        .bg(with_alpha(0x000000, 0.22))
        .border_1()
        .border_color(if focused {
            rgb(accent).into()
        } else {
            with_alpha(0xffffff, 0.14)
        })
        .cursor_text()
        .child(icon(Icon::Search, 17., if focused { TEXT } else { MUTED }))
        .child(div().flex_1().min_w_0().flex().items_center().child(text))
}

/// Above a dialog that takes up the whole screen, like the bar above the other
/// pages. `line` goes under the title.
pub(crate) fn page_bar(
    back: &'static str,
    title: &'static str,
    line: Option<SharedString>,
    close: fn(&mut MusicPlayer, &mut Context<MusicPlayer>),
    cx: &mut Context<MusicPlayer>,
) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .h(px(scaled(52.)))
        .border_b_1()
        .border_color(with_alpha(0xffffff, LINE_ALPHA))
        .child(
            icon_button(back, Icon::ChevronLeft, 34., 20., TEXT)
                .relative()
                .top(px(1.))
                .on_click(cx.listener(move |this, _, _, cx| close(this, cx))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .map(|d| {
                            if line.is_some() {
                                d.text_base().line_height(relative(1.25))
                            } else {
                                d.text_lg()
                            }
                        })
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(title),
                )
                .children(line.map(|line| {
                    div()
                        .truncate()
                        .text_xs()
                        .line_height(relative(1.3))
                        .text_color(rgb(MUTED))
                        .child(line)
                })),
        )
}

/// The X that closes a dialog or panel, on a square of `size` that shows under
/// the mouse.
pub(crate) fn close_btn(id: &'static str, size: f32) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(scaled(size)))
        .rounded(px(CORNER))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(button_hover()))
        .child(icon(Icon::Close, (size * 0.54).round(), MUTED))
}

/// A small text button; `selected` marks the active choice in a group.
pub(crate) fn pill(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .whitespace_nowrap()
        .h(px(scaled(32.)))
        .px_3()
        .rounded(px(CORNER))
        .text_sm()
        .cursor_pointer()
        .map(|d| {
            if selected {
                d.bg(rgb(THUMB)).text_color(rgb(BG))
            } else {
                d.bg(rgb(BUTTON)).hover(|s| s.bg(rgb(BUTTON_HOVER)))
            }
        })
        .child(label.into())
}

/// [−] value [+], greyed out and inert when not enabled. `less` and `more` are
/// the id of each button and what it does. Where nothing stretches them, all
/// are the same width, so they line up down a dialog.
pub(crate) fn stepper(
    less: (
        &'static str,
        impl Fn(&mut MusicPlayer, &mut Context<MusicPlayer>) + 'static,
    ),
    more: (
        &'static str,
        impl Fn(&mut MusicPlayer, &mut Context<MusicPlayer>) + 'static,
    ),
    value: String,
    enabled: bool,
    cx: &mut Context<MusicPlayer>,
) -> Div {
    let button = |id, label| pill(id, label, false).w(px(scaled(44.)));
    div()
        .flex()
        .items_center()
        .gap_1()
        .when(!enabled, |d| d.opacity(0.4))
        .child(button(less.0, "\u{2212}").when(enabled, |d| {
            d.on_click(cx.listener(move |this, _, _, cx| (less.1)(this, cx)))
        }))
        .child(
            div()
                .flex_1()
                .min_w(px(scaled(116.)))
                .whitespace_nowrap()
                .flex()
                .justify_center()
                .text_sm()
                .text_color(rgb(MUTED))
                .child(value),
        )
        .child(button(more.0, "+").when(enabled, |d| {
            d.on_click(cx.listener(move |this, _, _, cx| (more.1)(this, cx)))
        }))
}

/// Everything behind a dialog. A click on it calls `close`.
pub(crate) fn dialog_backdrop(
    id: &'static str,
    close: fn(&mut MusicPlayer, &mut Context<MusicPlayer>),
    cx: &mut Context<MusicPlayer>,
) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| close(this, cx)),
        )
}

/// The box a dialog is in. Clicks inside it call `on_press`, and don't reach
/// the backdrop, which would close the dialog.
pub(crate) fn dialog_card(
    id: &'static str,
    on_press: fn(&mut MusicPlayer, &mut Context<MusicPlayer>),
    cx: &mut Context<MusicPlayer>,
) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .flex()
        .flex_col()
        .bg(rgb(PANEL))
        .border_1()
        .border_color(Hsla::from(rgb(TRACK_BG)))
        .rounded(px(CORNER))
        .shadow_lg()
        .text_color(rgb(TEXT))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                on_press(this, cx);
                cx.stop_propagation();
            }),
        )
}

impl MusicPlayer {
    /// A button showing the `current` choice that opens a list of all `options`:
    /// the label of each, whether it is the current one, and what `pick` gets.
    /// `before_open` can update what there is to choose from.
    /// Only one is open at a time. The dialog it's in closes it when clicked
    /// elsewhere, with [`Self::close_dropdown`].
    pub(crate) fn render_dropdown<T: 'static, L: Into<SharedString>>(
        &self,
        id: &'static str,
        current: L,
        options: impl IntoIterator<Item = (L, bool, T)>,
        pick: fn(&mut Self, &T, &mut Context<Self>),
        before_open: fn(&mut Self),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette();
        let open = self.open_dropdown == Some(id);
        let menu = open.then(|| {
            let rows = options
                .into_iter()
                .enumerate()
                .map(|(i, (label, selected, choice))| {
                    div()
                        .id(("option", i))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .px_2p5()
                        .py_1()
                        .rounded(px(CORNER))
                        .cursor_pointer()
                        .text_xs()
                        .text_color(rgb(TEXT))
                        .map(|d| {
                            if selected {
                                d.bg(rgb(p.tint))
                            } else {
                                d.hover(|st| st.bg(button_hover()))
                            }
                        })
                        .child(div().min_w_0().truncate().child(label.into()))
                        .when(selected, |d| {
                            d.child(div().flex_none().text_color(rgb(p.accent)).child("✓"))
                        })
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_dropdown = None;
                            pick(this, &choice, cx);
                            cx.notify();
                        }))
                });
            deferred(
                div()
                    .id("menu")
                    .occlude()
                    .absolute()
                    .top_full()
                    .mt_1()
                    .left_0()
                    .w_full()
                    .max_h(px(scaled(220.)))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .p_1()
                    .rounded(px(CORNER))
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(Hsla::from(rgb(TRACK_BG)))
                    .shadow_lg()
                    .children(rows),
            )
            .with_priority(3)
        });

        let trigger = div()
            .id("trigger")
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .w_full()
            .px_2p5()
            .py_1()
            .rounded(px(CORNER))
            .bg(rgb(BUTTON))
            .hover(|st| st.bg(rgb(BUTTON_HOVER)))
            .border_1()
            .border_color(Hsla::from(rgb(if open { p.accent } else { TRACK_BG })))
            .cursor_pointer()
            .text_xs()
            .text_color(rgb(TEXT))
            .child(div().min_w_0().truncate().child(current.into()))
            .child(div().flex_none().child(icon(
                if open { Icon::ArrowUp } else { Icon::ArrowDown },
                14.,
                MUTED,
            )))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_dropdown = (this.open_dropdown != Some(id)).then_some(id);
                if this.open_dropdown.is_some() {
                    before_open(this);
                }
                cx.notify();
            }));
        div()
            .id(id)
            .relative()
            .map(|d| {
                if self.compact_layout() {
                    d.w_full()
                } else {
                    d.w(px(scaled(260.)))
                }
            })
            .max_w_full()
            .child(trigger)
            .children(menu)
    }

    pub(crate) fn close_dropdown(&mut self, cx: &mut Context<Self>) {
        if self.open_dropdown.take().is_some() {
            cx.notify();
        }
    }
}
