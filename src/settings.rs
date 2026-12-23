//! User settings, saved as `settings.json`.
//!
//! Every field has a default and unknown fields are ignored, so files from
//! older or newer versions still load.

use std::{cell::Cell, time::Duration};

use serde::{Deserialize, Serialize};

use crate::{
    audio::{loudness::LoudnessLevel, playback::Repeat},
    history::stats::Period,
    library::SongSort,
    storage::{Loaded, SETTINGS},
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
    /// Play every song at about the same loudness.
    #[serde(alias = "replay_gain")]
    pub normalize: bool,
    /// How loud that is.
    pub normalize_level: LoudnessLevel,
    /// Seconds one song overlaps the next; 0 turns crossfading off.
    pub crossfade_secs: f32,
    /// Show the audio waveform in the main seek bar.
    pub waveform_seekbar: bool,
    /// Preferred audio output device name (`None` = system default).
    pub output_device: Option<String>,
    pub song_sort: SongSort,
    pub song_sort_asc: bool,
    /// How the songs on an artist's page are sorted. `None` is by album,
    /// oldest first.
    pub artist_sort: Option<SongSort>,
    pub artist_sort_asc: bool,
    pub show_remaining_time: bool,
    /// Keep track of what's played.
    pub play_history: bool,
    /// What the Stats page is about.
    pub stats_period: Period,
    /// True once first-run migration / Music-folder check has completed.
    pub library_initialized: bool,

    // ---- lyrics ----
    /// The karaoke wipe across the current line.
    pub karaoke: bool,
    /// Wipe speed, in seconds per letter.
    pub karaoke_pace: f32,
    /// Slow the wipe down for lines that go on for longer.
    pub karaoke_fit: bool,
    /// Shift all lyrics in time. Positive shows them earlier, for lyric
    /// files that run late.
    pub lyrics_offset_ms: i32,
    pub lyrics_size: LyricsSize,
    /// What to do online when a song has no lyrics.
    pub lyrics_lookup: LyricsLookup,

    // ---- moving background ----
    pub background: BackgroundStyle,
    /// Show it on the Lyrics page. Without it, that has one plain color. Full
    /// screen always shows it.
    pub liquid: bool,
    /// In percent.
    pub liquid_speed: u32,
    /// One of [`LIQUID_FPS`].
    #[serde(rename = "background_fps")]
    pub liquid_fps: u32,
    /// Where that used to be saved, when frames cost more and it was 30 unless
    /// changed.
    #[serde(rename = "liquid_fps", skip_serializing)]
    pub old_liquid_fps: Option<u32>,

    // ---- appearance ----
    pub accent: Accent,
    /// Remembered custom RGB accent colour (`0xRRGGBB`) when switching between presets and Custom.
    pub custom_accent: u32,
    /// Sidebar width set by dragging its edge, in unscaled logical pixels
    /// (the window-size UI scale is applied on top).
    pub sidebar_width: f32,
    /// Show the playing song's cover large in the sidebar when there's room,
    /// instead of small in the player bar. Next to lyrics it always is.
    pub large_cover: bool,
    /// Show the row of albums on an artist's page.
    pub artist_albums: bool,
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
            normalize: false,
            normalize_level: LoudnessLevel::Normal,
            crossfade_secs: 0.,
            waveform_seekbar: false,
            output_device: None,
            song_sort: SongSort::Title,
            song_sort_asc: true,
            artist_sort: None,
            artist_sort_asc: true,
            show_remaining_time: false,
            play_history: true,
            stats_period: Period::default(),
            library_initialized: false,
            karaoke: true,
            karaoke_pace: PACE_DEFAULT,
            karaoke_fit: true,
            lyrics_offset_ms: 0,
            lyrics_size: LyricsSize::Medium,
            lyrics_lookup: LyricsLookup::Off,
            background: BackgroundStyle::Liquid,
            liquid: true,
            liquid_speed: 100,
            liquid_fps: LIQUID_FPS_DEFAULT,
            old_liquid_fps: None,
            accent: Accent::Blue,
            custom_accent: 0x5b8cff,
            sidebar_width: SIDEBAR_DEFAULT,
            large_cover: true,
            artist_albums: false,
            window_bounds: None,
        }
    }
}

