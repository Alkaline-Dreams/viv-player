//! The Settings panel: a card over a dimmed window, or a page of its own on a
//! phone. Changes apply at once; the player saves them to disk on its next tick.

use gpui::{
    AnyElement, Context, Div, Hsla, MouseButton, Stateful, div, prelude::*, px, relative, rgb,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ActiveInput, ScrollTarget},
    },
    audio::{engine, loudness::LoudnessLevel},
    format::{format_count, format_number},
    library,
    lyrics::online,
    settings::{
        self, Accent, BackgroundStyle, CROSSFADE_MAX, CROSSFADE_STEP, LIQUID_FPS, LIQUID_SPEED_MAX,
        LIQUID_SPEED_MIN, LIQUID_SPEED_STEP, LyricsLookup, LyricsSize, OFFSET_LIMIT_MS,
        OFFSET_STEP_MS, PACE_MAX, PACE_MIN, Settings,
    },
    theme::{BUTTON, BUTTON_HOVER, CORNER, ERROR, LINE_ALPHA, MUTED, TEXT, scaled, with_alpha},
    ui::{
        color_picker::ColorPickerTarget,
        controls::{
            close_btn, dialog_backdrop, dialog_card, pill, progress_bar, row, row_stacked,
            row_with_note, section, stepper, toggle,
        },
        credits::credit_count,
        dialogs::Dialog,
        icons::Icon,
        widgets::icon_button,
    },
};

/// Each Slower/Faster click changes the karaoke pace by this factor.
pub(crate) const PACE_FACTOR: f32 = 1.12;

const DEFAULT_DEVICE: &str = "System default";

impl MusicPlayer {
    pub(crate) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.dismiss(Dialog::TrackInfo);
        self.output_devices = engine::list_output_devices();
        self.default_music_folder = library::default_music_folder();
        self.online_lyrics = online::count();
        self.confirm_lyrics_purge = false;
        self.count_saved_plays(cx);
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
        if self.dismiss(Dialog::Settings) {
            self.dismiss(Dialog::Credits);
            self.open_dropdown = None;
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
        let old_waveform = self.settings.waveform_seekbar;
        let old_lookup = self.settings.lyrics_lookup;
        let old_history = self.settings.play_history;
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
        if self.settings.waveform_seekbar && !old_waveform {
            self.ensure_waveform(cx);
        }
        if self.settings.lyrics_lookup != old_lookup {
            self.find_missing_lyrics(cx);
        }
        if self.settings.play_history != old_history {
            self.history_switched(cx);
        }
        cx.notify();
    }

