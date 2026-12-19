//! User settings, saved as JSON in the user's app-data folder
//! (`%APPDATA%\V.IV Player\settings.json` on Windows).
//!
//! Every field has a default and unknown fields are ignored, so files from
//! older or newer versions still load. A file that can't be read at all
//! is simply replaced by defaults.

use std::{
    cell::Cell,
    io::Write as _,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering as AtomicOrdering},
    },
};

use serde::{Deserialize, Serialize};

use crate::{
    app::state::QueueSource,
    audio::playback::Repeat,
    library::SongSort,
    theme::{PANEL, text_on},
    ui::color_picker::blend_rgb,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // ---- playback & library (remembered automatically) ----
    pub volume: f32,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// Reopen the last playback queue on launch.
    pub restore_playlist: bool,
    pub playlist: Vec<PathBuf>,
    /// What the queue refills from. Missing in files from older versions.
    pub(crate) queue_source: Option<QueueSource>,
    /// How many songs right after the first were added by hand.
    pub(crate) added_by_hand: usize,
    /// The selected song, by path so it survives missing files.
    pub last_track: Option<PathBuf>,
    /// Playback position in milliseconds inside `last_track` when last closed.
    pub last_position_ms: u64,
    /// Play every song at about the same loudness.
    #[serde(alias = "replay_gain")]
    pub normalize: bool,
    /// Seconds one song overlaps the next; 0 turns crossfading off.
    pub crossfade_secs: u32,
    pub song_sort: SongSort,
    pub song_sort_asc: bool,
    pub show_remaining_time: bool,
    /// True once first-run migration / Music-folder check has completed.
    pub library_initialized: bool,

    // ---- lyrics ----
    /// The karaoke wipe across the current line.
    pub karaoke: bool,
    /// Wipe speed, in seconds per letter.
    pub karaoke_pace: f32,
    /// Shift all lyrics in time. Positive shows them earlier, for lyric
    /// files that run late.
    pub lyrics_offset_ms: i32,
    pub lyrics_size: LyricsSize,

    // ---- appearance ----
    pub accent: Accent,
    /// Remembered custom RGB accent colour (`0xRRGGBB`) when switching between presets and Custom.
    pub custom_accent: u32,
    /// Sidebar width set by dragging its edge, in unscaled logical pixels
    /// (the window-size UI scale is applied on top).
    pub sidebar_width: f32,
    /// Remembered window position, size, and maximized state.
    pub window_bounds: Option<SavedWindowBounds>,
}

/// Serializable window geometry remembered across launches.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedWindowBounds {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

/// The smallest the window gets.
pub const WINDOW_MIN_WIDTH: f32 = 840.;
pub const WINDOW_MIN_HEIGHT: f32 = 560.;

/// Sidebar width limits and default, in unscaled logical pixels.
pub const SIDEBAR_MIN: f32 = 220.;
pub const SIDEBAR_MAX: f32 = 480.;
pub const SIDEBAR_DEFAULT: f32 = 284.;

impl Default for Settings {
    fn default() -> Self {
        Self {
            volume: 0.7,
            shuffle: false,
            repeat: Repeat::Off,
            restore_playlist: true,
            playlist: Vec::new(),
            queue_source: None,
            added_by_hand: 0,
            last_track: None,
            last_position_ms: 0,
            normalize: false,
            crossfade_secs: 0,
            song_sort: SongSort::Title,
            song_sort_asc: true,
            show_remaining_time: false,
            library_initialized: false,
            karaoke: true,
            karaoke_pace: PACE_DEFAULT,
            lyrics_offset_ms: 0,
            lyrics_size: LyricsSize::Medium,
            accent: Accent::Blue,
            custom_accent: 0x5b8cff,
            sidebar_width: SIDEBAR_DEFAULT,
            window_bounds: None,
        }
    }
}

/// Longest crossfade, in seconds.
pub const CROSSFADE_MAX: u32 = 12;
/// Karaoke pace range and step, in seconds per letter.
pub const PACE_MIN: f32 = 0.04;
pub const PACE_MAX: f32 = 0.15;
pub const PACE_DEFAULT: f32 = 0.075;
/// Lyrics offset range and step.
pub const OFFSET_LIMIT_MS: i32 = 5000;
pub const OFFSET_STEP_MS: i32 = 100;