/// Longest crossfade and its step, in seconds.
pub const CROSSFADE_MAX: f32 = 12.;
pub const CROSSFADE_STEP: f32 = 0.5;
/// Karaoke pace range and step, in seconds per letter.
pub const PACE_MIN: f32 = 0.04;
pub const PACE_MAX: f32 = 0.15;
pub const PACE_DEFAULT: f32 = 0.075;
/// Lyrics offset range and step.
pub const OFFSET_LIMIT_MS: i32 = 5000;
pub const OFFSET_STEP_MS: i32 = 100;
/// Speed range and step of the moving background, in percent.
pub const LIQUID_SPEED_MIN: u32 = 10;
pub const LIQUID_SPEED_MAX: u32 = 300;
pub const LIQUID_SPEED_STEP: u32 = 10;
/// The most frames a second it can be held to. 0 is every one the monitor
/// shows.
pub const LIQUID_FPS: [u32; 5] = [15, 30, 60, 120, 0];
const LIQUID_FPS_DEFAULT: u32 = 60;

impl Settings {
    /// The time between frames of the moving background, if they're limited.
    pub fn liquid_interval(&self) -> Option<Duration> {
        Duration::from_secs(1).checked_div(self.liquid_fps)
    }

    pub fn load() -> Loaded<Self> {
        let loaded = SETTINGS.load::<Self>();
        Loaded {
            value: loaded.value.sanitized(),
            ..loaded
        }
    }

    /// For a look at them before the player itself loads.
    pub fn peek() -> Self {
        SETTINGS.peek::<Self>().sanitized()
    }

    /// Clamp values a hand-edited file might have pushed out of range.
    fn sanitized(mut self) -> Self {
        self.volume = if self.volume.is_finite() {
            self.volume.clamp(0., 1.)
        } else {
            0.7
        };
        // Whole steps, so stepping down always reaches 0.
        self.crossfade_secs = if self.crossfade_secs.is_finite() {
            ((self.crossfade_secs / CROSSFADE_STEP).round() * CROSSFADE_STEP)
                .clamp(0., CROSSFADE_MAX)
        } else {
            0.
        };
        self.karaoke_pace = if self.karaoke_pace.is_finite() {
            self.karaoke_pace.clamp(PACE_MIN, PACE_MAX)
        } else {
            PACE_DEFAULT
        };
        self.lyrics_offset_ms = self
            .lyrics_offset_ms
            .clamp(-OFFSET_LIMIT_MS, OFFSET_LIMIT_MS);
        // Whole steps, so stepping always comes back to 100%.
        self.liquid_speed = (self.liquid_speed / LIQUID_SPEED_STEP * LIQUID_SPEED_STEP)
            .clamp(LIQUID_SPEED_MIN, LIQUID_SPEED_MAX);
        if let Some(fps) = self.old_liquid_fps.take().filter(|fps| *fps != 30) {
            self.liquid_fps = fps;
        }
        if !LIQUID_FPS.contains(&self.liquid_fps) {
            self.liquid_fps = LIQUID_FPS_DEFAULT;
        }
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

/// Which lyrics to use from online without asking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LyricsLookup {
    #[default]
    Off,
    /// Only those of the same title, artist and length.
    Exact,
    /// Failing that, the first there are.
    First,
}

impl LyricsLookup {
    pub const ALL: [LyricsLookup; 3] =
        [LyricsLookup::Off, LyricsLookup::Exact, LyricsLookup::First];

    pub fn label(self) -> &'static str {
        match self {
            LyricsLookup::Off => "Off",
            LyricsLookup::Exact => "Exact match",
            LyricsLookup::First => "First result",
        }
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

/// What moves behind the lyrics. All but the first follow the music. The
/// shader knows them by number, in this order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackgroundStyle {
    #[default]
    Liquid,
    Aurora,
    Waves,
    Lanterns,
    Nebula,
    Bloom,
    Ribbons,
    Spotlights,
}

impl BackgroundStyle {
    pub const ALL: [BackgroundStyle; 8] = [
        BackgroundStyle::Liquid,
        BackgroundStyle::Aurora,
        BackgroundStyle::Waves,
        BackgroundStyle::Lanterns,
        BackgroundStyle::Nebula,
        BackgroundStyle::Bloom,
        BackgroundStyle::Ribbons,
        BackgroundStyle::Spotlights,
    ];

