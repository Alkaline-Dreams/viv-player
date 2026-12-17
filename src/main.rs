// Hide the console window in release builds on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod audio;
mod icons;
mod lyrics;
mod lyric_sweep;
mod lyrics_anim;
mod metadata;
mod playback;
mod settings;
mod settings_view;
mod smooth_scroll;

use std::{
    cell::Cell,
    cmp::Ordering,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, DragMoveEvent, FocusHandle, Hsla,
    KeyBinding,
    MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, PathPromptOptions, Pixels, Point, Rgba,
    SharedString, Stateful, Window, WindowBounds, WindowOptions, actions, anchored, canvas,
    deferred, div, img,
    ScrollEvent, ScrollHandle, UniformListScrollHandle, linear_color_stop, linear_gradient, point, prelude::*, px, relative,
    rgb, size, uniform_list,
};
use gpui_platform::application;

use audio::AudioEngine;
use icons::{Assets, Icon, icon, icon_tinted};
use lyrics::Lyrics;
use lyrics_anim::LyricsAnim;
use metadata::TrackMeta;
use playback::{Repeat, Rng, ShufflePick};
use settings::{Settings, palette};
use smooth_scroll::SmoothScroll;

actions!(
    viv_player,
    [
        PlayPause,
        NextTrack,
        PrevTrack,
        VolumeUp,
        VolumeDown,
        ToggleLyrics,
        ToggleShuffle,
        CycleRepeat,
        OpenSettings,
        CloseMenu,
        Quit
    ]
);

const APP_NAME: &str = "V.IV Player";
const AUDIO_EXTENSIONS: &[&str] = &["mp3", "flac", "wav", "ogg", "oga", "m4a", "mp4", "aac"];
const ART_SIZE: f32 = 112.;
/// Playlist rows hold two lines: title and artist.
const ROW_HEIGHT: f32 = 50.;
/// Album-art thumbnails in playlist rows.
const THUMB_SIZE: f32 = 36.;

// ---------- synced lyrics look ----------
// All lines share one size and weight (size set in Settings), so
// highlighting never reflows text.
/// Opacity of lines that are coming up, already sung, and hovered.
const LYRIC_ALPHA_UPCOMING: f32 = 0.40;
const LYRIC_ALPHA_SUNG: f32 = 0.24;
/// The current line's letters the sweep hasn't reached yet.
const LYRIC_ALPHA_UNSUNG: f32 = 0.55;
const LYRIC_ALPHA_HOVER: f32 = 0.70;
/// Height of the fade at the top and bottom of the lyrics view.
const LYRIC_EDGE_FADE: f32 = 56.;

// ---------- colours ----------
const BG: u32 = 0x16181d;
const PANEL: u32 = 0x1e2128;
const ROW_HOVER: u32 = 0x2a2e37;
const BUTTON: u32 = 0x2c313b;
const BUTTON_HOVER: u32 = 0x3a404d;
const TRACK_BG: u32 = 0x343944;
const THUMB: u32 = 0xf2f4f8;
const TEXT: u32 = 0xe6e8ee;
const MUTED: u32 = 0x8a90a0;
const DIM: u32 = 0x5d6270;
const ERROR: u32 = 0xff6b6b;

struct Track {
    /// Unique per-playlist-entry id so duplicate paths remain distinguishable.
    id: u64,
    path: PathBuf,
    /// The tag title, or the file name until tags are read (or if none).
    title: SharedString,
    artist: Option<SharedString>,
    album: Option<SharedString>,
    duration: Option<Duration>,
    /// Small cover image for the playlist row.
    thumb: Option<Arc<gpui::Image>>,
    /// Whether the background tag scan has reached this track yet.
    tags_loaded: bool,
    /// Already played in the current shuffle round.
    played: bool,
}

impl Track {
    fn new(id: u64, path: PathBuf) -> Self {
        Self {
            id,
            title: file_title(&path).into(),
            path,
            artist: None,
            album: None,
            duration: None,
            thumb: None,
            tags_loaded: false,
            played: false,
        }
    }

    fn apply_tags(&mut self, tags: metadata::BasicTags) {
        if let Some(title) = tags.title {
            self.title = title.into();
        }
        self.artist = tags.artist.map(Into::into);
        self.album = tags.album.map(Into::into);
        self.duration = tags.duration;
        self.thumb = tags.thumb;
        self.tags_loaded = true;
    }

    /// "Artist — Album", or whichever of the two is known.
    fn byline(&self) -> Option<SharedString> {
        match (&self.artist, &self.album) {
            (Some(artist), Some(album)) => Some(format!("{artist} — {album}").into()),
            (Some(one), None) | (None, Some(one)) => Some(one.clone()),
            (None, None) => None,
        }
    }
}

