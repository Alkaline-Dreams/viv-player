//! The Settings panel: a card over a dimmed window. Changes apply at once;
//! the player saves them to disk on its next tick.

use gpui::{
    AnyElement, Context, Div, Hsla, MouseButton, SharedString, Stateful, deferred, div, prelude::*,
    px, relative, rgb,
};

use crate::{
    app::{MusicPlayer, state::ActiveInput},
    audio::{engine, loudness::LoudnessLevel},
    format::format_count,
    library,
    settings::{
        self, Accent, CROSSFADE_MAX, CROSSFADE_STEP, LIQUID_FPS, LIQUID_SPEED_MAX,
        LIQUID_SPEED_MIN, LIQUID_SPEED_STEP, LyricsSize, OFFSET_LIMIT_MS, OFFSET_STEP_MS, PACE_MAX,
        PACE_MIN, Settings, palette,
    },
    theme::{
        BG, BUTTON, BUTTON_HOVER, CORNER, ERROR, MUTED, PANEL, TEXT, THUMB, TRACK_BG, scaled,
        with_alpha,
    },
    ui::color_picker::ColorPickerTarget,
};

/// Each Slower/Faster click changes the karaoke pace by this factor.
pub(crate) const PACE_FACTOR: f32 = 1.12;

const DEFAULT_DEVICE: &str = "System default";

/// The settings picked from a dropdown.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dropdown {
    Loudness,
    OutputDevice,
}

impl Dropdown {
    fn id(self) -> &'static str {
        match self {
            Dropdown::Loudness => "loudness-dropdown",
            Dropdown::OutputDevice => "audio-dev-dropdown",
        }
    }
}

