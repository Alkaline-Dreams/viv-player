//! Play order: repeat modes and shuffle.
//!
//! Shuffle works like most players: every song plays once, in random order,
//! before any song repeats. Which songs have already played lives on each
//! playlist entry (`played` flags passed in here), so adding, removing or
//! reordering songs mid-shuffle needs no extra bookkeeping.

use std::time::Duration;

/// With less than this left of a song, it just plays out.
const MIN_CROSSFADE: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Repeat {
    #[default]
    Off,
    /// Wrap around to the start (or start a new shuffle round) at the end.
    All,
    /// Replay the current song when it ends. Skipping still moves on.
    One,
}

impl Repeat {
    /// The button cycles Off → All → One → Off.
    pub fn cycle(self) -> Self {
        match self {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        }
    }
}

/// Next song in playlist order; `None` at the end unless `wrap`.
pub fn next_in_order(current: Option<usize>, len: usize, wrap: bool) -> Option<usize> {
    if len == 0 {
        return None;
    }
    match current {
        None => Some(0),
        Some(c) if c + 1 < len => Some(c + 1),
        Some(_) => wrap.then_some(0),
    }
}

/// What shuffle should play next.
#[derive(Debug, PartialEq, Eq)]
pub enum ShufflePick {
    /// Play this song.
    Play(usize),
    /// Every song has played: clear all `played` flags, then play this one.
    NewRound(usize),
    /// Every song has played and we're not repeating: stop.
    Done,
}

/// Pick a random song that hasn't played this round. When all have, start
/// a new round if `wrap`, avoiding an immediate repeat of `current`.
pub fn shuffle_pick(
    played: &[bool],
    current: Option<usize>,
    wrap: bool,
    rng: &mut Rng,
) -> ShufflePick {
    let fresh: Vec<usize> = (0..played.len())
        .filter(|&i| !played[i] && Some(i) != current)
        .collect();
    if !fresh.is_empty() {
        return ShufflePick::Play(fresh[rng.below(fresh.len())]);
    }
    if !wrap || played.is_empty() {
        return ShufflePick::Done;
    }
    let others: Vec<usize> = (0..played.len()).filter(|&i| Some(i) != current).collect();
    match others.len() {
        // A single-song playlist just plays that song again.
        0 => ShufflePick::NewRound(0),
        n => ShufflePick::NewRound(others[rng.below(n)]),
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
    fn repeat_cycles() {
        assert_eq!(Repeat::Off.cycle(), Repeat::All);
        assert_eq!(Repeat::All.cycle(), Repeat::One);
        assert_eq!(Repeat::One.cycle(), Repeat::Off);
    }

    #[test]
    fn in_order_stops_or_wraps_at_the_end() {
        assert_eq!(next_in_order(None, 3, false), Some(0));
        assert_eq!(next_in_order(Some(1), 3, false), Some(2));
        assert_eq!(next_in_order(Some(2), 3, false), None);
        assert_eq!(next_in_order(Some(2), 3, true), Some(0));
        assert_eq!(next_in_order(None, 0, true), None);
    }

    /// Simulate playing through a shuffled playlist.
    fn play_round(played: &mut [bool], current: &mut Option<usize>, rng: &mut Rng) -> Vec<usize> {
        let mut order = Vec::new();
        while let ShufflePick::Play(i) = shuffle_pick(played, *current, false, rng) {
            played[i] = true;
            *current = Some(i);
            order.push(i);
        }
        order
    }

    #[test]
    fn shuffle_plays_every_song_once_per_round() {
        for seed in 1..50 {
            let mut rng = Rng::new(seed);
            let mut played = vec![false; 9];
            let mut current = None;
            let mut order = play_round(&mut played, &mut current, &mut rng);
            order.sort();
            assert_eq!(order, (0..9).collect::<Vec<_>>(), "seed {seed}");
            // Without repeat, the round ends there.
            assert_eq!(
                shuffle_pick(&played, current, false, &mut rng),
                ShufflePick::Done
            );
        }
    }

    #[test]
    fn shuffle_new_round_never_repeats_the_last_song() {
        for seed in 1..200 {
            let mut rng = Rng::new(seed);
            let played = vec![true; 4];
            match shuffle_pick(&played, Some(2), true, &mut rng) {
                ShufflePick::NewRound(i) => assert_ne!(i, 2),
                other => panic!("expected a new round, got {other:?}"),
            }
        }
        // ...unless it's the only song.
        let mut rng = Rng::new(7);
        assert_eq!(
            shuffle_pick(&[true], Some(0), true, &mut rng),
            ShufflePick::NewRound(0)
        );
    }

    #[test]
    fn shuffle_is_not_just_playlist_order() {
        let mut rng = Rng::new(42);
        let mut played = vec![false; 12];
        let order = play_round(&mut played, &mut None, &mut rng);
        assert_ne!(order, (0..12).collect::<Vec<_>>());
    }
}
