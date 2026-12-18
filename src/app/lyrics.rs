//! Keeping the lyrics in time with the song.

use std::time::Duration;

use gpui::{Context, Window};

use crate::{
    app::MusicPlayer,
    lyrics::{Lyrics, sweep},
    settings::palette,
    ui::views::NavView,
};

pub(crate) fn shift(d: Duration, ms: i32) -> Duration {
    let delta = Duration::from_millis(ms.unsigned_abs() as u64);
    if ms >= 0 {
        d + delta
    } else {
        d.saturating_sub(delta)
    }
}

impl MusicPlayer {
    pub(crate) fn lyrics(&self) -> Option<&Lyrics> {
        self.meta.as_ref()?.lyrics.as_ref().map(|l| &l.lyrics)
    }

    pub(crate) fn toggle_lyrics(&mut self, cx: &mut Context<Self>) {
        if self.nav == NavView::Lyrics {
            let back = self.last_non_lyrics_view.clone();
            self.navigate(back, cx);
        } else {
            self.navigate(NavView::Lyrics, cx);
        }
    }

    pub(crate) fn toggle_queue(&mut self, cx: &mut Context<Self>) {
        if self.nav == NavView::Queue {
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

    pub(crate) fn step_lyrics(&mut self, window: &mut Window) {
        if self.nav != NavView::Lyrics {
            self.lyrics_bg.pause_clock();
            return;
        }
        self.lyrics_bg.sync_accent_fallback(palette().accent);
        for retired in self.lyrics_bg.step(self.is_playing()) {
            let _ = window.drop_image(retired);
        }
        if self.is_playing() {
            self.update_lyric_line();
        }
        let step = self.lyrics_anim.step();
        if step.scrolled {
            self.lyrics_smooth.sync();
        }
        let sweeping = self.is_playing() && self.current_sweep().is_some_and(|p| p < 1.);
        // Keep the blurred album-art background drifting smoothly while the
        // Lyrics view is open (full speed when playing, gentle ambient drift
        // when paused).
        let bg_moving = self.lyrics_bg.is_animating();
        if step.busy || sweeping || bg_moving {
            window.request_animation_frame();
        }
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