impl Settings {
    /// Where settings live: the OS's per-user app-data folder.
    pub fn path() -> Option<PathBuf> {
        let base = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("XDG_CONFIG_HOME"))
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".config")))?;
        Some(base.join("V.IV Player").join("settings.json"))
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<Settings>(&s).ok())
            .map(Settings::sanitized)
            .unwrap_or_default()
    }

    /// A place in line for [`Self::save_in_turn`]. Take it along with the
    /// settings to save, before handing them to another thread.
    pub fn next_turn() -> u64 {
        static TURN: AtomicU64 = AtomicU64::new(1);
        TURN.fetch_add(1, AtomicOrdering::Relaxed)
    }

    pub fn save(&self) -> std::io::Result<()> {
        self.save_in_turn(Self::next_turn())
    }

    /// Save, unless settings with a later turn have been saved already.
    pub fn save_in_turn(&self, turn: u64) -> std::io::Result<()> {
        static LAST_SAVED: Mutex<u64> = Mutex::new(0);
        match Self::path() {
            Some(path) => self.save_to(&path, turn, &LAST_SAVED),
            None => Ok(()),
        }
    }

    fn save_to(&self, path: &Path, turn: u64, last_saved: &Mutex<u64>) -> std::io::Result<()> {
        static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

        let mut last_saved = last_saved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if turn < *last_saved {
            return Ok(());
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        // Write to a unique temp file then rename atomically.
        let seq = TMP_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
        let pid = std::process::id();
        let tmp = path.with_file_name(format!("settings.json.{pid}.{seq}.tmp"));
        let write_res = (|| -> std::io::Result<()> {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(json.as_bytes())?;
            file.sync_all()?;
            Ok(())
        })();
        if let Err(err) = write_res {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }
        if let Err(err) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }
        *last_saved = turn;
        Ok(())
    }

    /// Clamp values a hand-edited file might have pushed out of range.
    fn sanitized(mut self) -> Self {
        self.volume = if self.volume.is_finite() {
            self.volume.clamp(0., 1.)
        } else {
            0.7
        };
        self.crossfade_secs = self.crossfade_secs.min(CROSSFADE_MAX);
        self.karaoke_pace = if self.karaoke_pace.is_finite() {
            self.karaoke_pace.clamp(PACE_MIN, PACE_MAX)
        } else {
            PACE_DEFAULT
        };
        self.lyrics_offset_ms = self
            .lyrics_offset_ms
            .clamp(-OFFSET_LIMIT_MS, OFFSET_LIMIT_MS);
        self.custom_accent &= 0x00ff_ffff;
        if let Accent::Custom(c) = &mut self.accent {
            *c &= 0x00ff_ffff;
        }
        self.sidebar_width = if self.sidebar_width.is_finite() {
            self.sidebar_width.clamp(SIDEBAR_MIN, SIDEBAR_MAX)
        } else {
            SIDEBAR_DEFAULT
        };
        if let Some(wb) = &mut self.window_bounds {
            let valid = wb.x.is_finite()
                && wb.y.is_finite()
                && wb.width.is_finite()
                && wb.height.is_finite()
                && wb.width >= 640.
                && wb.height >= 460.
                && wb.x > -16_000.
                && wb.y > -16_000.;
            wb.width = wb.width.max(WINDOW_MIN_WIDTH);
            wb.height = wb.height.max(WINDOW_MIN_HEIGHT);
            if !valid {
                self.window_bounds = None;
            }
        }
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LyricsSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl LyricsSize {
    pub const ALL: [LyricsSize; 3] = [LyricsSize::Small, LyricsSize::Medium, LyricsSize::Large];

    pub fn px(self) -> f32 {
        match self {
            LyricsSize::Small => 26.,
            LyricsSize::Medium => 32.,
            LyricsSize::Large => 40.,
        }
    }

    pub fn plain_px(self) -> f32 {
        match self {
            LyricsSize::Small => 20.,
            LyricsSize::Medium => 24.,
            LyricsSize::Large => 30.,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LyricsSize::Small => "Small",
            LyricsSize::Medium => "Medium",
            LyricsSize::Large => "Large",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Accent {
    #[default]
    Blue,
    /// For a certain Vesper.
    Rust,
    Green,
    Purple,
    Pink,
    /// User-picked 24-bit RGB colour (`0xRRGGBB`).
    Custom(u32),
}

/// The colours that follow the accent choice.
pub struct Palette {
    pub accent: u32,
    pub hover: u32,
    /// A dark tint of the accent, behind whatever a song is dragged over.
    pub tint: u32,
    /// Text and icons drawn on the accent.
    pub on_accent: u32,
}

impl Accent {
    pub const ALL: [Accent; 5] = [
        Accent::Blue,
        Accent::Rust,
        Accent::Green,
        Accent::Purple,
        Accent::Pink,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Accent::Blue => "Blue",
            Accent::Rust => "Rust",
            Accent::Green => "Green",
            Accent::Purple => "Purple",
            Accent::Pink => "Pink",
            Accent::Custom(_) => "Custom",
        }
    }

    pub fn palette(self) -> Palette {
        let accent = match self {
            Accent::Blue => 0x5b8cff,
            Accent::Rust => 0xe0773a,
            Accent::Green => 0x3fbf7f,
            Accent::Purple => 0x9a7bff,
            Accent::Pink => 0xf06292,
            Accent::Custom(raw) => raw & 0x00ff_ffff,
        };
        Palette {
            accent,
            hover: blend_rgb(accent, 0xffffff, 0.22),
            tint: blend_rgb(PANEL, accent, 0.22),
            on_accent: text_on(accent),
        }
    }
}
thread_local! {
    /// The accent in use. UI code runs on one thread, and free helper
    /// functions (buttons, sliders) read it without threading it through.
    static CURRENT_ACCENT: Cell<Accent> = const { Cell::new(Accent::Blue) };
}

pub fn set_accent(accent: Accent) {
    CURRENT_ACCENT.with(|c| c.set(accent));
}

pub fn palette() -> Palette {
    CURRENT_ACCENT.with(std::cell::Cell::get).palette()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_save_does_not_undo_a_newer_one() {
        let dir = std::env::temp_dir().join(format!("viv-settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        let last = Mutex::new(0);
        let at = |last_position_ms| Settings {
            last_position_ms,
            ..Settings::default()
        };
        at(2).save_to(&path, 2, &last).unwrap();
        at(1).save_to(&path, 1, &last).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        let saved: Settings = serde_json::from_str(&saved).unwrap();
        assert_eq!(saved.last_position_ms, 2);
    }

    #[test]
    fn round_trips_through_json() {
        let s = Settings {
            shuffle: true,
            repeat: Repeat::One,
            accent: Accent::Rust,
            lyrics_offset_ms: -300,
            playlist: vec![PathBuf::from("C:/Music/a.flac")],
            ..Settings::default()
        };
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), s);
    }

    #[test]
    fn missing_and_unknown_fields_are_fine() {
        let s: Settings =
            serde_json::from_str(r#"{ "shuffle": true, "from_the_future": 1 }"#).unwrap();
        assert!(s.shuffle);
        assert_eq!(s.karaoke_pace, PACE_DEFAULT);
        assert_eq!(s.accent, Accent::Blue);
    }

    #[test]
    fn the_old_normalize_setting_carries_over() {
        let s: Settings = serde_json::from_str(r#"{ "replay_gain": true }"#).unwrap();
        assert!(s.normalize);
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let s: Settings = serde_json::from_str(
            r#"{ "volume": 7, "karaoke_pace": 9, "lyrics_offset_ms": -99999, "crossfade_secs": 99 }"#,
        )
        .unwrap();
        let s = s.sanitized();
        assert_eq!(s.volume, 1.);
        assert_eq!(s.karaoke_pace, PACE_MAX);
        assert_eq!(s.crossfade_secs, CROSSFADE_MAX);
        assert_eq!(s.lyrics_offset_ms, -OFFSET_LIMIT_MS);
    }

    #[test]
    fn sanitizes_sidebar_width_and_invalid_window_bounds() {
        let bad = Settings {
            sidebar_width: f32::NAN,
            window_bounds: Some(SavedWindowBounds {
                x: 0.,
                y: 0.,
                width: 120.,
                height: 80.,
                maximized: false,
            }),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(bad.sidebar_width, SIDEBAR_DEFAULT);
        assert!(bad.window_bounds.is_none());

        let good_wb = SavedWindowBounds {
            x: 100.,
            y: 80.,
            width: 1400.,
            height: 900.,
            maximized: true,
        };
        let good = Settings {
            sidebar_width: 9999.,
            window_bounds: Some(good_wb),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(good.sidebar_width, SIDEBAR_MAX);
        assert_eq!(good.window_bounds, Some(good_wb));

        // Saved before there was a smallest size: grown to it, same place.
        let small = Settings {
            window_bounds: Some(SavedWindowBounds {
                width: 640.,
                height: 1300.,
                ..good_wb
            }),
            ..Settings::default()
        }
        .sanitized();
        let wb = small.window_bounds.unwrap();
        assert_eq!((wb.width, wb.height), (WINDOW_MIN_WIDTH, 1300.));
        assert_eq!((wb.x, wb.y), (good_wb.x, good_wb.y));
    }
}
