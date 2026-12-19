//! Visual Lyrics Editor: create or edit `.lrc` files with a zoomable waveform
//! playbar, centisecond fine-scrubbing, tap-to-stamp timing, and inline editing.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use gpui::{
    AnyElement, Bounds, ClipboardItem, Context, Corners, Hsla, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Point, ScrollEvent, ScrollHandle, SharedString, Window, canvas,
    deferred, div, fill, point, prelude::*, px, relative, rgb, size,
};

use crate::{
    app::{
        MusicPlayer,
        lyrics::shift,
        state::{ActiveInput, SliderKind},
    },
    lyrics::{self, LoadedLyrics, LyricLine, Lyrics, format_lrc_time, format_precise_time},
    settings::palette,
    theme::{
        BG, BUTTON, BUTTON_HOVER, CORNER, DIM, ERROR, MUTED, PANEL, ROW_HOVER, SELECTED, TEXT,
        TRACK_BG, scaled, with_alpha,
    },
    ui::{
        icons::{Icon, icon},
        settings_view::pill,
        smooth_scroll::SmoothScroll,
        text_edit::{EditOutcome, FieldLayout, TextEdit},
        widgets::{action_btn, fraction_in, name_field, text_btn},
    },
};

const ZOOM_LEVELS: [f32; 4] = [1., 2., 4., 8.];

#[derive(Clone, Debug)]
pub(crate) struct EditableLyric {
    pub(crate) time: Option<Duration>,
    pub(crate) text: String,
}

pub(crate) struct LyricsEditor {
    pub(crate) track_id: u64,
    pub(crate) path: PathBuf,
    pub(crate) title: SharedString,
    pub(crate) artist: Option<SharedString>,
    pub(crate) lines: Vec<EditableLyric>,
    pub(crate) selected: usize,
    pub(crate) editing: Option<(usize, TextEdit, Rc<RefCell<FieldLayout>>)>,
    pub(crate) zoom: f32,
    /// Normalized `[0.0, 1.0 - 1.0/zoom]` start of the visible waveform window.
    pub(crate) view_start: f32,
    pub(crate) wave_bounds: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) hover_frac: Option<f32>,
    pub(crate) scroll: SmoothScroll,
    pub(crate) dirty: bool,
    pub(crate) error: Option<SharedString>,
}

impl LyricsEditor {
    fn span(&self) -> f32 {
        (1. / self.zoom.max(1.)).clamp(0.05, 1.)
    }

    fn clamp_view(&mut self) {
        let max_start = (1. - self.span()).max(0.);
        self.view_start = self.view_start.clamp(0., max_start);
    }

    /// Keep `frac` comfortably inside the zoomed waveform window.
    fn follow_playhead(&mut self, frac: f32) {
        let span = self.span();
        if span >= 0.999 {
            self.view_start = 0.;
            return;
        }
        let margin = span * 0.15;
        if frac < self.view_start + margin {
            self.view_start = frac - margin;
        } else if frac > self.view_start + span - margin {
            self.view_start = frac - (span - margin);
        }
        self.clamp_view();
    }

    fn set_zoom(&mut self, zoom: f32, center_frac: f32) {
        self.zoom = zoom.clamp(1., 8.);
        let span = self.span();
        self.view_start = center_frac - span * 0.5;
        self.clamp_view();
    }

    /// Map a pointer x position inside `wave_bounds` to a song fraction `0..=1`.
    pub(crate) fn frac_at(&self, pos: Point<Pixels>) -> f32 {
        let local = fraction_in(self.wave_bounds.get(), pos);
        (self.view_start + local * self.span()).clamp(0., 1.)
    }

    fn commit_inline_edit(&mut self) {
        if let Some((ix, edit, _)) = self.editing.take()
            && let Some(line) = self.lines.get_mut(ix)
            && line.text != edit.text()
        {
            line.text = edit.text().to_string();
            self.dirty = true;
        }
    }

