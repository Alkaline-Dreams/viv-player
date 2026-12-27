//! Keeping the lyrics in time with the song.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui::{Context, Pixels, Point, Size, WeakEntity, Window};

use crate::{
    app::{MusicPlayer, state::NavView},
    audio::{engine::AudioEngine, spectrum::BANDS},
    lyrics::{
        self, Detail, LoadedLyrics, Lyrics,
        backdrop::LyricsBackdrop,
        online::{self, Match, Trouble, Wanted},
        swap::{self, Entrance, Start, Swap},
        sweep::{self, Sweep},
    },
    settings::{BackgroundStyle, LyricsLookup, palette},
    ui::player_slide::Slide,
};

pub(crate) fn shift(d: Duration, ms: i32) -> Duration {
    let delta = Duration::from_millis(ms.unsigned_abs() as u64);
    if ms >= 0 {
        d + delta
    } else {
        d.saturating_sub(delta)
    }
}

const BUTTONS_STAY: Duration = Duration::from_millis(2500);
/// How long they take to come back on a phone held sideways.
const BUTTONS_COME: Duration = Duration::from_millis(220);
/// The longest that the second of two taps can take.
const DOUBLE_TAP: Duration = Duration::from_millis(280);

/// They stay for a while after the pointer moves, then fade out.
fn button_opacity(still_for: Duration) -> f32 {
    const FADE: f32 = 0.4;
    (1. - (still_for.as_secs_f32() - BUTTONS_STAY.as_secs_f32()) / FADE).clamp(0., 1.)
}

/// How looking for a song's lyrics online went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lookup {
    Looking,
    NotFound,
    Failed(Trouble),
}

/// Time between frames of the wipe. Its edge is soft, so more wouldn't show.
const WIPE_INTERVAL: Duration = Duration::from_nanos(16_666_666);

/// How long a song has to be the playing one before it's looked up, so that
/// skipping through songs doesn't ask about each.
const LOOKUP_DELAY: Duration = Duration::from_secs(1);

/// What the last frame with lyrics was laid out for.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct LyricsFrame {
    view: Size<Pixels>,
    lines: Size<Pixels>,
    buttons: f32,
}

impl MusicPlayer {
    pub(crate) fn lyrics(&self) -> Option<&Lyrics> {
        self.meta.as_ref()?.lyrics.as_ref().map(|l| &l.lyrics)
    }

    /// How looking up the playing song went, if that was done.
    pub(crate) fn current_lookup(&self) -> Option<Lookup> {
        let track = self.current_track()?;
        self.lyrics_lookup
            .filter(|(id, _)| *id == track.id)
            .map(|(_, lookup)| lookup)
    }

    /// What to look for online for the playing song, if the user wants that and
    /// it hasn't got it.
    fn wanted_lyrics(&self) -> Option<Wanted> {
        let track = self.current_track()?;
        let any = match self.settings.lyrics_lookup {
            LyricsLookup::Off if self.full_view.lyrics_asked != Some(track.id) => return None,
            LyricsLookup::Off | LyricsLookup::Exact => false,
            LyricsLookup::First => true,
        };
        if self.library_store.no_lyrics_lookup.contains(&track.path) {
            return None;
        }
        let least = match &self.meta.as_ref()?.lyrics {
            None => Detail::Plain,
            Some(has) => match has.lyrics.detail() {
                Detail::Plain if !has.is_online() => Detail::Lines,
                Detail::Lines => Detail::Words,
                _ => return None,
            },
        };
        // Synced ones are good already, so only what surely is the same song will
        // do instead.
        let any = any && least != Detail::Words;
        Some(Wanted { any, least })
    }