    pub(crate) fn render_settings(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.show_settings {
            return None;
        }
        let s = &self.settings;

        let full_page = cfg!(target_os = "android");
        let title = div()
            .text_lg()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .child("Settings");
        let title_bar = if full_page {
            // Like the bar above the other pages.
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
                    icon_button("settings-back", Icon::ChevronLeft, 34., 20., TEXT)
                        .relative()
                        .top(px(1.))
                        .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx))),
                )
                .child(title)
        } else {
            div()
                .flex()
                .items_center()
                .justify_between()
                .pb_2()
                .child(title)
                .child(
                    close_btn("settings-close", 30.)
                        .mr(px(scaled(-7.)))
                        .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx))),
                )
        };

        // ---- library ----
        let default_music = self
            .default_music_folder
            .as_ref()
            .filter(|dir| !self.library_store.folders.contains(*dir))
            .cloned();
        let library_actions = div()
            .flex()
            .flex_wrap()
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
        #[cfg(not(target_os = "android"))]
        let file_access: Option<Div> = None;
        #[cfg(target_os = "android")]
        let file_access = {
            use crate::android::files::{self, Access};
            (self.file_access != Access::All).then(|| {
                row_with_note(
                    "Access to all files",
                    Some("For lyrics files and saving tags".to_string()),
                    pill("allow-all-files", "Allow", false).on_click(|_, _, _| files::ask()),
                )
            })
        };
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
            "loudness-dropdown",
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
            |_| {},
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
        let crossfade = setting_stepper(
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
            "audio-dev-dropdown",
            device.unwrap_or(DEFAULT_DEVICE).to_string(),
            devices.map(|choice| {
                let label = choice.as_deref().unwrap_or(DEFAULT_DEVICE).to_string();
                (label, choice.as_deref() == device, choice)
            }),
            |this, choice, cx| this.switch_output_device(choice.clone(), cx),
            |this| this.output_devices = engine::list_output_devices(),
            cx,
        );
        // ---- lyrics ----
        let karaoke = toggle("karaoke", s.karaoke)
            .on_click(cx.listener(|this, _, _, cx| this.change(|s| s.karaoke = !s.karaoke, cx)));
        let pace = setting_stepper(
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
        let fit = toggle("karaoke-fit", s.karaoke_fit)
            .when(!s.karaoke, |d| d.opacity(0.4))
            .on_click(cx.listener(|this, _, _, cx| {
                this.change(|s| s.karaoke_fit = !s.karaoke_fit, cx);
            }));
        let offset = setting_stepper(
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
        let sizes =
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(LyricsSize::ALL.into_iter().enumerate().map(|(i, size)| {
                    pill(("lyrics-size", i), size.label(), size == s.lyrics_size).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.change(|s| s.lyrics_size = size, cx);
                        }),
                    )
                }));

        let lookups = div().flex().flex_wrap().gap_1().children(
            LyricsLookup::ALL
                .into_iter()
                .enumerate()
                .map(|(i, lookup)| {
                    pill(
                        ("lyrics-lookup", i),
                        lookup.label(),
                        lookup == s.lyrics_lookup,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change(|s| s.lyrics_lookup = lookup, cx);
                    }))
                }),
        );

        let purge = match self.online_lyrics {
            0 => pill("lyrics-purge", "Purge", false)
                .opacity(0.4)
                .cursor_default(),
            _ if self.confirm_lyrics_purge => pill("lyrics-purge", "Delete all?", false)
                .text_color(rgb(ERROR))
                .on_click(cx.listener(|this, _, _, cx| this.purge_online_lyrics(cx))),
            _ => pill("lyrics-purge", "Purge", false)
                .on_click(cx.listener(|this, _, _, cx| this.purge_online_lyrics(cx))),
        };

        // ---- history ----
        let history = toggle("play-history", s.play_history).on_click(
            cx.listener(|this, _, _, cx| this.change(|s| s.play_history = !s.play_history, cx)),
        );
        let clear_history = match self.play_log.total {
            0 => pill("history-clear", "Clear", false)
                .opacity(0.4)
                .cursor_default(),
            _ if self.play_log.confirm_clear => pill("history-clear", "Delete all?", false)
                .text_color(rgb(ERROR))
                .on_click(cx.listener(|this, _, _, cx| this.clear_history(cx))),
            _ => pill("history-clear", "Clear", false)
                .on_click(cx.listener(|this, _, _, cx| this.clear_history(cx))),
        };

        // ---- moving background ----
        let styles = self.render_dropdown(
            "background-dropdown",
            s.background.label(),
            BackgroundStyle::ALL.map(|style| (style.label(), style == s.background, style)),
            |this, &style, cx| this.change(|s| s.background = style, cx),
            |_| {},
            cx,
        );
        let liquid = toggle("liquid", s.liquid)
            .on_click(cx.listener(|this, _, _, cx| this.change(|s| s.liquid = !s.liquid, cx)));
        let liquid_speed = setting_stepper(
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
        let fps_label = |fps: u32| match fps {
            0 => "Unlimited".to_string(),
            fps => format!("{fps} fps"),
        };
        let liquid_fps = self.render_dropdown(
            "liquid-fps-dropdown",
            fps_label(s.liquid_fps),
            LIQUID_FPS.map(|fps| (fps_label(fps), fps == s.liquid_fps, fps)),
            |this, &fps, cx| this.change(|s| s.liquid_fps = fps, cx),
            |_| {},
            cx,
        );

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
            .flex_wrap()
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
        let compact = self.compact_layout();
        let wide_row = |label: &'static str, control: Div| {
            if compact {
                row_stacked(label, None, control)
            } else {
                row(label, control)
            }
        };
        let wide_row_note = |label: &'static str, note: Option<String>, control: Div| {
            if compact {
                row_stacked(label, note, control)
            } else {
                row_with_note(label, note, control)
            }
        };
        let wide_drop = |label: &'static str, control: Stateful<Div>| {
            if compact {
                row_stacked(label, None, control)
            } else {
                row(label, control)
            }
        };
        let (page_bar, card_bar) = if full_page {
            (Some(title_bar), None)
        } else {
            (None, Some(title_bar))
        };
        let options = div()
            .w_full()
            .children(card_bar)
            .child(section("Library"))
            .child(wide_row_note(
                "Music folders",
                Some(format_count(self.library_tracks.len(), "song")),
                library_actions,
            ))
            .child(folder_list)
            .children(file_access)
            .child(section("Playback"))
            .child(row("Reopen last queue", restore))
            .child(wide_drop("Even out volume", normalize))
            .children(song_volumes)
            .child(wide_row("Crossfade", crossfade))
            .child(wide_drop("Output device", device_dropdown))
            .child(section("Lyrics"))
            .child(row("Karaoke wipe", karaoke))
            .child(wide_row("Wipe speed", pace))
            .child(row("Slow down for longer lines", fit))
            .child(wide_row("Timing offset", offset))
            .child(wide_row("Text size", sizes))
            .child(wide_row_note(
                "Find lyrics online",
                Some("Sends song details to lrclib.net".to_string()),
                lookups,
            ))
            .child(row_with_note(
                "Lyrics from LRCLIB",
                Some(format_count(self.online_lyrics, "song")),
                purge,
            ))
            .child(section("History"))
            .child(row("Keep play history", history))
            .child(row_with_note(
                "Saved plays",
                Some(format_number(self.play_log.total)),
                clear_history,
            ))
            .child(section("Moving background"))
            .child(wide_drop("Style", styles))
            .child(row("Show on lyrics page", liquid))
            .child(wide_row("Speed", liquid_speed))
            .child(wide_drop("Max frame rate", liquid_fps))
            .child(section("Appearance"))
            .child(wide_row("Accent color", swatches))
            .children(accent_picker.map(|p| div().pt_1().child(p)))
            .child(row("Waveform seek bar", waveform_bar))
            .child(section("Credits"))
            .child(row_with_note(
                "Third-party licenses",
                Some(format!("{} libraries", credit_count())),
                pill("open-credits", "View", false)
                    .on_click(cx.listener(|this, _, _, cx| this.open_credits(cx))),
            ))
            .children(cant_save);
        let content = div()
            .id("settings-scroll")
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.settings_smooth.handle)
            .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                this.settings_smooth.on_scroll(ev.delta.precise());
                cx.notify();
            }))
            .map(|d| if compact { d.p_4() } else { d.p_5() });

        if let Some(bar) = page_bar {
            // Sideways, the controls stay near their labels.
            let options = options.max_w(px(scaled(620.))).mx_auto();
            let content = content.flex_1().pt_0().child(options);
            let page = div()
                .id("settings-page")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.press_settings(cx);
                        cx.stop_propagation();
                    }),
                )
                .child(bar)
                .child(self.with_scrollbar(content.into_any_element(), ScrollTarget::Settings, cx));
            return Some(self.place_page(Dialog::Settings, page));
        }
        let content = content.child(options);
        let card = dialog_card("settings-card", Self::press_settings, cx)
            .w(px(scaled(620.)))
            .max_w(relative(0.94))
            .max_h(relative(0.9))
            .child(self.scrollbar_frame(content.into_any_element(), ScrollTarget::Settings, cx));

        let backdrop = dialog_backdrop("settings-backdrop", Self::close_settings, cx);
        Some(self.place_dialog(Dialog::Settings, backdrop, card))
    }

    fn press_settings(&mut self, cx: &mut Context<Self>) {
        if self.active_input == Some(ActiveInput::ColorHex) {
            self.active_input = None;
            cx.notify();
        }
        self.close_dropdown(cx);
    }
}
pub(crate) fn offset_label(ms: i32) -> String {
    match ms {
        0 => "In sync".to_string(),
        ms if ms > 0 => format!("{:.1}s earlier", ms as f32 / 1000.),
        ms => format!("{:.1}s later", -ms as f32 / 1000.),
    }
}

type Change = (&'static str, fn(&mut Settings));

/// A [`stepper`] that changes the settings.
fn setting_stepper(
    less: Change,
    more: Change,
    value: String,
    enabled: bool,
    cx: &mut Context<MusicPlayer>,
) -> Div {
    let step = |(id, apply): Change| {
        (
            id,
            move |this: &mut MusicPlayer, cx: &mut Context<MusicPlayer>| this.change(apply, cx),
        )
    };
    stepper(step(less), step(more), value, enabled, cx)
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
