//! Repeating a song, crossfade timing, and random numbers for shuffle.

use std::time::Duration;

/// With less than this left of a song, it just plays out.
const MIN_CROSSFADE: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Repeat {
    /// Older versions also had "All", which is now how every queue ends.
    #[default]
    #[serde(alias = "All")]
    Off,
    /// Replay the current song when it ends. Skipping still moves on.
    One,
}

impl Repeat {
    pub fn toggled(self) -> Self {
        match self {
            Repeat::Off => Repeat::One,
            Repeat::One => Repeat::Off,
        }
    }
}

/// How long to crossfade into the next song if it's time to start, given the
/// `wanted` length and how far the current song is. Short songs get a shorter
/// fade, so they are never mostly fading.
pub fn crossfade_due(wanted: Duration, length: Duration, position: Duration) -> Option<Duration> {
    let longest = wanted.min(length / 3);
    let left = length.saturating_sub(position);
    (left <= longest && left >= MIN_CROSSFADE).then_some(left)
}

/// Small xorshift generator; plenty for picking songs, and saves a dependency.
pub struct Rng(u64);

impl Rng {
    pub fn from_time() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x9e37_79b9_7f4a_7c15, |d| d.as_nanos() as u64);
        Self::new(nanos)
    }

    pub fn new(seed: u64) -> Self {
        Self(seed | 1) // xorshift must never be seeded with 0
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Uniform-enough integer in `0..n` (`n` > 0).
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for last in (1..items.len()).rev() {
            items.swap(last, self.below(last + 1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossfade_starts_near_the_end_and_fits_what_is_left() {
        let s = Duration::from_secs;
        assert_eq!(crossfade_due(s(6), s(200), s(100)), None);
        assert_eq!(crossfade_due(s(6), s(200), s(194)), Some(s(6)));
        // Skipped ahead into the last seconds: fade over those.
        assert_eq!(crossfade_due(s(6), s(200), s(197)), Some(s(3)));
        // A nine-second clip fades for three seconds, not six.
        assert_eq!(crossfade_due(s(6), s(9), s(4)), None);
        assert_eq!(crossfade_due(s(6), s(9), s(6)), Some(s(3)));
        // Off, over, or longer than its tags claim.
        assert_eq!(crossfade_due(s(0), s(200), s(200)), None);
        assert_eq!(crossfade_due(s(6), s(200), s(200)), None);
        assert_eq!(crossfade_due(s(6), s(200), s(300)), None);
    }

    #[test]
    fn repeat_toggles_and_reads_old_settings() {
        assert_eq!(Repeat::Off.toggled(), Repeat::One);
        assert_eq!(Repeat::One.toggled(), Repeat::Off);
        let read = |s| serde_json::from_str::<Repeat>(s).unwrap();
        assert_eq!(read("\"All\""), Repeat::Off);
        assert_eq!(read("\"One\""), Repeat::One);
    }
}