    fn begin_inline_edit(&mut self, ix: usize) {
        self.commit_inline_edit();
        let Some(line) = self.lines.get(ix) else {
            return;
        };
        self.selected = ix;
        let mut edit = TextEdit::new_selected(&line.text, 240);
        edit.set_cursor(line.text.len(), false);
        self.editing = Some((ix, edit, Rc::new(RefCell::new(FieldLayout::default()))));
    }

    fn synced_lines(&self) -> Vec<LyricLine> {
        let mut out: Vec<LyricLine> = self
            .lines
            .iter()
            .filter_map(|l| {
                Some(LyricLine {
                    time: l.time?,
                    text: l.text.clone(),
                })
            })
            .collect();
        out.sort_by_key(|l| l.time);
        out
    }
}

impl MusicPlayer {
    pub(crate) fn open_lyrics_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(track) = self.current.and_then(|ix| self.tracks.get(ix)).cloned() else {
            return;
        };
        self.context_menu = None;
        self.info_modal = None;
        self.lyrics_sync_open = false;
        window.focus(&self.focus_handle, cx);

        let lines: Vec<EditableLyric> = match self.lyrics() {
            Some(Lyrics::Synced(synced)) if !synced.is_empty() => synced
                .iter()
                .map(|l| EditableLyric {
                    time: Some(l.time),
                    text: l.text.clone(),
                })
                .collect(),
            Some(Lyrics::Plain(plain)) if !plain.is_empty() => plain
                .iter()
                .map(|text| EditableLyric {
                    time: None,
                    text: text.clone(),
                })
                .collect(),
            _ => vec![EditableLyric {
                time: Some(Duration::ZERO),
                text: String::new(),
            }],
        };