    /// If the user wants that, look online for lyrics for the playing song.
    pub(crate) fn find_missing_lyrics(&mut self, cx: &mut Context<Self>) {
        let Some(track) = self.current_track() else {
            return;
        };
        let (id, path) = (track.id, track.path.clone());
        if self.wanted_lyrics().is_none() || self.current_lookup() == Some(Lookup::Looking) {
            return;
        }
        self.lyrics_lookup = Some((id, Lookup::Looking));
        let asked = self.full_view.lyrics_asked == Some(id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            if !asked {
                cx.background_executor().timer(LOOKUP_DELAY).await;
            }
            let wanted = this.update(cx, |this, cx| {
                if this.lyrics_lookup != Some((id, Lookup::Looking)) {
                    return None;
                }
                let current = this.current_track().is_some_and(|t| t.id == id);
                let wanted = this.wanted_lyrics().filter(|_| current);
                if wanted.is_none() {
                    this.lyrics_lookup = None;
                    cx.notify();
                }
                wanted
            });
            let Ok(Some(wanted)) = wanted else {
                return;
            };
            let task = cx.background_executor().spawn({
                let path = path.clone();
                async move { online::find(&path, wanted) }
            });
            let found = task.await;
            this.update(cx, |this, cx| {
                // The user may have picked some by now.
                if this.lyrics_lookup != Some((id, Lookup::Looking)) {
                    return;
                }
                cx.notify();
                let current = this.current_track().is_some_and(|t| t.id == id);
                if current && this.wanted_lyrics() != Some(wanted) {
                    // Or written some, or turned this off.
                    this.lyrics_lookup = None;
                    return;
                }
                this.lyrics_lookup = match found {
                    Ok(Some(found)) => {
                        this.use_found_lyrics(id, path, found, false, cx);
                        None
                    }
                    Ok(None) => Some((id, Lookup::NotFound)),
                    Err(trouble) => Some((id, Lookup::Failed(trouble))),
                };
                this.go_on_to_lyrics(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Have the full-screen player on a phone show the playing song's lyrics. If
    /// it has none, they're looked for first, and then it's up to the user.
    pub(crate) fn ask_for_lyrics(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.current_track().map(|track| track.id) else {
            return;
        };
        self.full_view.lyrics_asked = Some(id);
        // It may be reachable again.
        if matches!(self.current_lookup(), Some(Lookup::Failed(_))) {
            self.lyrics_lookup = None;
        }
        self.go_on_to_lyrics(cx);
    }

    /// The lyrics the user asked for are being looked for.
    pub(crate) fn finding_asked_lyrics(&self) -> bool {
        let playing = self.current_track().map(|track| track.id);
        playing.is_some()
            && self.full_view.lyrics_asked == playing
            && (self.meta.is_none() || self.current_lookup() == Some(Lookup::Looking))
    }

    /// The next step from [`Self::ask_for_lyrics`], each time more is known.
    pub(crate) fn go_on_to_lyrics(&mut self, cx: &mut Context<Self>) {
        let Some(asked) = self.full_view.lyrics_asked else {
            return;
        };
        cx.notify();
        let song = self.current_track().filter(|track| track.id == asked);
        let song = song.map(|track| track.path.clone());
        let (Some(path), true) = (song, self.full_view.open && self.phone_player()) else {
            self.full_view.lyrics_asked = None;
            return;
        };
        if self.meta.is_none() {
            if self.meta_loading.is_none() {
                self.load_metadata(asked, path, cx);
            }
            return;
        }
        if self.lyrics().is_none() {
            if self.current_lookup().is_none() {
                self.find_missing_lyrics(cx);
            }
            if self.current_lookup() == Some(Lookup::Looking) {
                return;
            }
        }
        self.full_view.lyrics_asked = None;
        if self.lyrics().is_some() && self.sideways_phone() {
            // They're there already.
        } else if self.lyrics().is_some() {
            // From the cover, even if the song before was on its lyrics.
            self.full_view.lyrics &= self.full_view.turn.is_some();
            self.turn_to_lyrics(true, cx);
        } else if !self.dialog_open() && !self.show_settings {
            self.open_lyrics_matches(true, cx);
        }
    }

    /// The Lyrics page is for wide windows. On a phone, the full-screen player
    /// has the lyrics.
    pub(crate) fn leave_lyrics_page(&mut self) {
        if self.nav != NavView::Lyrics || !self.compact_layout() {
            return;
        }
        self.nav = self.last_non_lyrics_view.clone();
        self.nav_back_stack.retain(|view| *view != NavView::Lyrics);
        // It was opened from there.
        if self.nav_back_stack.last() == Some(&self.nav) {
            self.nav_back_stack.pop();
        }
        self.nav_forward_stack
            .retain(|view| *view != NavView::Lyrics);
        self.page_change = None;
        self.full_view.open = true;
        self.full_view.slide = None;
        self.full_view.turn = None;
        self.full_view.lyrics = self.lyrics().is_some();
    }

    /// Use these lyrics from online for a song from now on. `by_user`: they were
    /// picked by hand.
    pub(crate) fn use_found_lyrics(
        &mut self,
        track_id: u64,
        path: PathBuf,
        found: Match,
        by_user: bool,
        cx: &mut Context<Self>,
    ) {
        if self.library_store.no_lyrics_lookup.remove(&path) {
            self.mark_library_dirty();
        }
        let (lyrics, text) = found.take();
        self.show_lyrics(track_id, Some(lyrics), cx);
        let task = cx
            .background_executor()
            .spawn(async move { online::keep(&path, &text, by_user) });
        cx.spawn(async move |this, cx| {
            let saved = task.await;
            this.update(cx, |this, cx| this.report_lyrics_save(saved, cx))
                .ok();
        })
        .detach();
    }

    /// Use a song's own lyrics from now on, or none if it has none, and don't
    /// look for others.
    pub(crate) fn use_own_lyrics(&mut self, track_id: u64, path: PathBuf, cx: &mut Context<Self>) {
        if self.library_store.no_lyrics_lookup.insert(path.clone()) {
            self.mark_library_dirty();
        }
        if self.lyrics_lookup.is_some_and(|(id, _)| id == track_id) {
            self.lyrics_lookup = None;
        }
        let task = cx.background_executor().spawn(async move {
            let removed = online::remove(&path);
            (removed, lyrics::read_own(&path))
        });
        cx.spawn(async move |this, cx| {
            let (removed, own) = task.await;
            this.update(cx, |this, cx| {
                this.show_lyrics(track_id, own, cx);
                this.report_lyrics_save(removed, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Delete the lyrics from online of every song, once this is called a second
    /// time to confirm.
    pub(crate) fn purge_online_lyrics(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if !std::mem::replace(&mut self.confirm_lyrics_purge, true) {
            return;
        }
        self.confirm_lyrics_purge = false;
        // Don't keep what's being looked up either.
        self.lyrics_lookup = None;
        let shown = self
            .current_track()
            .filter(|_| {
                let lyrics = self.meta.as_ref().and_then(|meta| meta.lyrics.as_ref());
                lyrics.is_some_and(LoadedLyrics::is_online)
            })
            .map(|track| (track.id, track.path.clone()));
        let task = cx.background_executor().spawn(async move {
            let removed = online::remove_all();
            let own = shown.map(|(id, path)| (id, lyrics::read_own(&path)));
            (removed, online::count(), own)
        });
        cx.spawn(async move |this, cx| {
            let (removed, left, own) = task.await;
            this.update(cx, |this, cx| {
                this.online_lyrics = left;
                if let Some((track_id, own)) = own {
                    this.show_lyrics(track_id, own, cx);
                }
                this.report_lyrics_save(removed, cx);
                match &mut this.lyrics_swap {
                    Some(swap) => swap.then_find = true,
                    None => this.find_missing_lyrics(cx),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn report_lyrics_save(&mut self, saved: std::io::Result<()>, cx: &mut Context<Self>) {
        if let Err(err) = saved {
            self.notices
                .problem(format!("Couldn't save the change: {err}"));
            cx.notify();
        }
    }

    /// Replace the lyrics of a song, if it's the playing one. If they're on
    /// screen, that's a [`swap`].
    pub(super) fn show_lyrics(
        &mut self,
        track_id: u64,
        lyrics: Option<LoadedLyrics>,
        cx: &mut Context<Self>,
    ) {
        if self.lyrics_lookup.is_some_and(|(id, _)| id == track_id) {
            self.lyrics_lookup = None;
        }
        cx.notify();
        if self.current_track().is_none_or(|t| t.id != track_id) {
            return;
        }
        let Some(meta) = &mut self.meta else {
            return;
        };
        let text = |loaded: &Option<LoadedLyrics>| loaded.as_ref().map(|l| l.lyrics.clone());
        let same = text(&meta.lyrics) == text(&lyrics);
        if same || !self.lyrics_showing() {
            self.lyrics_swap = None;
            if let Some(meta) = &mut self.meta {
                meta.lyrics = lyrics;
            }
            if !same {
                self.lyrics_changed();
            }
            return;
        }
        // Full screen has nothing in their place if there are none.
        let nothing_there =
            self.full_view.open && self.lyrics().is_none() || self.lyrics_behind_cover();
        self.lyrics_swap = Some(Swap {
            track_id,
            next: lyrics,
            started: Instant::now(),
            then_find: false,
        });
        if nothing_there {
            self.finish_lyrics_swap(cx);
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(swap::LEAVE).await;
            this.update(cx, Self::finish_lyrics_swap).ok();
        })
        .detach();
    }

    /// What was on screen is gone, so bring in the new lyrics.
    fn finish_lyrics_swap(&mut self, cx: &mut Context<Self>) {
        let Some(swap) = self.lyrics_swap.take() else {
            return;
        };
        if self.current_track().is_some_and(|t| t.id == swap.track_id)
            && let Some(meta) = &mut self.meta
        {
            let had_none = meta.lyrics.is_none();
            meta.lyrics = swap.next;
            self.lyrics_changed();
            let from = self.lyrics_anim.current().unwrap_or(0);
            self.lyrics_entered = self
                .lyrics_showing()
                .then(|| Entrance::Replaced(Instant::now(), from));
            // The cover was there without any, so it has to make room.
            if had_none
                && self.compact_layout()
                && self.full_view.open
                && self.full_view.lyrics
                && self.lyrics().is_some()
            {
                self.full_view.lyrics = false;
                self.turn_to_lyrics(true, cx);
            }
            if swap.then_find {
                self.find_missing_lyrics(cx);
            }
        }
        cx.notify();
    }

    /// How visible the lyrics, or what's in their place, are while they're about
    /// to be replaced.
    pub(crate) fn leaving_opacity(&self) -> f32 {
        let playing = self.current_track().map(|t| t.id);
        self.lyrics_swap
            .as_ref()
            .filter(|swap| Some(swap.track_id) == playing)
            .map_or(1., |swap| swap::leaving(swap.started.elapsed()))
    }

    /// How far line `ix` has come in, 0..=1.
    pub(crate) fn line_entering(&self, ix: usize) -> f32 {
        self.lyrics_entered.map_or(1., |entrance| entrance.line(ix))
    }

    /// How far below its place line `ix` still is, in text sizes.
    pub(crate) fn line_drift(&self, ix: usize) -> f32 {
        self.lyrics_entered
            .map_or(0., |entrance| entrance.drift(ix))
    }

    /// The Lyrics page was opened: start bringing in its lines once they're laid
    /// out, or the cover once it's known that there are none.
    fn step_lyrics_entrance(&mut self) {
        /// Longest to wait for a song that's still being read.
        const LONGEST: Duration = Duration::from_millis(500);
        match self.lyrics_entered {
            Some(Entrance::Opened(opened, Start::Waiting)) => {
                let ready = if self.lyrics().is_some() {
                    self.lyrics_anim.placed()
                } else {
                    self.meta.is_some() || self.meta_loading.is_none()
                };
                if ready || opened.elapsed() > LONGEST {
                    let start = Start::At(Instant::now(), self.lyrics_anim.first_in_view());
                    self.lyrics_entered = Some(Entrance::Opened(opened, start));
                }
            }
            Some(entrance) if entrance.over() => self.lyrics_entered = None,
            _ => {}
        }
    }

    /// Show the playing song's new lyrics from where it is.
    fn lyrics_changed(&mut self) {
        self.lyrics_anim.reset();
        self.lyrics_smooth.sync();
        self.update_lyric_line();
    }

    /// Lyrics are on screen, as a page or full screen.
    pub(crate) fn lyrics_showing(&self) -> bool {
        self.nav == NavView::Lyrics || self.full_view.shown()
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
        let risen = self.full_view_risen();
        let open = !self.full_view.open;
        self.full_view.open = open;
        self.full_view.slide = if self.compact_layout() {
            Some(Slide::new(open, risen))
        } else if !open && self.sideways_phone() {
            // It stays where it is until the phone's screen has turned upright.
            Some(Slide::held_at(risen))
        } else {
            None
        };
        self.page_change = None;
        if !self.turning_back() {
            self.pointer = None;
        }
        // It still shows while it slides down.
        if self.full_view.slide.is_none() || risen == 0. {
            self.full_view.lyrics = false;
            self.full_view.swipe = None;
            self.full_view.turn = None;
            self.shown_song = None;
            self.song_wait = None;
        }
        self.full_view.lyrics_asked = None;
        self.full_view.pull = None;
        self.context_menu = None;
        self.lyrics_sync_open = false;
        self.update_lyric_line();
        self.lyrics_anim.snap_next_frame();
        cx.notify();
    }

    /// Show the buttons over the lyrics again if the pointer really moved.
    pub(crate) fn note_pointer(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.pointer.is_none_or(|(was, _)| was != at) {
            let hidden = self.buttons_opacity() < 1.;
            self.pointer = Some((at, Instant::now()));
            if hidden && self.lyrics_showing() {
                cx.notify();
            }
        }
    }

    /// A finger touched the screen or moves on it. Held sideways, that keeps the
    /// full-screen player's menu and buttons there, but doesn't bring them back.
    pub(crate) fn note_touch(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        if self.full_view.menu_seen && self.full_view.open && self.sideways_phone() {
            self.show_menu(at, cx);
        }
    }

    fn show_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let (seen, now) = (self.buttons_opacity(), Instant::now());
        self.pointer = Some((at, now));
        if seen < 1. {
            // From however much there still is of it.
            self.full_view.menu_woke = now.checked_sub(BUTTONS_COME.mul_f32(seen));
            cx.notify();
        }
    }

    pub(crate) fn hide_menu(&mut self, cx: &mut Context<Self>) {
        // As if it had been there for long enough, so it fades out.
        self.pointer = Instant::now()
            .checked_sub(BUTTONS_STAY)
            .map(|then| (Point::default(), then));
        cx.notify();
    }

    /// A tap on the sideways full-screen player that no button is for. On a lyric,
    /// it goes to its `time`. Elsewhere, it shows the menu or hides it. While that's
    /// hidden, two in a row on one half of the screen skip to the next song or go
    /// back to the last one.
    pub(crate) fn tap_sideways(
        &mut self,
        at: Point<Pixels>,
        time: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        if self.full_view.menu_seen {
            match time {
                Some(time) => self.seek_to_lyric(time, cx),
                None => self.hide_menu(cx),
            }
            return;
        }
        let insets = self.window_insets;
        let whole_width = gpui::px(self.window_width) + insets.left + insets.right;
        let right = at.x > whole_width / 2.;
        // This also keeps the first one from doing anything by itself.
        let first = self.full_view.tapped.take();
        if first.is_some_and(|(side, _)| side == right) {
            if right {
                self.next(cx);
            } else {
                self.play_previous(cx);
            }
            return;
        }
        let song = self.current_track().map(|track| track.id);
        let alone = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DOUBLE_TAP).await;
            this.update(cx, |this, cx| {
                this.full_view.tapped = None;
                if !this.full_view.open || !this.sideways_phone() {
                    return;
                }
                match time {
                    None => this.show_menu(at, cx),
                    Some(time) if this.current_track().map(|track| track.id) == song => {
                        this.seek_to_lyric(time, cx);
                    }
                    Some(_) => {}
                }
            })
            .ok();
        });
        self.full_view.tapped = Some((right, alone));
    }
    /// How visible the buttons over the lyrics are, from 0 to 1. On the page
    /// those are the ones for the lyrics, and in full screen the way out.
    pub(crate) fn buttons_opacity(&self) -> f32 {
        match self.pointer {
            // There's no pointer to bring them back. Only that one player needs
            // the space.
            _ if cfg!(target_os = "android")
                && !(self.full_view.shown() && self.sideways_phone()) =>
            {
                1.
            }
            _ if self.dragging.is_some() || self.lyrics_sync_open => 1.,
            _ if cfg!(target_os = "android")
                && (self.context_menu.is_some() || self.finding_asked_lyrics()) =>
            {
                1.
            }
            Some((_, moved)) => {
                let came = self.full_view.menu_woke.map_or(1., |since| {
                    since.elapsed().as_secs_f32() / BUTTONS_COME.as_secs_f32()
                });
                button_opacity(moved.elapsed()).min(came)
            }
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

    /// The wipe of line `ix`, unless it's turned off.
    pub(crate) fn sweep_of(&self, ix: usize) -> Option<Sweep> {
        let sync = self.lyrics_sync();
        if !sync.karaoke(&self.settings) {
            return None;
        }
        let Some(Lyrics::Synced(lines)) = self.lyrics() else {
            return None;
        };
        let line = lines.get(ix)?;
        let next = lines.get(ix + 1).map(|l| l.time).or(self.duration);
        Some(sweep::sweep(
            self.lyrics_position(),
            line,
            next,
            sync.pace(&self.settings),
            self.settings.karaoke_fit,
        ))
    }

    pub(crate) fn current_sweep(&self) -> Option<Sweep> {
        self.sweep_of(self.lyrics_anim.current()?)
    }

    /// Move the background on, when it's time for its next frame. The rest of the
    /// window needn't be drawn again for it.
    pub(crate) fn step_backdrop(&mut self, window: &Window) {
        if !self.lyrics_on_screen() {
            self.lyrics_bg.pause();
            return;
        }
        self.lyrics_bg.sync_accent_fallback(palette().accent);
        let pace = self.settings.liquid_speed as f32 / 100.;
        // Full screen always has it.
        let liquid = self.settings.liquid || self.full_view.shown();
        let switched = self.lyrics_bg.set_liquid(liquid, pace);
        let now = Instant::now();
        if switched || self.liquid_pacer.due(now) {
            let interval = self.settings.liquid_interval();
            self.liquid_pacer.drew(now, interval);
            let style = self.settings.background;
            let bands = self.music_levels(liquid && style != BackgroundStyle::Liquid);
            self.lyrics_bg.set_scene(style, bands);
            self.lyrics_bg
                .step(self.is_playing(), window.scale_factor());
        }
    }

    /// The line being sung is drawn over the window, apart from the others. Not
    /// while something could be in front of it, or while the lyrics come and go.
    pub(crate) fn wipe_floats(&self) -> bool {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            return false;
        }
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        {
            // A phone's player fades between its cover and the lyrics.
            let settled = self.full_view.turn.is_none() && self.full_view.pull.is_none();
            settled
                && !self.page_covered()
                && !self.lyrics_sync_open
                && self.lyrics_swap.is_none()
                && self.lyrics_entered.is_none()
                && self.lyrics_anim.placed()
                && matches!(
                    (self.lyrics(), self.lyrics_anim.current()),
                    (Some(Lyrics::Synced(lines)), Some(ix))
                        if lines.get(ix).is_some_and(|line| !line.text.is_empty())
                )
        }
    }

    /// Move the wipe on without drawing anything again. Returns whether that's
    /// possible.
    fn step_wipe(&self) -> bool {
        let line = self.wiped_line.borrow();
        let Some((line, swept)) = line.as_ref().and_then(|l| Some((l, l.swept.as_ref()?))) else {
            return false;
        };
        if self.lyrics_anim.current() != Some(line.ix) || !self.wipe_floats() {
            return false;
        }
        let sweep = self.sweep_of(line.ix);
        if let Some(sweep) = &sweep {
            swept.move_to(sweep);
        }
        sweep.is_some()
    }

    /// The line being sung looks different in every frame.
    fn wipe_moving(&self) -> bool {
        !self.lyrics_behind_cover()
            && self.is_playing()
            && self.current_sweep().is_some_and(|sweep| sweep.moving())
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
        self.step_lyrics_entrance();
        #[cfg(windows)]
        if self.full_view.open
            && self.buttons_opacity() == 0.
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
        let lines = self.lyrics_anim.moving() || self.lyrics_entered.is_some();
        lines && !self.lyrics_behind_cover()
            || self.song_wait.is_some()
            || self.lyrics_swap.is_some()
            || self.wipe_moving() && !self.wipe_floats()
    }

    fn lyrics_frame_now(&self) -> LyricsFrame {
        LyricsFrame {
            view: self.lyrics_bg.view_size(),
            lines: self.lyrics_anim.scroll.bounds().size,
            buttons: self.buttons_opacity(),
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
                let now = Instant::now();
                let wipe = this.wipe_moving();
                // Both, as one that isn't needed stays at rest.
                let title = [&this.title_scroll, &this.artist_scroll]
                    .map(|row| row.borrow_mut().due(now, this.is_playing()))
                    .contains(&true);
                let text = wipe || title;
                let text_due = text && this.wipe_pacer.due(now);
                // Unless it's the quicker one, the background waits for the
                // moving text, so that one frame does for both.
                let slower = this
                    .settings
                    .liquid_interval()
                    .is_some_and(|interval| interval >= WIPE_INTERVAL);
                let together = !text || text_due || !slower;
                if background && together && this.liquid_pacer.due(now) {
                    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
                    if this.lyrics_bg.in_shader() {
                        this.step_backdrop(window);
                        window.present_again();
                    } else {
                        redraw(this.backdrop_layer.as_ref(), cx);
                    }
                    #[cfg(any(target_os = "macos", target_os = "ios"))]
                    redraw(this.backdrop_layer.as_ref(), cx);
                }
                if text_due {
                    this.wipe_pacer.drew(now, Some(WIPE_INTERVAL));
                    for row in [&this.title_scroll, &this.artist_scroll] {
                        row.borrow_mut().step(now);
                    }
                    if wipe && !this.step_wipe() {
                        redraw(this.wipe_layer.as_ref(), cx);
                    } else {
                        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
                        window.present_again();
                        #[cfg(any(target_os = "macos", target_os = "ios"))]
                        cx.notify();
                    }
                }
                if background
                    || this.is_playing()
                    || this.full_view.open
                    || this.buttons_opacity() > 0.
                {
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

/// Have one of the window's layers drawn again, without the rest.
fn redraw<T: 'static>(layer: Option<&WeakEntity<T>>, cx: &mut Context<MusicPlayer>) {
    match layer.and_then(WeakEntity::upgrade) {
        Some(layer) => layer.update(cx, |_, cx| cx.notify()),
        None => cx.notify(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buttons_stay_then_fade_out() {
        let at = |ms| button_opacity(Duration::from_millis(ms));
        assert_eq!((at(0), at(2400), at(3000)), (1., 1., 0.));
        assert!((0.1..0.9).contains(&at(2700)));
    }
}