    /// How much of the screen's resolution it needs, across and down. Soft ones
    /// look the same enlarged from a small image. Ribbons' threads run across,
    /// so only need it all downward.
    pub fn detail(self) -> (f32, f32) {
        match self {
            BackgroundStyle::Ribbons => (0.5, 1.),
            BackgroundStyle::Bloom => (1., 1.),
            BackgroundStyle::Nebula => (0.5, 0.5),
            _ => (0.25, 0.25),
        }
    }

    /// The one after it, and the first after the last.
    pub fn next(self) -> Self {
        Self::ALL[(self as usize + 1) % Self::ALL.len()]
    }

    pub fn label(self) -> &'static str {
        match self {
            BackgroundStyle::Liquid => "Liquid",
            BackgroundStyle::Aurora => "Aurora",
            BackgroundStyle::Waves => "Waves",
            BackgroundStyle::Lanterns => "Lanterns",
            BackgroundStyle::Nebula => "Nebula",
            BackgroundStyle::Bloom => "Bloom",
            BackgroundStyle::Ribbons => "Ribbons",
            BackgroundStyle::Spotlights => "Spotlights",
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
    fn round_trips_through_json() {
        let s = Settings {
            shuffle: true,
            repeat: Repeat::One,
            accent: Accent::Rust,
            lyrics_offset_ms: -300,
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
        assert_eq!(s.normalize_level, LoudnessLevel::Normal);
    }

    #[test]
    fn the_old_frame_rate_only_carries_over_if_it_was_chosen() {
        let read = |json: &str| {
            let s: Settings = serde_json::from_str(json).unwrap();
            s.sanitized().liquid_fps
        };
        assert_eq!(read("{}"), 60);
        assert_eq!(read(r#"{ "liquid_fps": 30 }"#), 60);
        assert_eq!(read(r#"{ "liquid_fps": 120 }"#), 120);
        assert_eq!(read(r#"{ "liquid_fps": 0 }"#), 0);
        // Choosing it now sticks.
        let s = Settings {
            liquid_fps: 30,
            ..Settings::default()
        };
        assert_eq!(read(&serde_json::to_string(&s).unwrap()), 30);
    }

    #[test]
    fn crossfade_reads_whole_seconds_and_keeps_to_steps() {
        let read = |secs: &str| {
            let json = format!(r#"{{ "crossfade_secs": {secs} }}"#);
            let s: Settings = serde_json::from_str(&json).unwrap();
            s.sanitized().crossfade_secs
        };
        // Saved before there were half seconds.
        assert_eq!(read("6"), 6.);
        assert_eq!(read("2.5"), 2.5);
        assert_eq!(read("2.6"), 2.5);
        assert_eq!(read("-3"), 0.);
    }

    #[test]
    fn out_of_range_values_are_clamped() {
        let s: Settings = serde_json::from_str(
            r#"{ "volume": 7, "karaoke_pace": 9, "lyrics_offset_ms": -99999, "crossfade_secs": 99,
                "liquid_speed": 0, "background_fps": 7 }"#,
        )
        .unwrap();
        let s = s.sanitized();
        assert_eq!(s.volume, 1.);
        assert_eq!(s.karaoke_pace, PACE_MAX);
        assert_eq!(s.crossfade_secs, CROSSFADE_MAX);
        assert_eq!(s.lyrics_offset_ms, -OFFSET_LIMIT_MS);
        assert_eq!(s.liquid_speed, LIQUID_SPEED_MIN);
        assert_eq!(s.liquid_interval(), Some(Duration::from_secs(1) / 60));
        let s = Settings {
            liquid_fps: 0,
            liquid_speed: 125,
            ..s
        };
        let s = s.sanitized();
        assert_eq!(s.liquid_interval(), None);
        assert_eq!(s.liquid_speed, 120);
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

    #[test]
    fn stepping_through_the_backgrounds_shows_each_once() {
        let mut style = BackgroundStyle::default();
        for expected in BackgroundStyle::ALL {
            assert_eq!(style, expected);
            style = style.next();
        }
        assert_eq!(style, BackgroundStyle::default());
    }
}