fn file_title(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Which slider the mouse is currently dragging.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SliderKind {
    Seek,
    Volume,
}

struct MusicPlayer {
    engine: Option<AudioEngine>,
    tracks: Vec<Track>,
    next_track_id: u64,
    /// Incremented on `clear_playlist` so obsolete background tag scans stop.
    tag_scan_gen: u64,
    current: Option<usize>,
    duration: Option<Duration>,
    position: Duration,
    /// True while a track is loaded and should auto-advance when it ends.
    active: bool,
    /// Tags and cover art for the current track, loaded in the background.
    meta: Option<TrackMeta>,
    status: Option<SharedString>,
    focus_handle: FocusHandle,
    /// Volume to restore when un-muting.
    volume_before_mute: f32,

    // ---- slider dragging ----
    dragging: Option<SliderKind>,
    /// Seek position shown while dragging; committed on mouse up.
    seek_preview: Option<f32>,
    // Screen bounds of each slider, captured during paint.
    seek_bounds: Rc<Cell<Bounds<Pixels>>>,
    volume_bounds: Rc<Cell<Bounds<Pixels>>>,

    // ---- lyrics ----
    /// Show lyrics instead of the playlist.
    show_lyrics: bool,
    /// Scroll position, highlight cross-fades and the current line.
    lyrics_anim: LyricsAnim,
    /// Last title given to the OS window, so it's only set on change.
    window_title: String,
    /// The playlist row whose right-click menu is open, if any.
    context_menu: Option<ContextMenu>,
    /// State of a playlist row being dragged to a new position.
    drag: Option<PlaylistDrag>,
    playlist_scroll: UniformListScrollHandle,
    /// Smooth wheel scrolling for the playlist, lyrics and settings panel.
    playlist_smooth: SmoothScroll,
    lyrics_smooth: SmoothScroll,
    settings_smooth: SmoothScroll,

    // ---- play order ----
    shuffle: bool,
    repeat: Repeat,
    /// Track IDs played while shuffling, most recent last, for Previous.
    history: Vec<u64>,
    /// Track IDs stepped back from via Previous while shuffling, for Next.
    forward: Vec<u64>,
    /// Track ID picked with "Play next" while shuffling.
    up_next: Option<u64>,
    rng: Rng,

    // ---- settings ----
    settings: Settings,
    /// What was last written to disk, to save only on change.
    saved_settings: Settings,
    /// True when launched with CLI paths so we don't overwrite the saved playlist.
    cli_session: bool,
    show_settings: bool,
    /// Ticks until the next save check (saves at most about once a second).
    save_countdown: u8,
}

impl Drop for MusicPlayer {
    fn drop(&mut self) {
        self.save_settings_if_changed();
    }
}

/// How many shuffled songs Previous can step back through.
const HISTORY_LIMIT: usize = 500;

struct PlaylistDrag {
    /// The row being dragged.
    from: usize,
    /// The gap it would drop into: gap `n` is just above row `n`, gap `len`
    /// after the last row. `None` while the pointer is off the list.
    gap: Option<usize>,
    /// Latest pointer position and playlist bounds, in window coordinates.
    pointer: Point<Pixels>,
    list: Bounds<Pixels>,
    /// Time of the previous auto-scroll frame, for frame-rate independence.
    last_frame: Option<Instant>,
}

/// Height of the zone at the playlist's top and bottom that auto-scrolls.
const AUTOSCROLL_ZONE: f32 = 56.;
/// Auto-scroll speed (px/s) with the pointer at, or past, the very edge.
const AUTOSCROLL_MAX_SPEED: f32 = 900.;

/// Auto-scroll velocity for a pointer at `y` over a list spanning
/// `top..bottom`: negative scrolls up, positive down, 0 outside the zones.
/// Speed ramps up quadratically, so it starts gently and gets quick at the edge.
fn autoscroll_velocity(y: f32, top: f32, bottom: f32) -> f32 {
    let zone = AUTOSCROLL_ZONE.min((bottom - top) / 3.);
    let depth = if y < top + zone {
        -((top + zone - y) / zone)
    } else if y > bottom - zone {
        (y - (bottom - zone)) / zone
    } else {
        return 0.;
    };
    let depth = depth.clamp(-1., 1.);
    depth * depth.abs() * AUTOSCROLL_MAX_SPEED
}

/// Gap under a pointer `content_y` px from the top of the list's contents:
/// the nearest boundary between rows.
fn gap_at(content_y: f32, row_height: f32, len: usize) -> usize {
    ((content_y / row_height).round().max(0.) as usize).min(len)
}

/// The value carried while a playlist row is dragged; also renders itself
/// as the little card that follows the pointer.
#[derive(Clone)]
struct DraggedTrack {
    ix: usize,
    title: SharedString,
    artist: Option<SharedString>,
    /// Where the row was grabbed, so the card sits just under the pointer.
    grab: Point<Pixels>,
}

impl Render for DraggedTrack {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        // GPUI places the card's origin where the row's origin was relative
        // to the pointer; shift it so it hangs just off the cursor instead.
        div().pl(self.grab.x + px(12.)).pt(self.grab.y - px(18.)).child(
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

struct ContextMenu {
    track: usize,
    /// Where the right-click happened, in window coordinates.
    position: Point<Pixels>,
}

/// Where index `ix` ends up after the item at `from` moves to `to`.
fn shifted_index(ix: usize, from: usize, to: usize) -> usize {
    if ix == from {
        to
    } else if from < ix && ix <= to {
        ix - 1
    } else if to <= ix && ix < from {
        ix + 1
    } else {
        ix
    }
}

/// A track's cover thumbnail, or a quiet placeholder tile without one.
fn thumbnail(thumb: Option<Arc<gpui::Image>>, size: f32) -> Div {
    let tile = div()
        .size(px(size))
        .flex_none()
        .rounded(px(4.))
        .overflow_hidden()
        .bg(rgb(TRACK_BG));
    match thumb {
        Some(thumb) => tile.child(img(thumb).size_full().object_fit(ObjectFit::Cover)),
        None => tile
            .flex()
            .items_center()
            .justify_center()
            .child(icon(Icon::Music, size * 0.45, DIM)),
    }
}

/// `d` moved by `ms` milliseconds, never below zero.
fn shift(d: Duration, ms: i32) -> Duration {
    let delta = Duration::from_millis(ms.unsigned_abs() as u64);
    if ms >= 0 { d + delta } else { d.saturating_sub(delta) }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// A 0xRRGGBB colour at the given opacity.
fn with_alpha(color: u32, alpha: f32) -> Hsla {
    Rgba {
        a: alpha,
        ..rgb(color)
    }
    .into()
}

impl MusicPlayer {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (engine, status) = match AudioEngine::new() {
            Ok(engine) => (Some(engine), None),
            Err(err) => (None, Some(format!("{err:#}").into())),
        };

        // Poll the audio engine a few times a second to refresh the progress
        // bar and advance to the next track when one finishes.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    // 100ms keeps synced lyrics close to the music.
                    .timer(Duration::from_millis(100))
                    .await;
                if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);

        let settings = Settings::load();
        let playlist_scroll = UniformListScrollHandle::new();
        let lyrics_anim = LyricsAnim::new();
        let lyrics_scroll = lyrics_anim.scroll.clone();
        settings::set_accent(settings.accent);

        let mut player = Self {
            engine,
            tracks: Vec::new(),
            next_track_id: 0,
            tag_scan_gen: 0,
            current: None,
            duration: None,
            position: Duration::ZERO,
            active: false,
            meta: None,
            status,
            focus_handle,
            volume_before_mute: 0.7,
            dragging: None,
            seek_preview: None,
            seek_bounds: Rc::default(),
            volume_bounds: Rc::default(),
            show_lyrics: false,
            lyrics_anim,
            window_title: String::new(),
            context_menu: None,
            drag: None,
            playlist_scroll: playlist_scroll.clone(),
            playlist_smooth: SmoothScroll::new(playlist_scroll.0.borrow().base_handle.clone()),
            lyrics_smooth: SmoothScroll::new(lyrics_scroll),
            settings_smooth: SmoothScroll::new(ScrollHandle::new()),
            shuffle: settings.shuffle,
            repeat: settings.repeat,
            history: Vec::new(),
            forward: Vec::new(),
            up_next: None,
            rng: Rng::from_time(),
            settings: settings.clone(),
            saved_settings: settings.clone(),
            cli_session: false,
            show_settings: false,
            save_countdown: 10,
        };
        if let Some(engine) = &player.engine {
            engine.set_volume(settings.volume);
        }

        // Command line: files/folders to add, plus
        //   --play    start playing the first song straight away
        //   --lyrics  open on the lyrics view
        //   --settings  open with the Settings panel showing
        let mut autoplay = false;
        let mut paths = Vec::new();
        for arg in std::env::args_os().skip(1) {
            match arg.to_str() {
                Some("--play") => autoplay = true,
                Some("--lyrics") => player.show_lyrics = true,
                Some("--settings") => player.show_settings = true,
                _ => paths.push(PathBuf::from(arg)),
            }
        }
        if paths.is_empty() && settings.restore_playlist {
            // Reopen last session's playlist, minus files that have gone.
            let saved: Vec<PathBuf> = settings
                .playlist
                .iter()
                .filter(|p| p.exists())
                .cloned()
                .collect();
            let mut audio = Vec::new();
            for path in saved {
                collect_audio_paths(&path, &mut audio, 0);
            }
            player.add_audio_paths(audio, false, cx);
            player.current = settings
                .last_track
                .as_ref()
                .and_then(|path| player.tracks.iter().position(|t| &t.path == path));
        } else if !paths.is_empty() {
            player.cli_session = true;
            let mut audio = Vec::new();
            for path in paths {
                collect_audio_paths(&path, &mut audio, 0);
            }
            player.add_audio_paths(audio, true, cx);
        }
        if autoplay && !player.tracks.is_empty() {
            player.play_index(player.current.unwrap_or(0), cx);
        }
        player
    }

    /// The settings as they stand now, including remembered player state.
    fn settings_snapshot(&self) -> Settings {
        let (playlist, last_track) = if self.cli_session {
            // One-off CLI launch: keep the user's saved playlist intact.
            (self.settings.playlist.clone(), self.settings.last_track.clone())
        } else if self.settings.restore_playlist {
            (
                self.tracks.iter().map(|t| t.path.clone()).collect(),
                self.current.and_then(|c| self.tracks.get(c)).map(|t| t.path.clone()),
            )
        } else {
            (Vec::new(), None)
        };
        Settings {
            volume: if self.engine.is_some() { self.volume() } else { self.settings.volume },
            shuffle: self.shuffle,
            repeat: self.repeat,
            playlist,
            last_track,
            ..self.settings.clone()
        }
    }

    /// Write settings to disk if anything changed. Called from `tick` (at most
    /// about once a second) and on exit. Returns true if `self.status` changed.
    fn save_settings_if_changed(&mut self) -> bool {
        let now = self.settings_snapshot();
        if now != self.saved_settings {
            let mut status_changed = false;
            if let Err(err) = now.save() {
                self.status = Some(format!("Couldn't save settings: {err}").into());
                status_changed = true;
            }
            self.saved_settings = now;
            return status_changed;
        }
        false
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let mut notify = false;
        self.save_countdown = self.save_countdown.saturating_sub(1);
        if self.save_countdown == 0 {
            self.save_countdown = 10;
            notify |= self.save_settings_if_changed();
        }

        let Some(engine) = &self.engine else {
            if notify {
                cx.notify();
            }
            return;
        };
        if !self.active {
            if notify {
                cx.notify();
            }
            return;
        }
        if engine.is_empty() {
            // Current track finished on its own.
            self.active = false;
            self.track_ended(cx);
        } else {
            self.position = engine.position();
            self.update_lyric_line();
        }
        cx.notify();
    }

    // ---------- lyrics ----------

    fn lyrics(&self) -> Option<&Lyrics> {
        self.meta.as_ref()?.lyrics.as_ref().map(|l| &l.lyrics)
    }

    fn toggle_lyrics(&mut self, cx: &mut Context<Self>) {
        self.context_menu = None;
        self.show_lyrics = !self.show_lyrics;
        // Open straight onto the current line rather than scrolling to it.
        self.lyrics_anim.snap_next_frame();
        cx.notify();
    }

    /// Recompute the highlighted line from the playback position.
    fn update_lyric_line(&mut self) {
        let pos = self.lyrics_position();
        let (line, count) = match self.lyrics() {
            Some(l @ Lyrics::Synced(lines)) => (l.line_at(pos), lines.len()),
            _ => (None, 0),
        };
        self.lyrics_anim.set_line(line, count);
    }

    /// Exact playback position right now. `self.position` is only refreshed
    /// every 100ms, too coarse for a smooth lyric sweep.
    fn live_position(&self) -> Duration {
        match &self.engine {
            Some(engine) if self.is_playing() => engine.position(),
            _ => self.position,
        }
    }

    /// The position on the lyrics' clock: the playback position shifted by
    /// the user's lyrics offset (positive = lyrics come earlier).
    fn lyrics_position(&self) -> Duration {
        shift(self.live_position(), self.settings.lyrics_offset_ms)
    }

    /// Sweep progress (0..=1) through the current synced lyric line, or
    /// `None` when there's nothing to sweep (or the karaoke wipe is off).
    fn current_sweep(&self) -> Option<f32> {
        if !self.settings.karaoke {
            return None;
        }
        let Some(Lyrics::Synced(lines)) = self.lyrics() else {
            return None;
        };
        let ix = self.lyrics_anim.current()?;
        let line = lines.get(ix)?;
        let next = lines.get(ix + 1).map(|l| l.time).or(self.duration);
        let chars = line.text.chars().count();
        Some(lyric_sweep::progress(
            self.lyrics_position(),
            line.time,
            next,
            chars,
            self.settings.karaoke_pace,
        ))
    }

    /// "Title — Artist" in the taskbar while a track is loaded.
    fn sync_window_title(&mut self, window: &mut Window) {
        let track = self.current.and_then(|ix| self.tracks.get(ix));
        let title = match track {
            Some(t) if self.active => match &t.artist {
                Some(artist) => format!("{} — {artist}", t.title),
                None => t.title.to_string(),
            },
            _ => APP_NAME.to_string(),
        };
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
    }

    /// Advance any wheel glides in progress; runs every frame while moving.
    fn step_smooth_scroll(&mut self, window: &mut Window) {
        let mut moving = self.playlist_smooth.step();
        if self.show_lyrics {
            moving |= self.lyrics_smooth.step();
        }
        if self.show_settings {
            moving |= self.settings_smooth.step();
        }
        if moving {
            window.request_animation_frame();
        }
    }

    /// Advance the lyrics animation; runs every frame while it is moving.
    fn step_lyrics(&mut self, window: &mut Window) {
        if !self.show_lyrics {
            return;
        }
        // Frame-accurate line changes while playing, rather than waiting
        // for the next 100ms tick.
        if self.is_playing() {
            self.update_lyric_line();
        }
        let step = self.lyrics_anim.step();
        if step.scrolled {
            self.lyrics_smooth.sync();
        }
        // Keep redrawing while the current line is still filling. Once it's
        // fully lit, the tick wakes us again when the next line starts.
        let sweeping = self.is_playing() && self.current_sweep().is_some_and(|p| p < 1.);
        if step.busy || sweeping {
            window.request_animation_frame();
        }
    }

    /// Jump playback to a lyric line. Works even when the decoder can't
    /// report the track length, resumes if paused, and restarts a stopped
    /// track.
    fn seek_to_lyric(&mut self, time: Duration, cx: &mut Context<Self>) {
        if !self.active {
            let Some(ix) = self.current else { return };
            self.play_index(ix, cx);
            if !self.active {
                return;
            }
        }
        // Undo the lyrics offset so the clicked line is the one showing.
        self.seek_to(shift(time, -self.settings.lyrics_offset_ms), cx);
        if let Some(engine) = &self.engine
            && engine.is_paused()
        {
            engine.play();
        }
        self.update_lyric_line();
        cx.notify();
    }

    // ---------- playlist ----------

    fn add_audio_paths(&mut self, paths: Vec<PathBuf>, had_input: bool, cx: &mut Context<Self>) {
        let before = self.tracks.len();
        for path in paths {
            let id = self.next_track_id;
            self.next_track_id += 1;
            self.tracks.push(Track::new(id, path));
        }
        let added = self.tracks.len() - before;
        if added == 0 {
            if had_input && self.status.is_none() {
                self.status = Some("No supported audio files found.".into());
            }
        } else if self.engine.is_some() {
            self.status = None;
        }
        let new_items = self.tracks[before..]
            .iter()
            .map(|t| (t.id, t.path.clone()))
            .collect();
        self.load_tags(new_items, cx);
    }

    /// Read tags for `items` off the UI thread, a batch at a time, so a big
    /// folder fills in progressively instead of freezing the window.
    fn load_tags(&mut self, items: Vec<(u64, PathBuf)>, cx: &mut Context<Self>) {
        if items.is_empty() {
            return;
        }
        let scan_gen = self.tag_scan_gen;
        cx.spawn(async move |this, cx| {
            for chunk in items.chunks(24) {
                let chunk = chunk.to_vec();
                let results = cx
                    .background_executor()
                    .spawn(async move {
                        chunk
                            .into_iter()
                            .map(|(id, p)| {
                                let tags = metadata::read_basic(&p);
                                (id, tags)
                            })
                            .collect::<HashMap<_, _>>()
                    })
                    .await;
                let keep_going = this.update(cx, |this, cx| {
                    if this.tag_scan_gen != scan_gen {
                        return false;
                    }
                    let mut results = results;
                    for (ix, track) in this.tracks.iter_mut().enumerate() {
                        if let Some(tags) = results.remove(&track.id) {
                            track.apply_tags(tags);
                            if this.current == Some(ix)
                                && this.duration.is_none()
                                && track.duration.is_some()
                            {
                                this.duration = track.duration;
                            }
                        }
                    }
                    cx.notify();
                    true
                });
                if !matches!(keep_going, Ok(true)) {
                    break; // Window closed or playlist cleared.
                }
            }
        })
        .detach();
    }

    fn prompt_add(&mut self, directories: bool, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: !directories,
            directories,
            multiple: true,
            prompt: Some(if directories { "Add folder" } else { "Add files" }.into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                let had_input = !paths.is_empty();
                let audio = cx
                    .background_executor()
                    .spawn(async move {
                        let mut out = Vec::new();
                        for path in paths {
                            collect_audio_paths(&path, &mut out, 0);
                        }
                        out
                    })
                    .await;
                this.update(cx, |this, cx| {
                    let had_tracks = !this.tracks.is_empty();
                    this.add_audio_paths(audio, had_input, cx);
                    if !had_tracks && !this.tracks.is_empty() && this.current.is_none() {
                        this.current = Some(0);
                    }
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    fn clear_playlist(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        self.tag_scan_gen += 1;
        self.tracks.clear();
        self.current = None;
        self.duration = None;
        self.meta = None;
        self.context_menu = None;
        self.drag = None;
        self.history.clear();
        self.forward.clear();
        self.up_next = None;
        self.lyrics_anim.reset();
        self.lyrics_smooth.sync();
        self.playlist_smooth.sync();
        metadata::clear_thumb_cache();
        if self.engine.is_some() {
            self.status = None;
        }
        cx.notify();
    }

    /// Drop one track, keeping `current` pointing at the same song.
    fn remove_track(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.tracks.len() {
            return;
        }
        self.tracks.remove(ix);
        match self.current {
            Some(c) if c == ix => {
                // The playing track went away: stop, and leave the cursor
                // on whatever took its place so Play continues from there.
                self.stop(cx);
                self.meta = None;
                self.duration = None;
                self.lyrics_anim.reset();
                self.lyrics_smooth.sync();
                self.current = (!self.tracks.is_empty()).then(|| ix.min(self.tracks.len() - 1));
            }
            Some(c) if c > ix => self.current = Some(c - 1),
            _ => {}
        }
        cx.notify();
    }

    /// Move a track so it plays straight after the current one.
    fn play_next(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.current == Some(ix) {
            return;
        }
        let gap = self.current.map_or(0, |c| c + 1);
        // Shuffle ignores list order, so also queue it explicitly.
        if self.shuffle
            && let Some(track) = self.tracks.get(ix)
        {
            self.up_next = Some(track.id);
        }
        self.move_track(ix, gap, cx);
    }

    /// Move track `from` into gap `gap` (see `PlaylistDrag`), keeping
    /// `current` on the same song.
    fn move_track(&mut self, from: usize, gap: usize, cx: &mut Context<Self>) {
        let len = self.tracks.len();
        if from >= len || gap > len || gap == from || gap == from + 1 {
            return; // Out of range, or dropped where it already is.
        }
        let to = if gap > from { gap - 1 } else { gap };
        let track = self.tracks.remove(from);
        self.tracks.insert(to, track);
        self.current = self.current.map(|c| shifted_index(c, from, to));
        self.context_menu = None;
        cx.notify();
    }

    /// Work out which gap the pointer is over, from its position and the
    /// list's current scroll offset.
    fn update_drop_gap(&mut self) {
        let len = self.tracks.len();
        let scroll_y = -self.playlist_scroll.0.borrow().base_handle.offset().y;
        let Some(drag) = &mut self.drag else { return };
        drag.gap = drag.list.contains(&drag.pointer).then(|| {
            let content_y = drag.pointer.y - drag.list.top() + scroll_y;
            gap_at(f32::from(content_y), ROW_HEIGHT, len)
        });
    }

    /// While a dragged song is held near the playlist's top or bottom edge,
    /// scroll the list a little every frame.
    fn step_autoscroll(&mut self, window: &mut Window) {
        let Some(drag) = &mut self.drag else { return };
        let list = drag.list;
        // Only while the pointer is roughly over the list horizontally.
        let x = drag.pointer.x;
        let velocity = if x >= list.left() && x <= list.right() {
            autoscroll_velocity(
                f32::from(drag.pointer.y),
                f32::from(list.top()),
                f32::from(list.bottom()),
            )
        } else {
            0.
        };
        if velocity == 0. {
            drag.last_frame = None;
            return;
        }

        let now = Instant::now();
        let dt = drag
            .last_frame
            .map_or(1. / 60., |t| now.duration_since(t).as_secs_f32().min(0.05));
        drag.last_frame = Some(now);

        let handle = self.playlist_scroll.0.borrow().base_handle.clone();
        let max = f32::from(handle.max_offset().y).max(0.);
        let old = -f32::from(handle.offset().y);
        let new = (old + velocity * dt).clamp(0., max);
        if new != old {
            handle.set_offset(point(px(0.), px(-new)));
            self.playlist_smooth.sync();
            self.update_drop_gap();
        }
        // Keep going while the pointer is in a zone, even if we're at the end
        // (the user may be about to drop there; it costs one cheap frame).
        window.request_animation_frame();
    }

    fn open_context_menu(&mut self, track: usize, position: Point<Pixels>, cx: &mut Context<Self>) {
        self.context_menu = Some(ContextMenu { track, position });
        cx.notify();
    }

    fn close_context_menu(&mut self, cx: &mut Context<Self>) {
        if self.context_menu.take().is_some() {
            cx.notify();
        }
    }

    // ---------- transport ----------

    /// Open the default audio output device if startup couldn't (e.g.
    /// headphones plugged in after launch).
    fn ensure_engine(&mut self) -> bool {
        if self.engine.is_some() {
            return true;
        }
        match AudioEngine::new() {
            Ok(engine) => {
                engine.set_volume(self.settings.volume);
                self.engine = Some(engine);
                self.status = None;
                true
            }
            Err(err) => {
                self.status = Some(format!("{err:#}").into());
                false
            }
        }
    }

    fn play_index(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.play_index_with(ix, true, true, cx);
    }

    /// `record`: remember the song we're leaving, so Previous can return to
    /// it while shuffling. Previous itself passes false.
    /// `clear_forward`: drop any "forward" stack built by Previous.
    fn play_index_with(
        &mut self,
        ix: usize,
        record: bool,
        clear_forward: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_engine() {
            cx.notify();
            return;
        }
        let Some(track) = self.tracks.get(ix) else {
            return;
        };
        let track_id = track.id;
        let path = track.path.clone();
        let tag_duration = track.duration;
        let same_track = self.current == Some(ix) && self.meta.is_some();

        if clear_forward {
            self.forward.clear();
        }
        if self.current != Some(ix) {
            self.meta = None;
            if record
                && self.shuffle
                && let Some(leaving) = self.current.and_then(|c| self.tracks.get(c))
            {
                self.history.push(leaving.id);
                if self.history.len() > HISTORY_LIMIT {
                    self.history.remove(0);
                }
            }
        }
        self.tracks[ix].played = true;
        self.current = Some(ix);
        self.position = Duration::ZERO;
        self.seek_preview = None;
        if self.dragging == Some(SliderKind::Seek) {
            self.dragging = None;
        }
        self.lyrics_anim.reset();
        self.lyrics_smooth.sync();

        let loaded = self.engine.as_ref().unwrap().load(&path);
        match loaded {
            Ok(duration) => {
                self.duration = duration.or(tag_duration);
                self.active = true;
                self.status = None;
                if same_track {
                    self.update_lyric_line();
                } else {
                    self.load_metadata(track_id, path, cx);
                }
            }
            Err(err) => {
                self.duration = None;
                self.active = false;
                self.meta = None;
                self.status = Some(format!("{err:#}").into());
            }
        }
        cx.notify();
    }

    /// Read tags and cover art off the UI thread, then show them if the
    /// same track is still current.
    fn load_metadata(&mut self, track_id: u64, path: PathBuf, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn({
            let path = path.clone();
            async move { metadata::read(&path) }
        });
        cx.spawn(async move |this, cx| {
            let meta = task.await;
            this.update(cx, |this, cx| {
                // By track ID: survives reordering and duplicate file paths.
                let still_current = this
                    .current
                    .and_then(|c| this.tracks.get(c))
                    .is_some_and(|t| t.id == track_id);
                if still_current {
                    this.meta = Some(meta);
                    // Lyrics just arrived: show the right line straight away.
                    this.lyrics_anim.reset();
                    this.lyrics_smooth.sync();
                    this.update_lyric_line();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.active {
            if let Some(engine) = &self.engine {
                if engine.is_paused() {
                    engine.play();
                } else {
                    engine.pause();
                }
                cx.notify();
            }
        } else if !self.tracks.is_empty() {
            self.play_index(self.current.unwrap_or(0), cx);
        }
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(engine) = &self.engine {
            engine.stop();
        }
        self.active = false;
        self.position = Duration::ZERO;
        self.seek_preview = None;
        if self.dragging == Some(SliderKind::Seek) {
            self.dragging = None;
        }
        cx.notify();
    }

    /// The song that finished on its own: repeat-one replays it, otherwise
    /// it's the same as pressing Next.
    fn track_ended(&mut self, cx: &mut Context<Self>) {
        match self.current {
            Some(ix) if self.repeat == Repeat::One => self.play_index(ix, cx),
            _ => self.next(cx),
        }
    }

    /// Skip forward, following shuffle and repeat. With repeat off, running
    /// out of songs stops playback.
    fn next(&mut self, cx: &mut Context<Self>) {
        if self.tracks.is_empty() {
            return;
        }
        // Repeat-one still lets you skip; it then wraps like repeat-all.
        let wrap = self.repeat != Repeat::Off;
        // A song queued with "Play next" while shuffling goes first.
        let queued = self
            .up_next
            .take()
            .filter(|_| self.shuffle)
            .and_then(|id| self.tracks.iter().position(|t| t.id == id));
        if let Some(ix) = queued {
            self.play_index(ix, cx);
            return;
        }
        // If we stepped back with Previous while shuffling, re-play forward first.
        if self.shuffle {
            while let Some(id) = self.forward.pop() {
                if let Some(ix) = self.tracks.iter().position(|t| t.id == id) {
                    self.play_index_with(ix, true, false, cx);
                    return;
                }
            }
        }
        let pick = if self.shuffle {
            let played: Vec<bool> = self.tracks.iter().map(|t| t.played).collect();
            match playback::shuffle_pick(&played, self.current, wrap, &mut self.rng) {
                ShufflePick::Play(ix) => Some(ix),
                ShufflePick::NewRound(ix) => {
                    self.tracks.iter_mut().for_each(|t| t.played = false);
                    Some(ix)
                }
                ShufflePick::Done => None,
            }
        } else {
            playback::next_in_order(self.current, self.tracks.len(), wrap)
        };
        match pick {
            Some(ix) => self.play_index(ix, cx),
            None => self.stop(cx),
        }
    }

    fn prev(&mut self, cx: &mut Context<Self>) {
        if self.tracks.is_empty() {
            return;
        }
        // Like most players: restart the track if we are more than 3s in.
        if self.active && self.position > Duration::from_secs(3) {
            self.seek_to(Duration::ZERO, cx);
            return;
        }
        if self.shuffle {
            // Walk back through what actually played, skipping songs that
            // have since been removed. Nothing left: restart this one.
            while let Some(id) = self.history.pop() {
                if let Some(ix) = self.tracks.iter().position(|t| t.id == id) {
                    if let Some(leaving) = self.current.and_then(|c| self.tracks.get(c)) {
                        self.forward.push(leaving.id);
                    }
                    self.play_index_with(ix, false, false, cx);
                    return;
                }
            }
            if self.active {
                self.seek_to(Duration::ZERO, cx);
            } else {
                self.play_index(self.current.unwrap_or(0), cx);
            }
            return;
        }
        if self.active && self.current == Some(0) && self.repeat == Repeat::Off {
            self.seek_to(Duration::ZERO, cx);
            return;
        }
        let last = self.tracks.len() - 1;
        let ix = match self.current {
            Some(0) if self.repeat != Repeat::Off => last,
            Some(c) => c.saturating_sub(1).min(last),
            None => 0,
        };
        self.play_index(ix, cx);
    }

    fn toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        self.shuffle = !self.shuffle;
        // Each time shuffle is switched on, start a fresh round from the
        // current song; Previous history from an old round is meaningless.
        self.history.clear();
        self.forward.clear();
        self.up_next = None;
        for (i, track) in self.tracks.iter_mut().enumerate() {
            track.played = self.current == Some(i);
        }
        cx.notify();
    }

    fn cycle_repeat(&mut self, cx: &mut Context<Self>) {
        self.repeat = self.repeat.cycle();
        cx.notify();
    }

    fn can_seek(&self) -> bool {
        self.active && self.duration.is_some_and(|d| !d.is_zero())
    }

    fn seek_fraction(&mut self, fraction: f32, cx: &mut Context<Self>) {
        if let Some(duration) = self.duration {
            let fraction = fraction.clamp(0.0, 1.0);
            // Keep just inside the stream so decoders don't reject exact EOF.
            let pos = if fraction >= 1.0 && duration > Duration::from_millis(100) {
                duration - Duration::from_millis(50)
            } else {
                duration.mul_f32(fraction)
            };
            self.seek_to(pos, cx);
        }
    }

    fn seek_to(&mut self, pos: Duration, cx: &mut Context<Self>) {
        let Some(engine) = &self.engine else { return };
        if !self.active {
            return;
        }
        match engine.seek(pos) {
            Ok(()) => {
                self.position = pos;
                self.status = None;
                self.update_lyric_line();
            }
            Err(err) => self.status = Some(format!("{err:#}").into()),
        }
        cx.notify();
    }

    fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        if let Some(engine) = &self.engine {
            engine.set_volume(volume);
            cx.notify();
        }
    }

    fn volume(&self) -> f32 {
        self.engine.as_ref().map(|e| e.volume()).unwrap_or(0.0)
    }

    fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let volume = self.volume();
        if volume > 0.0 {
            self.volume_before_mute = volume;
            self.set_volume(0.0, cx);
        } else {
            self.set_volume(self.volume_before_mute.max(0.05), cx);
        }
    }

    fn is_playing(&self) -> bool {
        self.active && self.engine.as_ref().is_some_and(|e| !e.is_paused())
    }

    // ---------- slider dragging ----------

    fn begin_drag(&mut self, kind: SliderKind, position: Point<Pixels>, cx: &mut Context<Self>) {
        if kind == SliderKind::Seek && !self.can_seek() {
            return;
        }
        self.dragging = Some(kind);
        self.update_drag(position, cx);
    }

    fn update_drag(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        match self.dragging {
            Some(SliderKind::Seek) => {
                // Only preview while dragging: seeking a decoder on every
                // mouse move would stutter. The seek happens on release.
                self.seek_preview = Some(fraction_in(self.seek_bounds.get(), position));
                cx.notify();
            }
            Some(SliderKind::Volume) => {
                // Volume is cheap to change, so apply it live.
                let v = fraction_in(self.volume_bounds.get(), position);
                self.set_volume(v, cx);
            }
            None => {}
        }
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if let (Some(SliderKind::Seek), Some(fraction)) = (self.dragging, self.seek_preview.take())
        {
            self.seek_fraction(fraction, cx);
        }
        self.dragging = None;
        cx.notify();
    }

    // ---------- rendering ----------

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_4()
            .py_3()
            .bg(rgb(PANEL))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(icon(Icon::Wolf, 22., palette().accent))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(APP_NAME),
                    ),
            )
            .child(
                button("add-files", Icon::FilePlus, "Add files")
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_add(false, cx))),
            )
            .child(
                button("add-folder", Icon::FolderPlus, "Add folder")
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_add(true, cx))),
            )
            .child(
                button("clear", Icon::Trash, "Clear")
                    .on_click(cx.listener(|this, _, _, cx| this.clear_playlist(cx))),
            )
            .child(
                button("settings", Icon::Settings, "Settings")
                    .on_click(cx.listener(|this, _, _, cx| this.open_settings(cx))),
            )
    }

    fn render_playlist(&self, cx: &mut Context<Self>) -> impl IntoElement {
        if self.tracks.is_empty() {
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1()
                .text_color(rgb(MUTED))
                .child(icon(Icon::Music, 48., TRACK_BG))
                .child(div().h(px(8.)))
                .child("Your playlist is empty")
                .child("Use “Add files” or “Add folder” to load MP3, FLAC, WAV, OGG or M4A files.")
                .into_any_element();
        }

        let digits = self.tracks.len().max(1).ilog10() + 1;
        let num_width = (digits as f32 * 9.).max(18.);

        uniform_list(
            "playlist",
            self.tracks.len(),
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|ix| {
                        let track = &this.tracks[ix];
                        let is_current = this.current == Some(ix);
                        let menu_row = this.context_menu.as_ref().map(|m| m.track);
                        // Drop indicator: Some(true) = line above this row,
                        // Some(false) = below it (only used for the last row).
                        // Hidden when the drop would leave the song in place.
                        let dragging_from = this.drag.as_ref().map(|d| d.from);
                        let indicator = this.drag.as_ref().and_then(|d| {
                            let (from, gap) = (d.from, d.gap?);
                            if gap == from || gap == from + 1 {
                                None
                            } else if gap == ix {
                                Some(true)
                            } else if gap == ix + 1 && ix + 1 == this.tracks.len() {
                                Some(false)
                            } else {
                                None
                            }
                        });
                        let marker = if is_current && this.is_playing() {
                            Some(Icon::Play)
                        } else if is_current && this.active {
                            Some(Icon::Pause)
                        } else {
                            None
                        };
                        // Second line: the artist once tags are in; a quiet
                        // placeholder if the file turned out to have none.
                        let artist: SharedString = match &track.artist {
                            Some(artist) => artist.clone(),
                            None if track.tags_loaded => "Unknown artist".into(),
                            None => "".into(),
                        };
                        div()
                            .id(ix)
                            .flex()
                            .items_center()
                            .gap_3()
                            .w_full()
                            .h(px(ROW_HEIGHT))
                            .px_4()
                            .cursor_pointer()
                            .when(is_current, |d| d.bg(rgb(palette().row_active)))
                            .when(!is_current && menu_row == Some(ix), |d| d.bg(rgb(ROW_HOVER)))
                            .when(!is_current, |d| d.hover(|s| s.bg(rgb(ROW_HOVER))))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    this.open_context_menu(ix, ev.position, cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .child(
                                // Right-aligned and fixed to the max digit width so
                                // thumbnails stay vertically aligned past row 99.
                                div()
                                    .w(px(num_width))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .text_sm()
                                    .text_color(rgb(if is_current { palette().accent } else { MUTED }))
                                    .map(|d| match marker {
                                        Some(m) => d.child(icon(m, 14., palette().accent)),
                                        None => d.child(SharedString::from(format!("{}", ix + 1))),
                                    }),
                            )
                            .child(thumbnail(track.thumb.clone(), THUMB_SIZE).ml(px(-1.)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_color(rgb(if is_current { palette().hover } else { TEXT }))
                                            .when(is_current, |d| {
                                                d.font_weight(gpui::FontWeight::SEMIBOLD)
                                            })
                                            .child(track.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_sm()
                                            .text_color(rgb(if track.artist.is_some() {
                                                MUTED
                                            } else {
                                                DIM
                                            }))
                                            .child(artist),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_sm()
                                    .text_color(rgb(MUTED))
                                    .child(track.duration.map(format_time).unwrap_or_default()),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.play_index(ix, cx)))
                            // ---- drag to reorder ----
                            .relative()
                            .when(dragging_from == Some(ix), |d| d.opacity(0.35))
                            .when_some(indicator, |d, at_top| {
                                // Accent line marking where the song will land.
                                d.child(
                                    div()
                                        .absolute()
                                        .left(px(12.))
                                        .right(px(12.))
                                        .h(px(2.))
                                        .rounded_full()
                                        .bg(rgb(palette().accent))
                                        .map(|l| if at_top { l.top(px(-1.)) } else { l.bottom(px(-1.)) }),
                                )
                            })
                            .on_drag(
                                DraggedTrack {
                                    ix,
                                    title: track.title.clone(),
                                    artist: track.artist.clone(),
                                    grab: Point::default(),
                                },
                                |dragged, grab, _, cx| {
                                    let mut card = dragged.clone();
                                    card.grab = grab;
                                    cx.new(|_| card)
                                },
                            )
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.playlist_scroll)
        .flex_1()
        // Drag tracking lives on the list rather than the rows, so the gap
        // stays right while auto-scroll slides rows under a still pointer.
        .on_drag_move(cx.listener(|this, ev: &DragMoveEvent<DraggedTrack>, _, cx| {
            let from = ev.drag(cx).ix;
            let drag = this.drag.get_or_insert(PlaylistDrag {
                from,
                gap: None,
                pointer: ev.event.position,
                list: ev.bounds,
                last_frame: None,
            });
            drag.pointer = ev.event.position;
            drag.list = ev.bounds;
            this.context_menu = None;
            this.update_drop_gap();
            cx.notify();
        }))
        .on_drop(cx.listener(|this, dragged: &DraggedTrack, _, cx| {
            if let Some(gap) = this.drag.take().and_then(|d| d.gap) {
                this.move_track(dragged.ix, gap, cx);
            }
            cx.notify();
        }))
        // The menu is pinned to where it opened; scrolling would strand it.
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
            this.close_context_menu(cx);
            this.playlist_smooth.on_scroll(ev.delta.precise());
            cx.notify();
        }))
        .into_any_element()
    }

    /// The right-click menu for a playlist row, floating above everything.
    fn render_context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.context_menu.as_ref()?;
        let ix = menu.track;
        let track = self.tracks.get(ix)?;
        let is_current = self.current == Some(ix);
        let playing_this = is_current && self.active;
        let paused = self.engine.as_ref().is_some_and(|e| e.is_paused());

        let (play_icon, play_label) = match (playing_this, paused) {
            (true, false) => (Icon::Pause, "Pause"),
            (true, true) => (Icon::Play, "Resume"),
            _ => (Icon::Play, "Play"),
        };

        // Each item runs its action, then closes the menu.
        let item = |id: &'static str,
                    glyph: Icon,
                    label: &'static str,
                    enabled: bool,
                    danger: bool,
                    action: fn(&mut Self, usize, &mut Context<Self>),
                    cx: &mut Context<Self>| {
            let fg = match (enabled, danger) {
                (false, _) => DIM,
                (true, true) => ERROR,
                (true, false) => TEXT,
            };
            div()
                .id(id)
                .flex()
                .items_center()
                .gap_3()
                .h(px(32.))
                .px_3()
                .rounded_md()
                .text_sm()
                .text_color(rgb(fg))
                .child(icon(glyph, 16., if enabled { if danger { ERROR } else { MUTED } } else { DIM }))
                .child(label)
                .when(enabled, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.bg(rgb(if danger { 0x3a2328 } else { palette().row_active })))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            action(this, ix, cx);
                            cx.notify();
                        }))
                })
        };
        let separator = || div().h(px(1.)).mx_2().my_1().bg(rgb(TRACK_BG));

        let header = div()
            .flex()
            .flex_col()
            .px_3()
            .pt_1()
            .pb_2()
            .max_w(px(240.))
            .child(div().truncate().text_sm().font_weight(gpui::FontWeight::SEMIBOLD).child(track.title.clone()))
            .when_some(track.artist.clone(), |d, artist| {
                d.child(div().truncate().text_xs().text_color(rgb(MUTED)).child(artist))
            });

        let body = div()
            .id("context-menu")
            .occlude()
            .min_w(px(220.))
            .p_1()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .rounded_lg()
            .shadow_lg()
            .child(header)
            .child(separator())
            .child(item(
                "menu-play",
                play_icon,
                play_label,
                true,
                false,
                |this, ix, cx| {
                    if this.current == Some(ix) && this.active {
                        this.toggle_play(cx)
                    } else {
                        this.play_index(ix, cx)
                    }
                },
                cx,
            ))
            .child(item(
                "menu-next",
                Icon::Next,
                "Play next",
                !is_current,
                false,
                |this, ix, cx| this.play_next(ix, cx),
                cx,
            ))
            .child(separator())
            .child(item(
                "menu-reveal",
                Icon::Folder,
                "Show in folder",
                true,
                false,
                |this, ix, cx| {
                    if let Some(t) = this.tracks.get(ix) {
                        cx.reveal_path(&t.path);
                    }
                },
                cx,
            ))
            .child(item(
                "menu-copy",
                Icon::Copy,
                "Copy file path",
                true,
                false,
                |this, ix, cx| {
                    if let Some(t) = this.tracks.get(ix) {
                        let path = t.path.display().to_string();
                        cx.write_to_clipboard(ClipboardItem::new_string(path));
                    }
                },
                cx,
            ))
            .child(separator())
            .child(item(
                "menu-remove",
                Icon::Trash,
                "Remove from playlist",
                true,
                true,
                |this, ix, cx| this.remove_track(ix, cx),
                cx,
            ))
            // Any press outside the menu dismisses it.
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_context_menu(cx)));

        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(px(8.))
                    .child(body),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    fn render_lyrics(&self, cx: &mut Context<Self>) -> AnyElement {
        let message = |title: &str, hint: &str| {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1()
                .px_8()
                .text_color(rgb(MUTED))
                .child(icon(Icon::Lyrics, 48., TRACK_BG))
                .child(div().h(px(8.)))
                .child(title.to_string())
                .child(div().text_sm().text_center().child(hint.to_string()))
                .into_any_element()
        };

        if self.current.is_none() || (!self.active && self.meta.is_none()) {
            return message("Nothing playing", "Play a track to see its lyrics.");
        }
        let Some(meta) = &self.meta else {
            return message("Loading lyrics…", "");
        };
        let Some(loaded) = &meta.lyrics else {
            return message(
                "No lyrics found",
                "Put a .lrc or .txt file with the same name next to the track, \
                 or embed lyrics in the file's tags.",
            );
        };

        let label = match loaded.lyrics {
            Lyrics::Synced(_) => format!("Synced · {}", loaded.source),
            Lyrics::Plain(_) => format!("Unsynced · {}", loaded.source),
        };

        let anim = &self.lyrics_anim;

        // The scroll container's children are exactly the lyric lines, so
        // `ScrollHandle::bounds_for_item(i)` is line `i`.
        let list = div()
            .id("lyrics")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&anim.scroll)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                // Reading ahead by hand: stop following the song until the
                // next line change.
                this.lyrics_anim.release_scroll();
                this.lyrics_smooth.on_scroll(ev.delta.precise());
                cx.notify();
            }))
            .flex()
            .flex_col()
            .px_10();

        let list = match &loaded.lyrics {
            Lyrics::Synced(lines) => {
                // Pad so the first and last lines can reach the anchor too.
                let view_h = anim.scroll.bounds().size.height;
                let current = anim.current();
                let sweep = self.current_sweep();
                let lyric_size = self.settings.lyrics_size.px();

                list.pt(view_h * lyrics_anim::ANCHOR)
                    .pb(view_h * (1. - lyrics_anim::ANCHOR))
                    .children(lines.iter().enumerate().map(|(i, line)| {
                        // Only brightness changes: every line has the same
                        // size and weight, so nothing reflows or jumps.
                        let rest = if current.is_some_and(|c| i < c) {
                            LYRIC_ALPHA_SUNG
                        } else {
                            LYRIC_ALPHA_UPCOMING
                        };
                        let emphasis = anim.emphasis(i);
                        // How far the sweep has got through this line:
                        // sung lines are fully lit, upcoming ones not at all.
                        let progress = match current {
                            Some(c) if i < c => 1.,
                            Some(c) if i == c => sweep.unwrap_or(1.),
                            _ => 0.,
                        };
                        // The highlight crossfade (emphasis) scales both
                        // levels, so a line fades in and out as a whole.
                        let lit = lerp(rest, 1.0, emphasis);
                        let unlit = lerp(rest, LYRIC_ALPHA_UNSUNG, emphasis);
                        let base = if progress >= 1. { lit } else { unlit };
                        let time = line.time;

                        div()
                            .id(("lyric", i))
                            .w_full()
                            .py(px(10.))
                            .text_size(px(lyric_size))
                            .line_height(relative(1.3))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(with_alpha(TEXT, base))
                            .cursor_pointer()
                            .when(emphasis < 0.5, |d| {
                                d.hover(|s| s.text_color(with_alpha(TEXT, LYRIC_ALPHA_HOVER)))
                            })
                            .map(|d| {
                                if line.text.is_empty() {
                                    // Empty LRC lines mark instrumental
                                    // breaks: the note brightens instead.
                                    d.child(icon_tinted(
                                        Icon::Music,
                                        lyric_size,
                                        with_alpha(TEXT, lerp(unlit, lit, progress)),
                                    ))
                                } else if progress > 0. && progress < 1. && lit > unlit {
                                    // Mid-wipe: the normal text is the dim
                                    // copy; a canvas the same size paints the
                                    // lit part over it, clipped to the edge.
                                    let text: SharedString = line.text.clone().into();
                                    let (unlit, lit) = (with_alpha(TEXT, unlit), with_alpha(TEXT, lit));
                                    d.child(
                                        div().relative().w_full().child(text.clone()).child(
                                            canvas(
                                                |_, _, _| {},
                                                move |bounds, _, window, cx| {
                                                    lyric_sweep::paint_lit(
                                                        &text, progress, unlit, lit, bounds,
                                                        window, cx,
                                                    )
                                                },
                                            )
                                            .absolute()
                                            .top_0()
                                            .left_0()
                                            .size_full(),
                                        ),
                                    )
                                } else {
                                    d.child(line.text.clone())
                                }
                            })
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.seek_to_lyric(time, cx)),
                            )
                    }))
            }
            Lyrics::Plain(lines) => {
                let plain_size = self.settings.lyrics_size.plain_px();
                list.py(px(LYRIC_EDGE_FADE)).children(
                    lines.iter().enumerate().map(move |(i, line)| {
                        div()
                            .id(("lyric", i))
                            .w_full()
                            .text_size(px(plain_size))
                            .line_height(relative(1.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(with_alpha(TEXT, 0.85))
                            // A space keeps blank verse separators at full height.
                            .child(if line.is_empty() { " ".to_string() } else { line.clone() })
                    }),
                )
            }
        };

        // Soft fades at the top and bottom edges, so lines dissolve into
        // the background instead of being cut off. They have no mouse
        // handlers, so clicks and scrolling pass straight through.
        let edge = |top: bool| {
            let solid = linear_color_stop(with_alpha(BG, 1.), 0.);
            let clear = linear_color_stop(with_alpha(BG, 0.), 1.);
            div()
                .absolute()
                .left_0()
                .right_0()
                .h(px(LYRIC_EDGE_FADE))
                .map(|d| if top { d.top_0() } else { d.bottom_0() })
                .bg(linear_gradient(if top { 180. } else { 0. }, solid, clear))
        };

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .justify_end()
                    .px_4()
                    .pt_2()
                    .text_xs()
                    .text_color(rgb(DIM))
                    .child(label),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .child(edge(true))
                    .child(edge(false)),
            )
            .into_any_element()
    }

    /// Pill button that swaps the main area between playlist and lyrics.
    /// A dot marks tracks that have lyrics while the playlist is showing.
    fn render_lyrics_toggle(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let on = self.show_lyrics;
        let has_lyrics = self.lyrics().is_some();
        let (bg, hover, fg) = if on {
            (palette().row_active, palette().soft_hover, palette().accent)
        } else {
            (BUTTON, BUTTON_HOVER, TEXT)
        };
        div()
            .id("lyrics-toggle")
            .relative()
            .flex()
            .items_center()
            .gap_2()
            .h(px(32.))
            .px_3()
            .rounded_full()
            .bg(rgb(bg))
            .hover(move |s| s.bg(rgb(hover)))
            .cursor_pointer()
            .text_sm()
            .text_color(rgb(fg))
            .child(icon(Icon::Lyrics, 16., fg))
            .child("Lyrics")
            .when(has_lyrics && !on, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(4.))
                        .right(px(6.))
                        .size(px(6.))
                        .rounded_full()
                        .bg(rgb(palette().accent)),
                )
            })
            .on_click(cx.listener(|this, _, _, cx| this.toggle_lyrics(cx)))
    }

    fn render_album_art(&self) -> impl IntoElement {
        let frame = div()
            .flex_none()
            .size(px(ART_SIZE))
            .rounded_lg()
            .overflow_hidden()
            .bg(rgb(TRACK_BG));

        match self.meta.as_ref().and_then(|m| m.art.clone()) {
            Some(art) => frame.child(img(art).size_full().object_fit(ObjectFit::Cover)),
            None => frame
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::Music, 44., MUTED)),
        }
    }

    fn render_now_playing(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let track = self.current.and_then(|ix| self.tracks.get(ix));
        let title: SharedString = track
            .map(|t| t.title.clone())
            .unwrap_or_else(|| "Nothing playing".into());
        let subtitle: SharedString = track.and_then(Track::byline).unwrap_or_default();

        // While dragging, show where the seek will land rather than the
        // current playback position.
        let fraction = match (self.seek_preview, self.duration) {
            (Some(preview), _) => preview,
            (None, Some(d)) if !d.is_zero() => {
                (self.position.as_secs_f32() / d.as_secs_f32()).min(1.0)
            }
            _ => 0.0,
        };
        let shown_position = match (self.seek_preview, self.duration) {
            (Some(preview), Some(d)) => d.mul_f32(preview),
            _ => self.position,
        };
        let total = self
            .duration
            .map(format_time)
            .unwrap_or_else(|| "--:--".into());

        let seek_bar = slider(
            "seek",
            fraction,
            6.,
            self.can_seek(),
            self.dragging == Some(SliderKind::Seek),
            self.seek_bounds.clone(),
        )
        .w_full()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.begin_drag(SliderKind::Seek, ev.position, cx)
            }),
        );

        div()
            .flex()
            .gap_4()
            .px_4()
            .pt_4()
            .child(self.render_album_art())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_end()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .truncate()
                            .child(subtitle),
                    )
                    .child(div().h(px(8.)))
                    .child(seek_bar)
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .child(format_time(shown_position))
                            .child(total),
                    ),
            )
    }

    fn render_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let volume = self.volume();

        let volume_bar = slider(
            "volume",
            volume,
            4.,
            self.engine.is_some(),
            self.dragging == Some(SliderKind::Volume),
            self.volume_bounds.clone(),
        )
        .w(px(130.))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.begin_drag(SliderKind::Volume, ev.position, cx)
            }),
        );

        let volume_icon = if volume <= 0.0 {
            Icon::VolumeMute
        } else if volume < 0.5 {
            Icon::VolumeLow
        } else {
            Icon::VolumeHigh
        };
        let play_icon = if self.is_playing() { Icon::Pause } else { Icon::Play };

        // Three columns with equal flex so the transport stays centred.
        div()
            .flex()
            .items_center()
            .px_4()
            .py_3()
            .child(div().flex_1().flex().items_center().child(self.render_lyrics_toggle(cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        mode_button("shuffle", Icon::Shuffle, self.shuffle)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_shuffle(cx))),
                    )
                    .child(
                        round_button("stop", Icon::Stop, 36., 16., BUTTON, BUTTON_HOVER, TEXT)
                            .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
                    )
                    .child(
                        round_button("prev", Icon::Prev, 36., 18., BUTTON, BUTTON_HOVER, TEXT)
                            .on_click(cx.listener(|this, _, _, cx| this.prev(cx))),
                    )
                    .child(
                        round_button("play", play_icon, 48., 22., palette().accent, palette().hover, 0xffffff)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_play(cx))),
                    )
                    .child(
                        round_button("next", Icon::Next, 36., 18., BUTTON, BUTTON_HOVER, TEXT)
                            .on_click(cx.listener(|this, _, _, cx| this.next(cx))),
                    )
                    .child(
                        mode_button(
                            "repeat",
                            if self.repeat == Repeat::One { Icon::RepeatOne } else { Icon::Repeat },
                            self.repeat != Repeat::Off,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.cycle_repeat(cx))),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(
                        round_button("mute", volume_icon, 30., 18., PANEL, BUTTON, MUTED)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_mute(cx))),
                    )
                    .child(volume_bar)
                    .child(
                        div()
                            .w(px(36.))
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .child(format!("{}%", (volume * 100.).round() as u32)),
                    ),
            )
    }
}