        self.lyrics_editor = Some(LyricsEditor {
            track_id: track.id,
            path: track.path,
            title: track.title,
            artist: track.artist,
            lines,
            selected: 0,
            editing: None,
            zoom: 1.,
            view_start: 0.,
            wave_bounds: Rc::new(Cell::new(Bounds::default())),
            hover_frac: None,
            scroll: SmoothScroll::new(ScrollHandle::new()),
            dirty: false,
            error: None,
        });
        cx.notify();
    }

    pub(crate) fn close_lyrics_editor(&mut self, cx: &mut Context<Self>) {
        if self.active_input == Some(ActiveInput::LyricLine) {
            self.active_input = None;
        }
        if self.lyrics_editor.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn scrub_lyrics_waveform(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(duration) = self.duration else {
            return;
        };
        let Some(frac) = self.lyrics_editor.as_ref().map(|ed| ed.frac_at(pos)) else {
            return;
        };
        let target = duration.mul_f32(frac);
        self.seek_to(target, cx);
    }

    pub(crate) fn update_lyrics_waveform_hover(
        &mut self,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let Some(ed) = &mut self.lyrics_editor else {
            return;
        };
        let bounds = ed.wave_bounds.get();
        let next = bounds.contains(&pos).then(|| ed.frac_at(pos));
        if next != ed.hover_frac {
            ed.hover_frac = next;
            cx.notify();
        }
    }

    /// Fine-scrub by `delta_ms` (e.g. -50, -250, -1000, +50, +250, +1000 ms).
    fn fine_scrub_ms(&mut self, delta_ms: i32, cx: &mut Context<Self>) {
        if !self.can_seek() {
            return;
        }
        let target = shift(self.live_position(), delta_ms);
        let clamped = match self.duration {
            Some(d) if d > Duration::from_millis(50) => target.min(d - Duration::from_millis(20)),
            _ => target,
        };
        self.seek_to(clamped, cx);
    }

    /// Stamp the selected lyric line with the current playhead time and advance.
    fn stamp_selected_lyric(&mut self, cx: &mut Context<Self>) {
        let pos = self.live_position();
        let Some(ed) = &mut self.lyrics_editor else {
            return;
        };
        ed.commit_inline_edit();
        if self.active_input == Some(ActiveInput::LyricLine) {
            self.active_input = None;
        }
        if let Some(line) = ed.lines.get_mut(ed.selected) {
            line.time = Some(pos);
            ed.dirty = true;
            if ed.selected + 1 < ed.lines.len() {
                ed.selected += 1;
            }
        }
        cx.notify();
    }

    fn paste_lyrics_from_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        let parsed_lines: Vec<EditableLyric> = match lyrics::parse(&text) {
            Some(Lyrics::Synced(synced)) => synced
                .into_iter()
                .map(|l| EditableLyric {
                    time: Some(l.time),
                    text: l.text,
                })
                .collect(),
            Some(Lyrics::Plain(plain)) => plain
                .into_iter()
                .map(|t| EditableLyric {
                    time: None,
                    text: t,
                })
                .collect(),
            None => return,
        };
        if parsed_lines.is_empty() {
            return;
        }
        let Some(ed) = &mut self.lyrics_editor else {
            return;
        };
        ed.commit_inline_edit();
        if self.active_input == Some(ActiveInput::LyricLine) {
            self.active_input = None;
        }
        let only_empty_placeholder =
            ed.lines.len() == 1 && ed.lines[0].text.trim().is_empty();
        if only_empty_placeholder {
            ed.lines = parsed_lines;
            ed.selected = 0;
        } else {
            ed.lines.extend(parsed_lines);
        }
        ed.dirty = true;
        ed.error = None;
        cx.notify();
    }

    fn save_lyrics_editor(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = &mut self.lyrics_editor else {
            return;
        };
        ed.commit_inline_edit();
        if self.active_input == Some(ActiveInput::LyricLine) {
            self.active_input = None;
        }
        let synced = ed.synced_lines();
        if synced.is_empty() {
            ed.error = Some("Stamp at least one line before saving.".into());
            cx.notify();
            return;
        }
        let track_path = ed.path.clone();
        let track_id = ed.track_id;
        match lyrics::save_lrc(&track_path, &synced) {
            Ok(lrc_path) => {
                self.folder_watcher.clear_pending();
                let source = lrc_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "lyrics.lrc".into());
                let is_current = self
                    .current
                    .and_then(|ix| self.tracks.get(ix))
                    .is_some_and(|t| t.id == track_id);
                if is_current {
                    if let Some(meta) = &mut self.meta {
                        meta.lyrics = Some(LoadedLyrics {
                            lyrics: Lyrics::Synced(synced),
                            source: source.clone(),
                        });
                    }
                    self.shown_song = None;
                    self.lyrics_anim.reset();
                    self.lyrics_smooth.sync();
                    self.update_lyric_line();
                }
                self.lyrics_editor = None;
                self.status = Some(format!("Saved {source}").into());
                cx.notify();
            }
            Err(err) => {
                if let Some(ed) = &mut self.lyrics_editor {
                    ed.error = Some(format!("Couldn't save .lrc: {err}").into());
                }
                cx.notify();
            }
        }
    }

    pub(crate) fn lyrics_editor_key_down(
        &mut self,
        ev: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(ed) = &mut self.lyrics_editor else {
            return false;
        };
        if self.active_input == Some(ActiveInput::LyricLine) {
            if let Some((ix, ref mut edit, _)) = ed.editing {
                match edit.handle_key(&ev.keystroke) {
                    EditOutcome::Commit => {
                        ed.commit_inline_edit();
                        self.active_input = None;
                        if ix + 1 < ed.lines.len() {
                            ed.selected = ix + 1;
                        }
                        cx.notify();
                        return true;
                    }
                    EditOutcome::Cancel => {
                        ed.editing = None;
                        self.active_input = None;
                        cx.notify();
                        return true;
                    }
                    EditOutcome::Copy(text) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        return true;
                    }
                    EditOutcome::Paste => {
                        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                            edit.insert(text.trim());
                            if let Some(line) = ed.lines.get_mut(ix) {
                                line.text = edit.text().to_string();
                                ed.dirty = true;
                            }
                            cx.notify();
                        }
                        return true;
                    }
                    EditOutcome::Changed => {
                        if let Some(line) = ed.lines.get_mut(ix) {
                            line.text = edit.text().to_string();
                            ed.dirty = true;
                        }
                        cx.notify();
                        return true;
                    }
                    EditOutcome::Moved => {
                        cx.notify();
                        return true;
                    }
                    EditOutcome::Ignored => return true,
                }
            }
            self.active_input = None;
        }

        let key = ev.keystroke.key.as_str();
        let mods = &ev.keystroke.modifiers;
        match key {
            "escape" => {
                self.close_lyrics_editor(cx);
                true
            }
            "space" if !mods.control && !mods.alt => {
                self.toggle_play(cx);
                true
            }
            "enter" if !mods.control && !mods.alt => {
                self.stamp_selected_lyric(cx);
                true
            }
            "up" if !mods.control => {
                if let Some(ed) = &mut self.lyrics_editor
                    && ed.selected > 0
                {
                    ed.selected -= 1;
                    cx.notify();
                }
                true
            }
            "down" if !mods.control => {
                if let Some(ed) = &mut self.lyrics_editor
                    && ed.selected + 1 < ed.lines.len()
                {
                    ed.selected += 1;
                    cx.notify();
                }
                true
            }
            "left" => {
                let delta = if mods.shift { -50 } else { -250 };
                self.fine_scrub_ms(delta, cx);
                true
            }
            "right" => {
                let delta = if mods.shift { 50 } else { 250 };
                self.fine_scrub_ms(delta, cx);
                true
            }
            "s" if mods.control => {
                self.save_lyrics_editor(cx);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn step_lyrics_editor(&mut self, window: &mut Window) {
        let playing = self.is_playing();
        let play_frac = if playing
            && let Some(d) = self.duration
            && !d.is_zero()
        {
            Some((self.live_position().as_secs_f32() / d.as_secs_f32()).clamp(0., 1.))
        } else {
            None
        };
        let Some(ed) = &mut self.lyrics_editor else {
            return;
        };
        if ed.scroll.step() {
            window.request_animation_frame();
        }
        if playing {
            if let Some(frac) = play_frac {
                ed.follow_playhead(frac);
            }
            window.request_animation_frame();
        }
    }

    pub(crate) fn render_lyrics_editor(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ed = self.lyrics_editor.as_ref()?;
        let p = palette();
        let pos = self.live_position();
        let duration = self.duration.unwrap_or(Duration::ZERO);
        let play_frac = if !duration.is_zero() {
            (pos.as_secs_f32() / duration.as_secs_f32()).clamp(0., 1.)
        } else {
            0.
        };
        let wf = self
            .waveform
            .as_ref()
            .filter(|(id, _)| *id == ed.track_id)
            .map(|(_, wf)| wf.clone());
        let wf_loading = wf.is_none();
        let markers: Vec<(f32, bool)> = if !duration.is_zero() {
            ed.lines
                .iter()
                .enumerate()
                .filter_map(|(i, l)| {
                    let t = l.time?;
                    Some((
                        (t.as_secs_f32() / duration.as_secs_f32()).clamp(0., 1.),
                        i == ed.selected,
                    ))
                })
                .collect()
        } else {
            Vec::new()
        };

        let view_start = ed.view_start;
        let span = ed.span();
        let view_end = (view_start + span).min(1.);
        let hover_frac = ed.hover_frac;
        let bounds_cell = ed.wave_bounds.clone();
        let wave_h = scaled(96.);

        let waveform_canvas = div()
            .id("lyrics-editor-wave")
            .relative()
            .w_full()
            .h(px(wave_h))
            .rounded(px(CORNER))
            .bg(rgb(BG))
            .border_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .overflow_hidden()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.begin_drag(SliderKind::LyricsWaveform, ev.position, cx);
                }),
            )
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let dy = f32::from(ev.delta.pixel_delta(px(24.)).y);
                let dx = f32::from(ev.delta.pixel_delta(px(24.)).x);
                if let Some(ed) = &mut this.lyrics_editor
                    && ed.zoom > 1.
                {
                    let delta = if dx.abs() > dy.abs() { -dx } else { -dy };
                    ed.view_start += (delta / 400.) * ed.span();
                    ed.clamp_view();
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .child(
                canvas(
                    move |bounds, _, _| bounds_cell.set(bounds),
                    move |bounds, _, window, _| {
                        let w = f32::from(bounds.size.width);
                        let h = f32::from(bounds.size.height);
                        if w <= 2. || h <= 2. {
                            return;
                        }
                        let x0 = f32::from(bounds.origin.x);
                        let y0 = f32::from(bounds.origin.y);
                        let mid_y = y0 + h * 0.5;
                        let max_h = (h - 14.).max(8.);

                        // Center baseline
                        window.paint_quad(fill(
                            Bounds::new(point(px(x0), px(mid_y)), size(px(w), px(1.))),
                            with_alpha(TEXT, 0.08),
                        ));

                        if let Some(wf) = &wf {
                            let step = 3.0_f32;
                            let bar_w = 2.0_f32;
                            let count = ((w / step).floor() as usize).max(1);
                            let played_peak = Hsla::from(rgb(p.accent)).opacity(0.45);
                            let played_rms: Hsla = rgb(p.accent).into();
                            let unplayed_peak = with_alpha(TEXT, 0.16);
                            let unplayed_rms = with_alpha(TEXT, 0.36);
                            for i in 0..count {
                                let t0 = view_start + (i as f32 / count as f32) * span;
                                let t1 = view_start + ((i + 1) as f32 / count as f32) * span;
                                let (peak, rms) = wf.sample_pair(t0, t1);
                                let peak_h = (peak * max_h).max(2.0);
                                let rms_h = (rms * max_h * 0.85).min(peak_h).max(2.0);
                                let cx = (t0 + t1) * 0.5;
                                let bx = x0 + i as f32 * step;
                                let (p_col, r_col) = if cx <= play_frac {
                                    (played_peak, played_rms)
                                } else {
                                    (unplayed_peak, unplayed_rms)
                                };
                                window.paint_quad(
                                    fill(
                                        Bounds::new(
                                            point(px(bx), px(mid_y - peak_h * 0.5)),
                                            size(px(bar_w), px(peak_h)),
                                        ),
                                        p_col,
                                    )
                                    .corner_radii(Corners::all(px(1.))),
                                );
                                window.paint_quad(
                                    fill(
                                        Bounds::new(
                                            point(px(bx), px(mid_y - rms_h * 0.5)),
                                            size(px(bar_w), px(rms_h)),
                                        ),
                                        r_col,
                                    )
                                    .corner_radii(Corners::all(px(1.))),
                                );
                            }
                        }

                        // Lyric timestamp markers
                        for &(mf, is_sel) in &markers {
                            if mf < view_start || mf > view_end {
                                continue;
                            }
                            let mx = x0 + ((mf - view_start) / span) * w;
                            let col = if is_sel {
                                Hsla::from(rgb(p.hover))
                            } else {
                                with_alpha(TEXT, 0.45)
                            };
                            let mw = if is_sel { 2.0 } else { 1.0 };
                            window.paint_quad(fill(
                                Bounds::new(point(px(mx - mw * 0.5), px(y0)), size(px(mw), px(h))),
                                col,
                            ));
                            if is_sel {
                                window.paint_quad(
                                    fill(
                                        Bounds::new(
                                            point(px(mx - 4.), px(y0 + 1.)),
                                            size(px(8.), px(5.)),
                                        ),
                                        col,
                                    )
                                    .corner_radii(Corners::all(px(2.))),
                                );
                            }
                        }

                        // Hover cursor hairline
                        if let Some(hf) = hover_frac
                            && hf >= view_start
                            && hf <= view_end
                        {
                            let hx = x0 + ((hf - view_start) / span) * w;
                            window.paint_quad(fill(
                                Bounds::new(point(px(hx), px(y0)), size(px(1.), px(h))),
                                with_alpha(TEXT, 0.4),
                            ));
                        }

                        // Live playhead
                        if play_frac >= view_start && play_frac <= view_end {
                            let px_x = x0 + ((play_frac - view_start) / span) * w;
                            window.paint_quad(fill(
                                Bounds::new(point(px(px_x - 1.), px(y0)), size(px(2.), px(h))),
                                Hsla::from(rgb(TEXT)),
                            ));
                        }
                    },
                )
                .size_full(),
            )
            .when(wf_loading, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child("Analyzing audio waveform…"),
                )
            });

        let scrub_btn = |id: &'static str, label: &'static str, delta_ms: i32| {
            div()
                .id(id)
                .px_2()
                .py_1()
                .rounded(px(CORNER))
                .bg(rgb(BUTTON))
                .hover(|s| s.bg(rgb(BUTTON_HOVER)))
                .cursor_pointer()
                .text_xs()
                .text_color(rgb(TEXT))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.fine_scrub_ms(delta_ms, cx);
                }))
        };
        let zoom_pills = div().flex().items_center().gap_1().children(
            ZOOM_LEVELS.into_iter().enumerate().map(|(i, z)| {
                let active = (ed.zoom - z).abs() < 0.05;
                let label: SharedString = format!("{z:.0}×").into();
                div()
                    .id(("le-zoom", i))
                    .px_2()
                    .py_1()
                    .rounded(px(CORNER))
                    .cursor_pointer()
                    .text_xs()
                    .map(|d| {
                        if active {
                            d.bg(rgb(p.accent)).text_color(rgb(p.on_accent))
                        } else {
                            d.bg(rgb(BUTTON))
                                .text_color(rgb(TEXT))
                                .hover(|s| s.bg(rgb(BUTTON_HOVER)))
                        }
                    })
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let frac = this
                            .duration
                            .filter(|d| !d.is_zero())
                            .map_or(0., |d| {
                                (this.live_position().as_secs_f32() / d.as_secs_f32()).clamp(0., 1.)
                            });
                        if let Some(ed) = &mut this.lyrics_editor {
                            ed.set_zoom(z, frac);
                            cx.notify();
                        }
                    }))
            }),
        );

        let play_icon = if self.is_playing() {
            Icon::Pause
        } else {
            Icon::Play
        };
        let time_readout = if let Some(hf) = ed.hover_frac
            && !duration.is_zero()
        {
            format!(
                "{}  (cursor {})",
                format_precise_time(pos),
                format_precise_time(duration.mul_f32(hf))
            )
        } else {
            format!(
                "{} / {}",
                format_precise_time(pos),
                format_precise_time(duration)
            )
        };

        let transport_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .py_2()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .id("le-play")
                            .size(px(scaled(28.)))
                            .rounded(px(CORNER))
                            .bg(rgb(p.accent))
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon(play_icon, 13., p.on_accent))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_play(cx))),
                    )
                    .child(scrub_btn("le-m1000", "−1s", -1000))
                    .child(scrub_btn("le-m250", "−0.25", -250))
                    .child(scrub_btn("le-m50", "−0.05", -50))
                    .child(
                        div()
                            .px_1p5()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(TEXT))
                            .child(time_readout),
                    )
                    .child(scrub_btn("le-p50", "+0.05", 50))
                    .child(scrub_btn("le-p250", "+0.25", 250))
                    .child(scrub_btn("le-p1000", "+1s", 1000)),
            )
            .child(zoom_pills);

        let action_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .pb_2()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5()
                    .child(
                        action_btn("le-stamp", None, "Stamp here", true)
                            .on_click(cx.listener(|this, _, _, cx| this.stamp_selected_lyric(cx))),
                    )
                    .child(
                        text_btn("le-add-line", "+ Add line").on_click(cx.listener(
                            |this, _, _, cx| {
                                let pos = this.live_position();
                                if let Some(ed) = &mut this.lyrics_editor {
                                    ed.commit_inline_edit();
                                    let insert_at = (ed.selected + 1).min(ed.lines.len());
                                    ed.lines.insert(
                                        insert_at,
                                        EditableLyric {
                                            time: Some(pos),
                                            text: String::new(),
                                        },
                                    );
                                    ed.begin_inline_edit(insert_at);
                                    ed.dirty = true;
                                    this.active_input = Some(ActiveInput::LyricLine);
                                    cx.notify();
                                }
                            },
                        )),
                    )
                    .child(text_btn("le-paste", "Paste lyrics").on_click(
                        cx.listener(|this, _, _, cx| this.paste_lyrics_from_clipboard(cx)),
                    ))
                    .child(text_btn("le-sort", "Sort").on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(ed) = &mut this.lyrics_editor {
                                ed.commit_inline_edit();
                                if this.active_input == Some(ActiveInput::LyricLine) {
                                    this.active_input = None;
                                }
                                ed.lines.sort_by_key(|l| l.time.unwrap_or(Duration::MAX));
                                ed.dirty = true;
                                cx.notify();
                            }
                        },
                    ))),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child("Space: play · ←/→: scrub · Enter: stamp"),
            );

        let rows_list = div()
            .id("le-lines")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&ed.scroll.handle)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                if let Some(ed) = &mut this.lyrics_editor {
                    ed.scroll.on_scroll(ev.delta.precise());
                    cx.notify();
                }
            }))
            .rounded(px(CORNER))
            .bg(rgb(BG))
            .border_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .p_1()
            .flex()
            .flex_col()
            .gap_0p5()
            .children(ed.lines.iter().enumerate().map(|(ix, line)| {
                let is_sel = ix == ed.selected;
                let is_editing = self.active_input == Some(ActiveInput::LyricLine)
                    && ed.editing.as_ref().is_some_and(|(eix, _, _)| *eix == ix);
                let ts_label: SharedString = match line.time {
                    Some(t) => format_lrc_time(t).into(),
                    None => "[--:--.--]".into(),
                };
                let jump_time = line.time;
                let text_cell: AnyElement = if is_editing
                    && let Some((_, edit, layout)) = &ed.editing
                {
                    name_field(edit, layout.clone(), p.accent, scaled(20.), true).into_any_element()
                } else {
                    let display = if line.text.is_empty() {
                        "Click to edit line…".to_string()
                    } else {
                        line.text.clone()
                    };
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_sm()
                        .text_color(if line.text.is_empty() {
                            rgb(DIM)
                        } else {
                            rgb(TEXT)
                        })
                        .child(display)
                        .into_any_element()
                };

                div()
                    .id(("le-row", ix))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(CORNER))
                    .map(|d| {
                        if is_sel {
                            d.bg(rgb(SELECTED))
                        } else {
                            d.hover(|s| s.bg(rgb(ROW_HOVER)))
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(ed) = &mut this.lyrics_editor
                            && ed.selected != ix
                        {
                            ed.commit_inline_edit();
                            if this.active_input == Some(ActiveInput::LyricLine) {
                                this.active_input = None;
                            }
                            ed.selected = ix;
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .w(px(scaled(22.)))
                            .flex_none()
                            .text_right()
                            .text_xs()
                            .text_color(rgb(DIM))
                            .child(format!("{}", ix + 1)),
                    )
                    .child(
                        div()
                            .id(("le-ts", ix))
                            .flex_none()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(CORNER))
                            .bg(rgb(BUTTON))
                            .hover(|s| s.bg(rgb(BUTTON_HOVER)))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(if jump_time.is_some() {
                                rgb(p.accent)
                            } else {
                                rgb(MUTED)
                            })
                            .child(ts_label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(t) = jump_time {
                                    this.seek_to(t, cx);
                                }
                                if let Some(ed) = &mut this.lyrics_editor {
                                    ed.selected = ix;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .id(("le-nudge-m", ix))
                            .flex_none()
                            .px_1()
                            .rounded(px(CORNER))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .hover(|s| s.bg(rgb(BUTTON_HOVER)).text_color(rgb(TEXT)))
                            .child("−")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(ed) = &mut this.lyrics_editor
                                    && let Some(l) = ed.lines.get_mut(ix)
                                    && let Some(t) = l.time
                                {
                                    l.time = Some(shift(t, -100));
                                    ed.dirty = true;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .id(("le-nudge-p", ix))
                            .flex_none()
                            .px_1()
                            .rounded(px(CORNER))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .hover(|s| s.bg(rgb(BUTTON_HOVER)).text_color(rgb(TEXT)))
                            .child("+")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(ed) = &mut this.lyrics_editor
                                    && let Some(l) = ed.lines.get_mut(ix)
                                    && let Some(t) = l.time
                                {
                                    l.time = Some(shift(t, 100));
                                    ed.dirty = true;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .id(("le-set-now", ix))
                            .flex_none()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(CORNER))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .hover(|s| s.bg(rgb(BUTTON_HOVER)).text_color(rgb(TEXT)))
                            .child("Now")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let pos = this.live_position();
                                if let Some(ed) = &mut this.lyrics_editor
                                    && let Some(l) = ed.lines.get_mut(ix)
                                {
                                    l.time = Some(pos);
                                    ed.selected = ix;
                                    ed.dirty = true;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .id(("le-text", ix))
                            .flex_1()
                            .min_w_0()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(CORNER))
                            .cursor_text()
                            .when(is_editing, |d| {
                                d.bg(rgb(PANEL))
                                    .border_1()
                                    .border_color(Hsla::from(rgb(p.accent)))
                            })
                            .child(text_cell)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if let Some(ed) = &mut this.lyrics_editor {
                                    let already = this.active_input == Some(ActiveInput::LyricLine)
                                        && ed.editing.as_ref().is_some_and(|(e, _, _)| *e == ix);
                                    if !already {
                                        ed.begin_inline_edit(ix);
                                        this.active_input = Some(ActiveInput::LyricLine);
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    }
                                }
                            })),
                    )
                    .child(
                        div()
                            .id(("le-del", ix))
                            .flex_none()
                            .px_1p5()
                            .rounded(px(CORNER))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .hover(|s| s.bg(rgb(BUTTON_HOVER)).text_color(rgb(ERROR)))
                            .child("×")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(ed) = &mut this.lyrics_editor {
                                    ed.commit_inline_edit();
                                    if this.active_input == Some(ActiveInput::LyricLine) {
                                        this.active_input = None;
                                    }
                                    if ed.lines.len() > 1 {
                                        ed.lines.remove(ix);
                                        ed.selected = ed.selected.min(ed.lines.len() - 1);
                                    } else {
                                        ed.lines[0] = EditableLyric {
                                            time: None,
                                            text: String::new(),
                                        };
                                    }
                                    ed.dirty = true;
                                    cx.notify();
                                }
                            })),
                    )
            }));

        let lrc_name = ed
            .path
            .with_extension("lrc")
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "lyrics.lrc".into());
        let subtitle: SharedString = match &ed.artist {
            Some(a) => format!("{} — {a}", ed.title).into(),
            None => ed.title.clone(),
        };

        let card = div()
            .id("lyrics-editor-card")
            .occlude()
            .overflow_hidden()
            .w(px(scaled(900.)))
            .h(px(scaled(620.)))
            .max_w(relative(0.95))
            .max_h(relative(0.92))
            .flex()
            .flex_col()
            .p_5()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .rounded(px(CORNER))
            .shadow_lg()
            .text_color(rgb(TEXT))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.active_input == Some(ActiveInput::LyricLine) {
                        if let Some(ed) = &mut this.lyrics_editor {
                            ed.commit_inline_edit();
                        }
                        this.active_input = None;
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pb_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child("Lyrics Editor"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .truncate()
                                    .child(subtitle),
                            ),
                    )
                    .child(
                        pill("le-close", "Close", false)
                            .on_click(cx.listener(|this, _, _, cx| this.close_lyrics_editor(cx))),
                    ),
            )
            .child(waveform_canvas)
            .child(transport_row)
            .child(action_row)
            .child(rows_list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .pt_3()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(if ed.error.is_some() {
                                rgb(ERROR)
                            } else {
                                rgb(MUTED)
                            })
                            .child(
                                ed.error
                                    .clone()
                                    .unwrap_or_else(|| format!("Saves to {lrc_name}").into()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                text_btn("le-cancel", "Cancel").on_click(
                                    cx.listener(|this, _, _, cx| this.close_lyrics_editor(cx)),
                                ),
                            )
                            .child(
                                action_btn("le-save", None, "Save .lrc", true).on_click(
                                    cx.listener(|this, _, _, cx| this.save_lyrics_editor(cx)),
                                ),
                            ),
                    ),
            );

        Some(
            deferred(
                div()
                    .id("lyrics-editor-backdrop")
                    .occlude()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(with_alpha(0x000000, 0.6))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.close_lyrics_editor(cx)),
                    )
                    .child(card),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}
