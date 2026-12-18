//! The Settings panel: a card over a dimmed window. Changes apply at once;
//! the player saves them to disk on its next tick.

use gpui::{
    AnyElement, Context, Div, Hsla, MouseButton, SharedString, Stateful, deferred, div, prelude::*,
    px, relative, rgb,
};

use crate::{
    app::{MusicPlayer, state::ActiveInput},
    library,
    settings::{
        self, Accent, CROSSFADE_MAX, LyricsSize, OFFSET_LIMIT_MS, OFFSET_STEP_MS, PACE_MAX,
        PACE_MIN, Settings, palette,
    },
    theme::{BUTTON, BUTTON_HOVER, ERROR, MUTED, PANEL, TEXT, TRACK_BG, with_alpha},
    ui::color_picker::{self, ColorPickerTarget},
};

/// Each Slower/Faster click changes the karaoke pace by this factor.
pub(crate) const PACE_FACTOR: f32 = 1.12;

impl MusicPlayer {
    pub(super) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.info_modal = None;
        self.show_settings = true;
        cx.notify();
    }

    pub(crate) fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        if self.show_settings {
            self.close_settings(cx);
        } else {
            self.open_settings(cx);
        }
    }

    pub(crate) fn close_settings(&mut self, cx: &mut Context<Self>) {
        if self
            .color_picker
            .as_ref()
            .is_some_and(|cp| cp.target == ColorPickerTarget::Accent)
        {
            self.color_picker = None;
            if self.active_input == Some(ActiveInput::ColorHex) {
                self.active_input = None;
            }
        }
        if self.show_settings {
            self.show_settings = false;
            cx.notify();
        }
    }

    /// Apply a change to the settings and redraw.
    pub(crate) fn change(&mut self, f: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let old_size = self.settings.lyrics_size;
        let old_offset = self.settings.lyrics_offset_ms;
        let old_normalize = self.settings.normalize;
        f(&mut self.settings);
        settings::set_accent(self.settings.accent);
        if self.settings.lyrics_size != old_size {
            self.lyrics_anim.invalidate_layout();
        }
        if self.settings.lyrics_offset_ms != old_offset {
            self.update_lyric_line();
        }
        if self.settings.normalize != old_normalize {
            self.sync_gain();
            self.measure_loudness(cx);
        }
        cx.notify();
    }

    pub(crate) fn render_settings(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.show_settings {
            return None;
        }
        let s = &self.settings;

        let title_bar = div()
            .flex()
            .items_center()
            .justify_between()
            .pb_2()
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Settings"),
            )
            .child(
                pill("settings-done", "Done", false)
                    .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx))),
            );

        // ---- library ----
        let default_music =
            library::default_music_folder().filter(|dir| !self.library_store.folders.contains(dir));
        let library_actions = div()
            .flex()
            .items_center()
            .gap_1p5()
            .child(
                pill("lib-add-folder", "Add folder", false)
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_add_library_folder(cx))),
            )
            .when_some(default_music, |d, music_dir| {
                d.child(
                    pill("lib-add-default-music", "Use Music folder", false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.add_library_folder(music_dir.clone(), cx);
                        },
                    )),
                )
            })
            .child(
                pill("lib-rescan", "Rescan", false)
                    .on_click(cx.listener(|this, _, _, cx| this.manual_rescan_library(cx))),
            );

        let folder_list = if self.library_store.folders.is_empty() {
            div().py_2().text_xs().text_color(rgb(MUTED)).child(
                "No watched music folders yet. Add a folder so new music shows up automatically.",
            )
        } else {
            div().flex().flex_col().children(
                self.library_store
                    .folders
                    .iter()
                    .cloned()
                    .enumerate()
                    .map(|(i, folder)| {
                        let display = folder.display().to_string();
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_3()
                            .py_1p5()
                            .border_b_1()
                            .border_color(Hsla::from(rgb(TRACK_BG)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(TEXT))
                                    .child(display),
                            )
                            .child(
                                div()
                                    .id(("remove-lib-folder", i))
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .text_xs()
                                    .text_color(rgb(ERROR))
                                    .cursor_pointer()
                                    .hover(|st| st.bg(rgb(0x3a2328)))
                                    .child("Remove")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_library_folder(&folder, cx);
                                    })),
                            )
                    }),
            )
        };

        // ---- playback ----
        let restore =
            toggle("restore", s.restore_playlist).on_click(cx.listener(|this, _, _, cx| {
                this.change(|s| s.restore_playlist = !s.restore_playlist, cx);
            }));
        let normalize = toggle("normalize", s.normalize).on_click(
            cx.listener(|this, _, _, cx| this.change(|s| s.normalize = !s.normalize, cx)),
        );
        let normalize_hint: SharedString = if s.normalize && self.measuring_loudness {
            let (done, total) = (self.measured_songs(), self.library_tracks.len());
            format!("Measuring songs, {done} of {total} done.").into()
        } else {
            "Play every song at about the same loudness.".into()
        };
        let crossfade = stepper(
            ("crossfade-shorter", "\u{2212}", |s: &mut Settings| {
                s.crossfade_secs = s.crossfade_secs.saturating_sub(1);
            }),
            ("crossfade-longer", "+", |s: &mut Settings| {
                s.crossfade_secs = (s.crossfade_secs + 1).min(CROSSFADE_MAX);
            }),
            match s.crossfade_secs {
                0 => "Off".to_string(),
                secs => format!("{secs} s"),
            },
            true,
            cx,
        );

        // ---- lyrics ----
        let karaoke = toggle("karaoke", s.karaoke)
            .on_click(cx.listener(|this, _, _, cx| this.change(|s| s.karaoke = !s.karaoke, cx)));
        let pace = stepper(
            ("pace-slower", "Slower", |s: &mut Settings| {
                s.karaoke_pace = (s.karaoke_pace * PACE_FACTOR).min(PACE_MAX);
            }),
            ("pace-faster", "Faster", |s: &mut Settings| {
                s.karaoke_pace = (s.karaoke_pace / PACE_FACTOR).max(PACE_MIN);
            }),
            format!("{:.0} letters/s", 1. / s.karaoke_pace),
            s.karaoke,
            cx,
        );
        let offset = stepper(
            ("offset-later", "Later", |s: &mut Settings| {
                s.lyrics_offset_ms = (s.lyrics_offset_ms - OFFSET_STEP_MS).max(-OFFSET_LIMIT_MS);
            }),
            ("offset-earlier", "Earlier", |s: &mut Settings| {
                s.lyrics_offset_ms = (s.lyrics_offset_ms + OFFSET_STEP_MS).min(OFFSET_LIMIT_MS);
            }),
            offset_label(s.lyrics_offset_ms),
            true,
            cx,
        );
        let sizes = div()
            .flex()
            .gap_1()
            .children(LyricsSize::ALL.into_iter().enumerate().map(|(i, size)| {
                pill(("lyrics-size", i), size.label(), size == s.lyrics_size).on_click(
                    cx.listener(move |this, _, _, cx| this.change(|s| s.lyrics_size = size, cx)),
                )
            }));

        // ---- appearance ----
        let custom_selected = matches!(s.accent, Accent::Custom(_));
        let custom_rgb = match s.accent {
            Accent::Custom(c) => c,
            _ => s.custom_accent,
        };
        let accent_picker_open = self
            .color_picker
            .as_ref()
            .is_some_and(|cp| cp.target == ColorPickerTarget::Accent);
        let accent_hint = match s.accent {
            Accent::Custom(c) => format!("Custom · {}", color_picker::format_hex(c)),
            other => other.label().to_string(),
        };

        let swatches = div()
            .flex()
            .items_center()
            .gap_2()
            .children(Accent::ALL.into_iter().enumerate().map(|(i, accent)| {
                let selected = accent == s.accent;
                div()
                    .id(("accent", i))
                    .size(px(30.))
                    .rounded_full()
                    .cursor_pointer()
                    .bg(rgb(accent.palette().accent))
                    .border_2()
                    .border_color(if selected {
                        Hsla::from(rgb(0xffffff))
                    } else {
                        with_alpha(0xffffff, 0.)
                    })
                    .when(!selected, |d| {
                        d.hover(|st| st.border_color(with_alpha(0xffffff, 0.4)))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this
                            .color_picker
                            .as_ref()
                            .is_some_and(|cp| cp.target == ColorPickerTarget::Accent)
                        {
                            this.close_color_picker(cx);
                        }
                        this.change(|s| s.accent = accent, cx);
                    }))
            }))
            .child(
                div()
                    .id("accent-custom")
                    .h(px(30.))
                    .px_2p5()
                    .rounded_full()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .bg(rgb(if custom_selected || accent_picker_open {
                        palette().row_active
                    } else {
                        BUTTON
                    }))
                    .hover(|st| st.bg(rgb(BUTTON_HOVER)))
                    .border_1()
                    .border_color(if custom_selected || accent_picker_open {
                        Hsla::from(rgb(palette().accent))
                    } else {
                        with_alpha(0xffffff, 0.12)
                    })
                    .text_color(rgb(if custom_selected || accent_picker_open {
                        palette().accent
                    } else {
                        TEXT
                    }))
                    .child(
                        div()
                            .size(px(12.))
                            .rounded_full()
                            .bg(rgb(custom_rgb))
                            .border_1()
                            .border_color(with_alpha(0xffffff, 0.35)),
                    )
                    .child("Custom")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_color_picker(ColorPickerTarget::Accent, custom_rgb, cx);
                    })),
            );

        let accent_picker =
            self.render_color_picker(ColorPickerTarget::Accent, "Custom accent colour", cx);

        let footer = div()
            .pt_3()
            .text_xs()
            .text_color(rgb(MUTED))
            .child(match Settings::path() {
                Some(path) => format!(
                    "Volume, shuffle and repeat are always remembered. Saved automatically to {}",
                    path.display()
                ),
                None => "Settings can't be saved on this system.".to_string(),
            });

        let card = div()
            .id("settings-card")
            .occlude()
            .w(px(580.))
            .max_h(relative(0.9))
            .overflow_y_scroll()
            .track_scroll(&self.settings_smooth.handle)
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                this.settings_smooth.on_scroll(ev.delta.precise());
                cx.notify();
            }))
            .flex()
            .flex_col()
            .p_5()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .rounded_xl()
            .shadow_lg()
            .text_color(rgb(TEXT))
            // Clicks inside the card mustn't reach the backdrop and close it.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.active_input == Some(ActiveInput::ColorHex) {
                        this.active_input = None;
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            )
            .child(title_bar)
            .child(section("Music Library"))
            .child(row(
                "Watched folders",
                format!("{} songs indexed in library", self.library_tracks.len()),
                library_actions,
            ))
            .child(folder_list)
            .child(section("Playback"))
            .child(row(
                "Reopen last queue",
                "Restore your playback queue, track, and position next time.",
                restore,
            ))
            .child(row("Even out volume", normalize_hint, normalize))
            .child(row("Crossfade", "Fade each song into the next.", crossfade))
            .child(section("Lyrics"))
            .child(row(
                "Karaoke wipe",
                "Light up the current line as it's sung.",
                karaoke,
            ))
            .child(row(
                "Wipe speed",
                "If it runs ahead of or behind the singer.",
                pace,
            ))
            .child(row(
                "Timing offset",
                "For lyric files that are early or late.",
                offset,
            ))
            .child(row("Text size", "", sizes))
            .child(section("Appearance"))
            .child(row("Accent colour", accent_hint, swatches))
            .children(accent_picker.map(|p| div().pt_1().child(p)))
            .child(footer);

        Some(
            deferred(
                div()
                    .id("settings-backdrop")
                    .occlude()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(with_alpha(0x000000, 0.55))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.close_settings(cx)),
                    )
                    .child(card),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