impl Render for MusicPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.step_lyrics(window);
        self.step_smooth_scroll(window);
        self.sync_window_title(window);
        // A drag released outside the playlist never reaches `on_drop`.
        if self.drag.is_some() && !cx.has_active_drag() {
            self.drag = None;
        }
        self.step_autoscroll(window);
        div()
            .track_focus(&self.focus_handle)
            .key_context("MusicPlayer")
            .on_action(cx.listener(|this, _: &PlayPause, _, cx| {
                if !this.show_settings {
                    this.toggle_play(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextTrack, _, cx| {
                if !this.show_settings {
                    this.next(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &PrevTrack, _, cx| {
                if !this.show_settings {
                    this.prev(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleLyrics, _, cx| {
                if !this.show_settings {
                    this.toggle_lyrics(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseMenu, _, cx| {
                this.close_context_menu(cx);
                this.close_settings(cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| this.toggle_settings(cx)))
            .on_action(cx.listener(|this, _: &ToggleShuffle, _, cx| {
                if !this.show_settings {
                    this.toggle_shuffle(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CycleRepeat, _, cx| {
                if !this.show_settings {
                    this.cycle_repeat(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &VolumeUp, _, cx| {
                if !this.show_settings {
                    let v = this.volume();
                    this.set_volume(v + 0.05, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &VolumeDown, _, cx| {
                if !this.show_settings {
                    let v = this.volume();
                    this.set_volume(v - 0.05, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Quit, _, cx| {
                this.save_settings_if_changed();
                cx.quit();
            }))
            // Drag tracking lives on the root so it keeps working when the
            // pointer leaves the slider during a drag.
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.dragging.is_some() {
                    if ev.pressed_button == Some(MouseButton::Left) {
                        this.update_drag(ev.position, cx);
                    } else {
                        // Button was released somewhere we did not see.
                        this.end_drag(cx);
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging.is_some() {
                        this.end_drag(cx)
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging.is_some() {
                        this.end_drag(cx)
                    }
                }),
            )
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .child(self.render_header(cx))
            .map(|d| {
                if self.show_lyrics {
                    d.child(self.render_lyrics(cx))
                } else {
                    d.child(self.render_playlist(cx))
                }
            })
            .when_some(self.status.clone(), |d, status| {
                d.child(
                    div()
                        .px_4()
                        .py_1()
                        .text_sm()
                        .text_color(rgb(ERROR))
                        .child(status),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .bg(rgb(PANEL))
                    .border_t_1()
                    .border_color(Hsla::from(rgb(TRACK_BG)))
                    .child(self.render_now_playing(cx))
                    .child(self.render_controls(cx)),
            )
            .when(!self.show_lyrics, |d| d.children(self.render_context_menu(cx)))
            .children(self.render_settings(cx))
    }
}

/// A horizontal slider: a rounded track, a filled portion and a round thumb.
/// The caller attaches the mouse-down handler; `bounds` is filled in during
/// paint so mouse positions can be turned into a 0..=1 fraction.
fn slider(
    id: &'static str,
    fraction: f32,
    track_height: f32,
    enabled: bool,
    active: bool,
    bounds: Rc<Cell<Bounds<Pixels>>>,
) -> Stateful<Div> {
    const HIT_HEIGHT: f32 = 18.;
    let thumb = if active { 14. } else { 12. };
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

/// Horizontal position of `point` within `bounds`, as 0..=1.
fn fraction_in(bounds: Bounds<Pixels>, point: Point<Pixels>) -> f32 {
    let width = f32::from(bounds.size.width);
    if width <= 0. {
        return 0.;
    }
    (f32::from(point.x - bounds.origin.x) / width).clamp(0.0, 1.0)
}

/// Icon + label button used in the header.
fn button(id: &'static str, glyph: Icon, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_1()
        .rounded_md()
        .bg(rgb(BUTTON))
        .hover(|s| s.bg(rgb(BUTTON_HOVER)))
        .cursor_pointer()
        .child(icon(glyph, 16., TEXT))
        .child(label)
}

/// Circular icon-only button. GPUI allows one `.hover()` per element, so
/// both colours are passed in.
fn round_button(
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

/// A flat on/off button (shuffle, repeat): muted when off; accent-coloured
/// with a small dot underneath when on, like most music players.
fn mode_button(id: &'static str, glyph: Icon, on: bool) -> Stateful<Div> {
    round_button(id, glyph, 36., 18., PANEL, BUTTON, if on { palette().accent } else { MUTED })
        .relative()
        .when(on, |d| {
            d.child(
                div()
                    .absolute()
                    .bottom(px(1.))
                    .left(px(16.))
                    .size(px(4.))
                    .rounded_full()
                    .bg(rgb(palette().accent)),
            )
        })
}

fn format_time(d: Duration) -> String {
    let secs = d.as_secs();
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

/// Case-insensitive natural sort ("2 - Track" before "10 - Track").
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    while let (Some(&ac), Some(&bc)) = (ai.peek(), bi.peek()) {
        if ac.is_ascii_digit() && bc.is_ascii_digit() {
            let take_digits = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                let mut s = String::new();
                while let Some(&c) = it.peek() {
                    if c.is_ascii_digit() {
                        s.push(c);
                        it.next();
                    } else {
                        break;
                    }
                }
                s
            };
            let (da, db) = (take_digits(&mut ai), take_digits(&mut bi));
            let (ta, tb) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
            let ord = ta
                .len()
                .cmp(&tb.len())
                .then_with(|| ta.cmp(tb))
                .then_with(|| da.len().cmp(&db.len()));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let ord = ac.to_ascii_lowercase().cmp(&bc.to_ascii_lowercase());
            if ord != Ordering::Equal {
                return ord;
            }
            ai.next();
            bi.next();
        }
    }
    ai.peek().is_some().cmp(&bi.peek().is_some())
}

/// Add `path` (a file, or every audio file under a directory) to `out`, sorted naturally.
fn collect_audio_paths(path: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if path.is_file() {
        if is_audio_file(path) {
            out.push(path.to_path_buf());
        }
        return;
    }
    if depth > 8 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    children.sort_by(|a, b| {
        let a_name = a.file_name().map(|s| s.to_string_lossy()).unwrap_or_default();
        let b_name = b.file_name().map(|s| s.to_string_lossy()).unwrap_or_default();
        natural_cmp(&a_name, &b_name)
    });
    for child in children {
        collect_audio_paths(&child, out, depth + 1);
    }
}

fn main() {
    application().with_assets(Assets).run(|cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("space", PlayPause, Some("MusicPlayer")),
            KeyBinding::new("right", NextTrack, Some("MusicPlayer")),
            KeyBinding::new("left", PrevTrack, Some("MusicPlayer")),
            KeyBinding::new("up", VolumeUp, Some("MusicPlayer")),
            KeyBinding::new("down", VolumeDown, Some("MusicPlayer")),
            KeyBinding::new("l", ToggleLyrics, Some("MusicPlayer")),
            KeyBinding::new("escape", CloseMenu, Some("MusicPlayer")),
            KeyBinding::new("s", ToggleShuffle, Some("MusicPlayer")),
            KeyBinding::new("r", CycleRepeat, Some("MusicPlayer")),
            KeyBinding::new("ctrl-,", OpenSettings, Some("MusicPlayer")),
            KeyBinding::new("ctrl-q", Quit, None),
            KeyBinding::new("cmd-q", Quit, None),
        ]);

        let bounds = Bounds::centered(None, size(px(760.), px(620.)), cx);
        let player_entity = Rc::new(std::cell::OnceCell::new());
        let window_player = Rc::clone(&player_entity);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(APP_NAME.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |window, cx| {
                let entity = cx.new(|cx| MusicPlayer::new(window, cx));
                let _ = window_player.set(entity.downgrade());
                entity
            },
        )
        .detach_and_log_err(cx);

        let quit_player = Rc::clone(&player_entity);
        cx.on_action(move |_: &Quit, cx| {
            if let Some(player) = quit_player.get() {
                player
                    .update(cx, |this, _| {
                        this.save_settings_if_changed();
                    })
                    .ok();
            }
            cx.quit();
        });

        // Flush settings and quit when the window is closed.
        cx.on_window_closed(move |cx, _| {
            if let Some(player) = player_entity.get() {
                player
                    .update(cx, |this, _| {
                        this.save_settings_if_changed();
                    })
                    .ok();
            }
            cx.quit();
        })
        .detach();
        cx.activate(true);
    });
}


#[cfg(test)]
mod tests {
    use super::{
        AUTOSCROLL_MAX_SPEED, AUTOSCROLL_ZONE, autoscroll_velocity, gap_at, natural_cmp,
        shifted_index,
    };

    #[test]
    fn natural_sort_orders_track_numbers_and_case() {
        let mut names = vec!["10 - Ten.mp3", "2 - Two.mp3", "1 - One.mp3", "zebra.mp3", "Alpha.mp3"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["1 - One.mp3", "2 - Two.mp3", "10 - Ten.mp3", "Alpha.mp3", "zebra.mp3"]);
    }

    #[test]
    fn autoscroll_only_in_edge_zones_and_ramps_up() {
        let (top, bottom) = (100., 600.);
        // Middle of the list: still.
        assert_eq!(autoscroll_velocity(350., top, bottom), 0.);
        // Just inside the zones: slow, in the right direction.
        let near_top = autoscroll_velocity(top + AUTOSCROLL_ZONE - 5., top, bottom);
        let near_bottom = autoscroll_velocity(bottom - AUTOSCROLL_ZONE + 5., top, bottom);
        assert!(near_top < 0. && near_top > -AUTOSCROLL_MAX_SPEED * 0.1);
        assert!(near_bottom > 0. && near_bottom < AUTOSCROLL_MAX_SPEED * 0.1);
        // At the edge and beyond it: full speed, never more.
        assert_eq!(autoscroll_velocity(top, top, bottom), -AUTOSCROLL_MAX_SPEED);
        assert_eq!(autoscroll_velocity(bottom + 200., top, bottom), AUTOSCROLL_MAX_SPEED);
        // Deeper into the zone is faster.
        assert!(autoscroll_velocity(590., top, bottom) > autoscroll_velocity(570., top, bottom));
    }

    #[test]
    fn gap_is_nearest_row_boundary() {
        assert_eq!(gap_at(0., 50., 3), 0);
        assert_eq!(gap_at(24., 50., 3), 0); // top half of row 0
        assert_eq!(gap_at(26., 50., 3), 1); // bottom half of row 0
        assert_eq!(gap_at(140., 50., 3), 3); // bottom half of the last row
        assert_eq!(gap_at(900., 50., 3), 3); // empty space below the rows
        assert_eq!(gap_at(-10., 50., 3), 0);
    }

    /// Simulate the move on a real Vec and check every index follows its item.
    #[test]
    fn shifted_index_tracks_items() {
        for len in 1..7 {
            for from in 0..len {
                for to in 0..len {
                    let mut v: Vec<usize> = (0..len).collect();
                    let item = v.remove(from);
                    v.insert(to, item);
                    for ix in 0..len {
                        assert_eq!(
                            v[shifted_index(ix, from, to)],
                            ix,
                            "len {len}, move {from}->{to}, index {ix}"
                        );
                    }
                }
            }
        }
    }
}