impl MusicPlayer {
    pub(super) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.info_modal = None;
        self.output_devices = engine::list_output_devices();
        self.open_dropdown = None;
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
            self.open_dropdown = None;
            self.show_settings = false;
            cx.notify();
        }
    }

    /// Apply a change to the settings and redraw.
    pub(crate) fn change(&mut self, f: impl FnOnce(&mut Settings), cx: &mut Context<Self>) {
        let old_size = self.settings.lyrics_size;
        let old_offset = self.settings.lyrics_offset_ms;
        let loudness = |s: &Settings| (s.normalize, s.normalize_level);
        let old_loudness = loudness(&self.settings);
        let old_crossfade = self.settings.crossfade_secs;
        f(&mut self.settings);
        settings::set_accent(self.settings.accent);
        if self.settings.lyrics_size != old_size {
            self.lyrics_anim.invalidate_layout();
        }
        if self.settings.lyrics_offset_ms != old_offset {
            self.update_lyric_line();
        }
        if loudness(&self.settings) != old_loudness {
            self.sync_gain();
            // The song lined up next was set to the old level.
            self.cancel_gapless();
            self.measure_loudness(cx);
        }
        if self.settings.crossfade_secs != old_crossfade {
            self.cancel_gapless();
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
            .child(
                pill("lib-rescan", "Rescan", false)
                    .on_click(cx.listener(|this, _, _, cx| this.manual_rescan_library(cx))),
            );

        let folder_row = |path: String, color: u32, button: Stateful<Div>| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .py_0p5()
                .text_xs()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(color))
                        .child(path),
                )
                .child(button)
        };
        let folder_button = |id: gpui::ElementId, label: &'static str, hover: u32| {
            div()
                .id(id)
                .flex_none()
                .py_0p5()
                .text_color(rgb(MUTED))
                .cursor_pointer()
                .hover(move |st| st.text_color(rgb(hover)))
                .child(label)
        };
        let folder_list =
            div()
                .flex()
                .flex_col()
                .children(self.library_store.folders.iter().cloned().enumerate().map(
                    |(i, folder)| {
                        let path = folder.display().to_string();
                        let remove =
                            folder_button(("remove-lib-folder", i).into(), "Remove", ERROR)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.remove_library_folder(&folder, cx);
                                }));
                        folder_row(path, TEXT, remove)
                    },
                ))
                // The usual Music folder is one click away until it's added.
                .children(default_music.map(|folder| {
                    let path = format!("{} isn't included", folder.display());
                    let add = folder_button("lib-add-default-music".into(), "Add", TEXT).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.add_library_folder(folder.clone(), cx);
                        }),
                    );
                    folder_row(path, MUTED, add)
                }));
        // ---- playback ----
        let waveform_bar = toggle("waveform-seekbar", s.waveform_seekbar).on_click(cx.listener(
            |this, _, _, cx| this.change(|s| s.waveform_seekbar = !s.waveform_seekbar, cx),
        ));
        let restore =
            toggle("restore", s.restore_playlist).on_click(cx.listener(|this, _, _, cx| {
                this.change(|s| s.restore_playlist = !s.restore_playlist, cx);
            }));
        let level = s.normalize.then_some(s.normalize_level);
        let levels = std::iter::once(None).chain(LoudnessLevel::ALL.map(Some));
        let label = |choice: Option<LoudnessLevel>| choice.map_or("Off", LoudnessLevel::label);
        let normalize = self.render_dropdown(
            Dropdown::Loudness,
            label(level),
            levels.map(|choice| (label(choice), choice == level, choice)),
            |this, &choice, cx| {
                this.change(
                    |s| {
                        s.normalize = choice.is_some();
                        s.normalize_level = choice.unwrap_or(s.normalize_level);
                    },
                    cx,
                );
            },
            cx,
        );
        let song_volumes = s.normalize.then(|| {
            let progress = self
                .measuring_loudness
                .then(|| (self.measured_songs(), self.library_tracks.len()));
            let button = if self.measuring_loudness && !self.loudness_stale.is_empty() {
                pill("loudness-cancel", "Cancel", false)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_loudness_resync(cx)))
            } else {
                pill("loudness-resync", "Resync", false)
                    .on_click(cx.listener(|this, _, _, cx| this.resync_loudness(cx)))
            };
            let note = progress.map(|(done, total)| format!("{done} of {total} songs measured"));
            div()
                .child(row_with_note("Song volumes", note, button))
                .children(progress.map(|(done, total)| progress_bar(done, total)))
        });
        let crossfade = stepper(
            ("crossfade-shorter", |s: &mut Settings| {
                s.crossfade_secs = (s.crossfade_secs - CROSSFADE_STEP).max(0.);
            }),
            ("crossfade-longer", |s: &mut Settings| {
                s.crossfade_secs = (s.crossfade_secs + CROSSFADE_STEP).min(CROSSFADE_MAX);
            }),
            if s.crossfade_secs > 0. {
                format!("{:.1} s", s.crossfade_secs)
            } else {
                "Off".to_string()
            },
            true,
            cx,
        );

        let device = s.output_device.as_deref();
        let devices = std::iter::once(None).chain(self.output_devices.iter().cloned().map(Some));
        let device_dropdown = self.render_dropdown(
            Dropdown::OutputDevice,
            device.unwrap_or(DEFAULT_DEVICE).to_string(),
            devices.map(|choice| {
                let label = choice.as_deref().unwrap_or(DEFAULT_DEVICE).to_string();
                (label, choice.as_deref() == device, choice)
            }),
            |this, choice, cx| this.switch_output_device(choice.clone(), cx),
            cx,
        );
        // ---- lyrics ----
        let karaoke = toggle("karaoke", s.karaoke)
            .on_click(cx.listener(|this, _, _, cx| this.change(|s| s.karaoke = !s.karaoke, cx)));
        let pace = stepper(
            ("pace-slower", |s: &mut Settings| {
                s.karaoke_pace = (s.karaoke_pace * PACE_FACTOR).min(PACE_MAX);
            }),
            ("pace-faster", |s: &mut Settings| {
                s.karaoke_pace = (s.karaoke_pace / PACE_FACTOR).max(PACE_MIN);
            }),
            format!("{:.0} letters/s", 1. / s.karaoke_pace),
            s.karaoke,
            cx,
        );
        let offset = stepper(
            ("offset-later", |s: &mut Settings| {
                s.lyrics_offset_ms = (s.lyrics_offset_ms - OFFSET_STEP_MS).max(-OFFSET_LIMIT_MS);
            }),
            ("offset-earlier", |s: &mut Settings| {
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

        // ---- liquid background ----
        let liquid = toggle("liquid", s.liquid)
            .on_click(cx.listener(|this, _, _, cx| this.change(|s| s.liquid = !s.liquid, cx)));
        let liquid_speed = stepper(
            ("liquid-slower", |s: &mut Settings| {
                s.liquid_speed = (s.liquid_speed - LIQUID_SPEED_STEP).max(LIQUID_SPEED_MIN);
            }),
            ("liquid-faster", |s: &mut Settings| {
                s.liquid_speed = (s.liquid_speed + LIQUID_SPEED_STEP).min(LIQUID_SPEED_MAX);
            }),
            format!("{}%", s.liquid_speed),
            true,
            cx,
        );
        let liquid_fps = div()
            .flex()
            .gap_1()
            .children(LIQUID_FPS.into_iter().enumerate().map(|(i, fps)| {
                let label = match fps {
                    0 => "Unlimited".to_string(),
                    fps => fps.to_string(),
                };
                pill(("liquid-fps", i), label, fps == s.liquid_fps).on_click(
                    cx.listener(move |this, _, _, cx| this.change(|s| s.liquid_fps = fps, cx)),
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

        let swatches = div()
            .flex()
            .items_center()
            .gap_2()
            .children(Accent::ALL.into_iter().enumerate().map(|(i, accent)| {
                let selected = accent == s.accent;
                div()
                    .id(("accent", i))
                    .size(px(scaled(30.)))
                    .rounded(px(CORNER))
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
                    .h(px(scaled(30.)))
                    .px_2p5()
                    .rounded(px(CORNER))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .text_color(rgb(TEXT))
                    .bg(rgb(BUTTON))
                    .hover(|st| st.bg(rgb(BUTTON_HOVER)))
                    .border_2()
                    .border_color(if custom_selected || accent_picker_open {
                        Hsla::from(rgb(0xffffff))
                    } else {
                        with_alpha(0xffffff, 0.)
                    })
                    .child(
                        div()
                            .size(px(scaled(12.)))
                            .rounded(px(CORNER))
                            .bg(rgb(custom_rgb)),
                    )
                    .child("Custom")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_color_picker(ColorPickerTarget::Accent, custom_rgb, cx);
                    })),
            );

        let accent_picker = self.render_color_picker(ColorPickerTarget::Accent, "Custom color", cx);

        let cant_save = crate::storage::app_data_dir().is_none().then(|| {
            div()
                .pt_4()
                .text_xs()
                .text_color(rgb(ERROR))
                .child("Settings can't be saved on this computer.")
        });
        let card = div()
            .id("settings-card")
            .occlude()
            .w(px(scaled(620.)))
            .max_w(relative(0.94))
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
            .rounded(px(CORNER))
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
                    if this.open_dropdown.take().is_some() {
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            )
            .child(title_bar)
            .child(section("Library"))
            .child(row_with_note(
                "Music folders",
                Some(format_count(self.library_tracks.len(), "song")),
                library_actions,
            ))
            .child(folder_list)
            .child(section("Playback"))
            .child(row("Reopen last queue", restore))
            .child(row("Even out volume", normalize))
            .children(song_volumes)
            .child(row("Crossfade", crossfade))
            .child(row("Output device", device_dropdown))
            .child(section("Lyrics"))
            .child(row("Karaoke wipe", karaoke))
            .child(row("Wipe speed", pace))
            .child(row("Timing offset", offset))
            .child(row("Text size", sizes))
            .child(section("Liquid background"))
            .child(row("Show on lyrics page", liquid))
            .child(row("Speed", liquid_speed))
            .child(row("Max frame rate", liquid_fps))
            .child(section("Appearance"))
            .child(row("Accent color", swatches))
            .children(accent_picker.map(|p| div().pt_1().child(p)))
            .child(row("Waveform seek bar", waveform_bar))
            .children(cant_save);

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

    /// A button showing the `current` choice that opens a list of all `options`:
    /// the label of each, whether it is the current one, and what `pick` gets.
    fn render_dropdown<T: 'static, L: Into<SharedString>>(
        &self,
        which: Dropdown,
        current: L,
        options: impl Iterator<Item = (L, bool, T)>,
        pick: fn(&mut Self, &T, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = palette();
        let open = self.open_dropdown == Some(which);
        let menu = open.then(|| {
            let rows = options.enumerate().map(|(i, (label, selected, choice))| {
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
                            d.hover(|st| st.bg(rgb(BUTTON_HOVER)))
                        }
                    })
                    .child(div().min_w_0().truncate().child(label.into()))
                    .when(selected, |d| {
                        d.child(div().flex_none().text_color(rgb(p.accent)).child("✓"))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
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
            .child(
                div()
                    .flex_none()
                    .text_color(rgb(MUTED))
                    .child(if open { "▴" } else { "▾" }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_dropdown = (this.open_dropdown != Some(which)).then_some(which);
                if this.open_dropdown == Some(Dropdown::OutputDevice) {
                    this.output_devices = engine::list_output_devices();
                }
                cx.notify();
            }));
        div()
            .id(which.id())
            .relative()
            .w(px(scaled(260.)))
            .child(trigger)
            .children(menu)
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
fn row_with_note(label: &'static str, note: Option<String>, control: impl IntoElement) -> Div {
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

/// How far along something is.
fn progress_bar(done: usize, total: usize) -> Div {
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

type Step = (&'static str, fn(&mut Settings));

/// [−] value [+], greyed out and inert when not enabled. Every one is the same
/// width, so they line up down the dialog.
fn stepper(
    less: Step,
    more: Step,
    value: String,
    enabled: bool,
    cx: &mut Context<MusicPlayer>,
) -> Div {
    let button = |(id, apply): Step, label: &'static str, cx: &mut Context<MusicPlayer>| {
        pill(id, label, false)
            .w(px(scaled(44.)))
            .when(enabled, |d| {
                d.on_click(cx.listener(move |this, _, _, cx| this.change(apply, cx)))
            })
    };
    div()
        .flex()
        .items_center()
        .gap_1()
        .when(!enabled, |d| d.opacity(0.4))
        .child(button(less, "\u{2212}", cx))
        .child(
            div()
                .w(px(scaled(116.)))
                .whitespace_nowrap()
                .flex()
                .justify_center()
                .text_sm()
                .text_color(rgb(MUTED))
                .child(value),
        )
        .child(button(more, "+", cx))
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
