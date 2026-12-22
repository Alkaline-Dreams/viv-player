//! The transition when a song's lyrics are replaced while it plays, as when some
//! are found online: what's there fades out, and then the new ones come in line
//! by line, from the one being sung outward.

use std::time::{Duration, Instant};

use super::LoadedLyrics;

/// How long what was there takes to fade out.
pub const LEAVE: Duration = Duration::from_millis(220);
/// How long each line takes to come in, in seconds.
const ENTER: f32 = 0.5;
/// How much later each line starts than its neighbor, in seconds.
const STAGGER: f32 = 0.05;
/// Lines further away than this come in along with it. They're hardly in view.
const FURTHEST: usize = 8;
/// How far below its place a line starts, as a fraction of the text size.
const DRIFT: f32 = 0.5;

/// Lyrics about to replace a song's.
pub struct Swap {
    pub track_id: u64,
    pub next: Option<LoadedLyrics>,
    pub started: Instant,
    /// Look online for better ones once they're in.
    pub then_find: bool,
}

/// How visible what's leaving still is, 0..=1.
pub fn leaving(since: Duration) -> f32 {
    1. - smooth(since.as_secs_f32() / LEAVE.as_secs_f32())
}

/// How far a line has come in, 0..=1, if it's `distance` lines from the first
/// one to.
pub fn entering(since: Duration, distance: usize) -> f32 {
    let delay = STAGGER * distance.min(FURTHEST) as f32;
    // Quick at first, then settling.
    let left = 1. - ((since.as_secs_f32() - delay) / ENTER).clamp(0., 1.);
    1. - left * left * left
}

/// All lines are in.
pub fn entered(since: Duration) -> bool {
    since.as_secs_f32() >= ENTER + STAGGER * FURTHEST as f32
}

/// How far below its place a line is, in text sizes.
pub fn drift(entering: f32) -> f32 {
    DRIFT * (1. - entering)
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_old_are_gone_before_the_new_come_in() {
        assert_eq!((leaving(Duration::ZERO), leaving(LEAVE)), (1., 0.));
        assert_eq!(entering(Duration::ZERO, 0), 0.);
    }

    #[test]
    fn lines_come_in_from_the_one_being_sung() {
        let at = |ms, distance| entering(Duration::from_millis(ms), distance);
        assert!(at(100, 0) > at(100, 1) && at(100, 1) > 0.);
        assert_eq!(at(100, 3), 0.);
        assert_eq!(at(600, 50), at(600, FURTHEST));
        assert_eq!((drift(1.), drift(0.)), (0., DRIFT));

        let all = Duration::from_millis(910);
        assert!(entered(all) && entering(all, 1000) == 1.);
        assert!(!entered(Duration::from_millis(850)));
    }
}