pub(crate) fn offset_label(ms: i32) -> String {
    match ms {
        0 => "In sync".to_string(),
        ms if ms > 0 => format!("{:.1}s earlier", ms as f32 / 1000.),
        ms => format!("{:.1}s later", -ms as f32 / 1000.),
    }
}

pub(crate) fn section(title: &'static str) -> Div {
    div()
        .pt_3()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(palette().accent))
        .child(title.to_uppercase())
}

/// A setting: label and hint on the left, its control on the right.
pub(crate) fn row(
    label: &'static str,
    hint: impl Into<SharedString>,
    control: impl IntoElement,
) -> Div {
    let hint: SharedString = hint.into();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .py_2p5()
        .border_b_1()
        .border_color(Hsla::from(rgb(TRACK_BG)))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_sm().child(label))
                .when(!hint.is_empty(), |d| {
                    d.child(div().text_xs().text_color(rgb(MUTED)).child(hint))
                }),
        )
        .child(div().flex_none().child(control))
}

/// An on/off switch.
fn toggle(id: &'static str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .w(px(44.))
        .h(px(24.))
        .rounded_full()
        .cursor_pointer()
        .bg(rgb(if on { palette().accent } else { TRACK_BG }))
        .child(
            div()
                .absolute()
                .top(px(3.))
                .left(px(if on { 23. } else { 3. }))
                .size(px(18.))
                .rounded_full()
                .bg(rgb(0xffffff)),
        )
}

