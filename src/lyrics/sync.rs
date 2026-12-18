//! Lyrics timing for one song, on top of the lyrics settings.

use serde::{Deserialize, Serialize};

use crate::settings::{PACE_MAX, PACE_MIN, Settings};

/// Furthest a song's lyrics can be moved either way.
const LIMIT_MS: i32 = 30_000;

/// One song's departures from the lyrics settings. `None` follows Settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LyricsSync {
    /// Added to the offset in Settings. Positive shows lyrics earlier.
    pub offset_ms: i32,
    pub karaoke: Option<bool>,
    /// Karaoke wipe speed in milliseconds per letter.
    pub pace_ms: Option<u32>,
}

impl LyricsSync {
    pub fn offset(self, s: &Settings) -> i32 {
        s.lyrics_offset_ms + self.offset_ms.clamp(-LIMIT_MS, LIMIT_MS)
    }

    pub fn karaoke(self, s: &Settings) -> bool {
        self.karaoke.unwrap_or(s.karaoke)
    }

    /// Seconds per letter.
    pub fn pace(self, s: &Settings) -> f32 {
        self.pace_ms
            .map_or(s.karaoke_pace, |ms| ms as f32 / 1000.)
            .clamp(PACE_MIN, PACE_MAX)
    }

    pub fn nudge(&mut self, ms: i32) {
        self.offset_ms = (self.offset_ms + ms).clamp(-LIMIT_MS, LIMIT_MS);
    }

    pub fn scale_pace(&mut self, factor: f32, s: &Settings) {
        let pace = (self.pace(s) * factor).clamp(PACE_MIN, PACE_MAX);
        self.pace_ms = Some((pace * 1000.).round() as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::settings_view::PACE_FACTOR;

    #[test]
    fn a_song_builds_on_the_settings_until_it_has_its_own() {
        let s = Settings {
            lyrics_offset_ms: 200,
            karaoke: false,
            ..Settings::default()
        };
        let mut sync = LyricsSync::default();
        assert_eq!(sync.offset(&s), 200);
        assert!(!sync.karaoke(&s));
        assert_eq!(sync.pace(&s), s.karaoke_pace);

        sync.nudge(-500);
        sync.karaoke = Some(true);
        sync.scale_pace(0.5, &s);
        assert_eq!(sync.offset(&s), -300);
        assert!(sync.karaoke(&s));
        assert!((sync.pace(&s) - PACE_MIN.max(s.karaoke_pace * 0.5)).abs() < 0.002);
    }

    #[test]
    fn offsets_and_speeds_stay_in_range() {
        let s = Settings::default();
        let mut sync = LyricsSync::default();
        for _ in 0..200 {
            sync.nudge(500);
            sync.scale_pace(PACE_FACTOR, &s);
        }
        assert_eq!(sync.offset_ms, LIMIT_MS);
        assert_eq!(sync.pace(&s), PACE_MAX);
    }
}
