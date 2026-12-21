//! The open-source libraries the app is built from, and their licenses. The
//! list is made by `build.rs` from `cargo metadata`, so it always matches the
//! build.

use std::sync::LazyLock;

use gpui::{AnyElement, Context, ScrollEvent, deferred, div, prelude::*, px, relative, rgb};

use crate::{
    app::{MusicPlayer, state::ScrollTarget},
    theme::{BUTTON_HOVER, CORNER, MUTED, scaled},
    ui::controls::{close_btn, dialog_backdrop, dialog_card},
};

/// One library: name, version, license and where to read more.
struct Credit {
    name: &'static str,
    version: &'static str,
    license: &'static str,
    url: &'static str,
}

static CREDITS: LazyLock<Vec<Credit>> = LazyLock::new(|| {
    include_str!(concat!(env!("OUT_DIR"), "/credits.tsv"))
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            Some(Credit {
                name: parts.next()?,
                version: parts.next()?,
                license: parts.next()?,
                url: parts.next()?,
            })
        })
        .collect()
});

/// How many libraries there are.
pub(crate) fn credit_count() -> usize {
    CREDITS.len()
}

impl MusicPlayer {
    pub(crate) fn open_credits(&mut self, cx: &mut Context<Self>) {
        self.open_dropdown = None;
        self.show_credits = true;
        // From the top each time.
        self.credits_smooth
            .handle
            .set_offset(gpui::point(px(0.), px(0.)));
        self.credits_smooth.sync();
        cx.notify();
    }

    pub(crate) fn close_credits(&mut self, cx: &mut Context<Self>) {
        if self.show_credits {
            self.show_credits = false;
            cx.notify();
        }
    }

    /// The list, over Settings. Each line opens its library's page.
    pub(crate) fn render_credits(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.show_credits {
            return None;
        }
        let header = div()
            .flex()
            .items_start()
            .justify_between()
            .gap_4()
            .pb_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Third-party licenses"),
                    )
                    .child(div().text_xs().text_color(rgb(MUTED)).child(format!(
                        "V.IV Player is under the MIT License. It's built with these {} libraries.",
                        credit_count()
                    ))),
            )
            .child(
                close_btn("credits-close", 30.)
                    .mr(px(scaled(-7.)))
                    .on_click(cx.listener(|this, _, _, cx| this.close_credits(cx))),
            );

        let list = div()
            .id("credits-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            // Room for the scrollbar.
            .pr_4()
            .track_scroll(&self.credits_smooth.handle)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                this.credits_smooth.on_scroll(ev.delta.precise());
                cx.notify();
            }))
            .children(CREDITS.iter().enumerate().map(|(i, credit)| {
                let url = credit.url;
                div()
                    .id(("credit", i))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .py_1()
                    .px_2()
                    .rounded(px(CORNER))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(BUTTON_HOVER)))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .min_w_0()
                            .child(div().text_sm().truncate().child(credit.name))
                            .child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .child(credit.version),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(credit.license),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| cx.open_url(url)))
            }));

        let card = dialog_card("credits-card", |_, _| {}, cx)
            .w(px(scaled(560.)))
            .max_w(relative(0.94))
            .h(relative(0.85))
            .p_5()
            .child(header)
            .child(self.with_scrollbar(list.into_any_element(), ScrollTarget::Credits, cx));
        let backdrop = dialog_backdrop("credits-backdrop", Self::close_credits, cx);
        // Over Settings, which it's opened from.
        Some(
            deferred(backdrop.child(card))
                .with_priority(3)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_library_has_a_license_and_a_page() {
        assert!(CREDITS.len() > 100);
        for name in ["gpui", "rodio", "symphonia", "lofty"] {
            assert!(CREDITS.iter().any(|c| c.name == name), "{name} is missing");
        }
        for credit in CREDITS.iter() {
            assert!(!credit.license.is_empty(), "{} has no license", credit.name);
            assert!(
                credit.url.starts_with("http"),
                "{} has no page",
                credit.name
            );
        }
    }

    #[test]
    fn only_what_ships_is_listed() {
        // Used to build the app, not in it.
        for name in ["embed-resource", "cc"] {
            assert!(!CREDITS.iter().any(|c| c.name == name), "{name} is listed");
        }
    }
}
