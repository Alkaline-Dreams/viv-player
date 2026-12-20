//! Keeping the lyrics in time with the song.

use std::time::{Duration, Instant};

use gpui::{Context, Pixels, Point, Size, WeakEntity, Window};

use crate::{
    app::{MusicPlayer, state::NavView},
    audio::{engine::AudioEngine, spectrum::BANDS},
    lyrics::{Lyrics, backdrop::LyricsBackdrop, sweep},
    settings::{BackgroundStyle, palette},
};

pub(crate) fn shift(d: Duration, ms: i32) -> Duration {
    let delta = Duration::from_millis(ms.unsigned_abs() as u64);
    if ms >= 0 {
        d + delta
    } else {
        d.saturating_sub(delta)
    }
}

/// It stays for a while after the pointer moves, then fade out.
fn button_opacity(still_for: Duration) -> f32 {
    const STAY: f32 = 2.5;
    const FADE: f32 = 0.4;
    (1. - (still_for.as_secs_f32() - STAY) / FADE).clamp(0., 1.)
}

/// What the last frame with lyrics was laid out for.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct LyricsFrame {
    view: Size<Pixels>,
    lines: Size<Pixels>,
    leave_button: f32,
}

impl MusicPlayer {
    pub(crate) fn lyrics(&self) -> Option<&Lyrics> {
        self.meta.as_ref()?.lyrics.as_ref().map(|l| &l.lyrics)
    }

    /// Lyrics are on screen, as a page or full screen.
    pub(crate) fn lyrics_showing(&self) -> bool {
        self.nav == NavView::Lyrics || self.full_view.open
    }

    /// Change the background's colors, to the accent color's if there are none.
    pub(crate) fn change_backdrop(&mut self, next: Option<LyricsBackdrop>) {
        let next = next.unwrap_or_else(|| LyricsBackdrop::from_accent(palette().accent));
        if self.lyrics_showing() {
            self.lyrics_bg.set_backdrop(next);
        } else {
            self.lyrics_bg.jump_to(next);
        }
    }

    pub(crate) fn toggle_full_view(&mut self, cx: &mut Context<Self>) {
        self.full_view.open = !self.full_view.open;
        self.full_view.pointer = None;
        self.shown_song = None;
        self.song_wait = None;
        self.context_menu = None;
        self.lyrics_sync_open = false;
        self.update_lyric_line();
        self.lyrics_anim.snap_next_frame();
        cx.notify();
    }

    /// Show the button to leave full screen again if the pointer really moved.
    pub(crate) fn note_pointer(&mut self, at: Point<Pixels>) {
        if self.full_view.pointer.is_none_or(|(was, _)| was != at) {
            self.full_view.pointer = Some((at, Instant::now()));
        }
    }

    /// How visible the button to leave full screen is, from 0 to 1.
    pub(crate) fn leave_button_opacity(&self) -> f32 {
        match self.full_view.pointer {
            _ if self.dragging.is_some() => 1.,
            Some((_, moved)) => button_opacity(moved.elapsed()),
            None => 0.,
        }
    }

    pub(crate) fn toggle_lyrics(&mut self, cx: &mut Context<Self>) {
        if self.nav == NavView::Lyrics && !self.full_view.open {
            let back = self.last_non_lyrics_view.clone();
            self.navigate(back, cx);
        } else {
            self.navigate(NavView::Lyrics, cx);
        }
    }

    /// Change to the next style of moving background, where one is on screen. If
    /// it's turned off on the page, turn it on.
    pub(crate) fn next_background(&mut self, cx: &mut Context<Self>) {
        if !self.lyrics_showing() {
            return;
        }
        if self.settings.liquid || self.full_view.open {
            self.change(|s| s.background = s.background.next(), cx);
        } else {
            self.change(|s| s.liquid = true, cx);
        }
    }

    pub(crate) fn toggle_queue(&mut self, cx: &mut Context<Self>) {
        if self.nav == NavView::Queue && !self.full_view.open {
            self.navigate(NavView::Songs, cx);
        } else {
            self.navigate(NavView::Queue, cx);
        }
    }

    pub(crate) fn update_lyric_line(&mut self) {
        let pos = self.lyrics_position();
        let (line, count) = match self.lyrics() {
            Some(l @ Lyrics::Synced(lines)) => (l.line_at(pos), lines.len()),
            _ => (None, 0),
        };
        self.lyrics_anim.set_line(line, count);
    }

    pub(crate) fn live_position(&self) -> Duration {
        match &self.engine {
            Some(engine) if self.is_playing() => engine.position(),
            _ => self.position,
        }
    }

    fn lyrics_position(&self) -> Duration {
        shift(
            self.live_position(),
            self.lyrics_sync().offset(&self.settings),
        )
    }

    pub(crate) fn current_sweep(&self) -> Option<f32> {
        let sync = self.lyrics_sync();
        if !sync.karaoke(&self.settings) {
            return None;
        }
        let Some(Lyrics::Synced(lines)) = self.lyrics() else {
            return None;
        };
        let ix = self.lyrics_anim.current()?;
        let line = lines.get(ix)?;
        let next = lines.get(ix + 1).map(|l| l.time).or(self.duration);
        let chars = line.text.chars().count();
        Some(sweep::progress(
            self.lyrics_position(),
            line.time,
            next,
            chars,
            sync.pace(&self.settings),
        ))
    }