/// A small text button; `selected` marks the active choice in a group.
pub(crate) fn pill(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    selected: bool,
) -> Stateful<Div> {
    let p = palette();
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(32.))
        .px_3()
        .rounded_md()
        .text_sm()
        .cursor_pointer()
        .map(|d| {
            if selected {
                d.bg(rgb(p.row_active)).text_color(rgb(p.accent))
            } else {
                d.bg(rgb(BUTTON)).hover(|s| s.bg(rgb(BUTTON_HOVER)))
            }
        })
        .child(label)
}

type Step = (&'static str, &'static str, fn(&mut Settings));

/// `[less] value [more]`, greyed out and inert when not `enabled`.
fn stepper(
    less: Step,
    more: Step,
    value: String,
    enabled: bool,
    cx: &mut Context<MusicPlayer>,
) -> Div {
    let button = |(id, label, apply): Step, cx: &mut Context<MusicPlayer>| {
        pill(id, label, false).when(enabled, |d| {
            d.on_click(cx.listener(move |this, _, _, cx| this.change(apply, cx)))
        })
    };
    div()
        .flex()
        .items_center()
        .gap_1()
        .when(!enabled, |d| d.opacity(0.4))
        .child(button(less, cx))
        .child(
            div()
                .w(px(92.))
                .flex()
                .justify_center()
                .text_sm()
                .text_color(rgb(MUTED))
                .child(value),
        )
        .child(button(more, cx))
}

#[cfg(test)]
mod tests {
    use super::offset_label;

    #[test]
    fn offset_labels_read_naturally() {
        assert_eq!(offset_label(0), "In sync");
        assert_eq!(offset_label(300), "0.3s earlier");
        assert_eq!(offset_label(-1500), "1.5s later");
    }
}