    /// Move the background on, when it's time for its next frame. Called as
    /// it's drawn, under the rest of the window, which needn't be drawn again
    /// for it.
    pub(crate) fn step_backdrop(&mut self, window: &mut Window) {
        if !self.lyrics_showing() {
            if let Some(image) = self.lyrics_bg.pause() {
                let _ = window.drop_image(image);
            }
            return;
        }
        self.lyrics_bg.sync_accent_fallback(palette().accent);
        let pace = self.settings.liquid_speed as f32 / 100.;
        // Full screen always has it.
        let liquid = self.settings.liquid || self.full_view.open;
        let switched = self.lyrics_bg.set_liquid(liquid, pace);
        let now = Instant::now();
        if switched || self.liquid_pacer.due(now) {
            let interval = self.settings.liquid_interval();
            self.liquid_pacer.drew(now, interval);
            let style = self.settings.background;
            let bands = self.music_levels(liquid && style != BackgroundStyle::Liquid);
            self.lyrics_bg.set_scene(style, bands);
            let scale = window.scale_factor();
            if let Some(retired) = self.lyrics_bg.step(self.is_playing(), scale) {
                let _ = window.drop_image(retired);
            }
        }
    }

    /// Have the background drawn again, without the rest of the window.
    fn redraw_backdrop(&self, cx: &mut Context<Self>) {
        match self.backdrop_layer.as_ref().and_then(WeakEntity::upgrade) {
            Some(layer) => layer.update(cx, |_, cx| cx.notify()),
            None => cx.notify(),
        }
    }

    pub(crate) fn step_lyrics(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.lyrics_showing() {
            return;
        }
        if self.is_playing() {
            self.update_lyric_line();
        }
        if self.lyrics_anim.step() {
            self.lyrics_smooth.sync();
        }
        #[cfg(windows)]
        if self.full_view.open
            && self.leave_button_opacity() == 0.
            && !self.dialog_open()
            && !self.show_settings
            && window.is_window_active()
            && window.is_window_hovered()
        {
            // Windows shows it again by itself when it moves.
            // SAFETY: no cursor is a valid cursor, and this is the window's thread.
            unsafe { windows::Win32::UI::WindowsAndMessaging::SetCursor(None) };
        }
        self.lyrics_frame = self.lyrics_frame_now();
        if self.lyrics_moving() {
            window.request_animation_frame();
        } else {
            self.await_lyrics_frame(window, cx);
        }
    }

    /// How loud the playing song is from bass to treble, if that's `needed`.
    fn music_levels(&mut self, needed: bool) -> [f32; BANDS] {
        if !needed {
            return [0.; BANDS];
        }
        let playing = self.engine.as_ref().filter(|_| self.is_playing());
        let levels = playing.map(AudioEngine::levels);
        self.spectrum.listen(levels.as_ref().map(|l| &l.tap))
    }

    /// Something on the page moves quickly enough to need every frame. The
    /// background doesn't: it has a frame rate of its own.
    fn lyrics_moving(&self) -> bool {
        self.lyrics_anim.moving()
            || self.song_wait.is_some()
            || self.is_playing() && self.current_sweep().is_some_and(|p| p > 0. && p < 1.)
    }

    fn lyrics_frame_now(&self) -> LyricsFrame {
        LyricsFrame {
            view: self.lyrics_bg.view_size(),
            lines: self.lyrics_anim.scroll.bounds().size,
            leave_button: if self.full_view.open {
                self.leave_button_opacity()
            } else {
                0.
            },
        }
    }

    /// Look again each time the monitor refreshes, and only redraw once there
    /// is something new to show.
    fn await_lyrics_frame(&mut self, window: &Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.awaiting_lyrics_frame, true) {
            return;
        }
        let this = cx.weak_entity();
        window.on_next_frame(move |window, cx| {
            this.update(cx, |this, cx| {
                this.awaiting_lyrics_frame = false;
                if !this.lyrics_showing() {
                    return;
                }
                if this.is_playing() {
                    this.update_lyric_line();
                }
                let background = this.lyrics_bg.moving();
                if this.lyrics_moving() || this.lyrics_frame != this.lyrics_frame_now() {
                    cx.notify();
                    return;
                }
                if background && this.liquid_pacer.due(Instant::now()) {
                    this.redraw_backdrop(cx);
                }
                if background || this.is_playing() || this.full_view.open {
                    this.await_lyrics_frame(window, cx);
                }
            })
            .ok();
        });
    }

    pub(crate) fn seek_to_lyric(&mut self, time: Duration, cx: &mut Context<Self>) {
        if !self.active {
            let Some(ix) = self.current else { return };
            self.play_index(ix, cx);
            if !self.active {
                return;
            }
        }
        self.seek_to(shift(time, -self.lyrics_sync().offset(&self.settings)), cx);
        if let Some(engine) = &self.engine
            && engine.is_paused()
        {
            engine.play();
        }
        self.update_lyric_line();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_leave_button_stays_then_fades_out() {
        let at = |ms| button_opacity(Duration::from_millis(ms));
        assert_eq!((at(0), at(2400), at(3000)), (1., 1., 0.));
        assert!((0.1..0.9).contains(&at(2700)));
    }
}
