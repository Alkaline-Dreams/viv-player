//! How lyrics come in line by line. When a song's are replaced while it plays, as
//! when some are found online, what's there fades out first, and the new ones
//! come in from the one being sung outward. When their page is opened, they come
//! in from the top.

use std::time::{Duration, Instant};

use super::LoadedLyrics;

/// How long what was there takes to fade out.
pub const LEAVE: Duration = Duration::from_millis(220);
/// Lines further away than this come in along with it. They're hardly in view.
const FURTHEST: usize = 8;

struct Pace {
    /// How long each line takes to come in, in seconds.
    enter: f32,
    /// How much later each line starts than its neighbor, in seconds.
    stagger: f32,
    /// How far below its place a line starts, as a fraction of the text size.
    drift: f32,
}

const REPLACED: Pace = Pace {
    enter: 0.5,
    stagger: 0.05,
    drift: 0.5,
};

/// Quicker, as pages are opened often.
const OPENED: Pace = Pace {
    enter: 0.36,
    stagger: 0.04,
    drift: 1.,
};

/// Lyrics on their way in.
#[derive(Clone, Copy)]
pub enum Entrance {
    /// They replaced others, and began to come in then from this line.
    Replaced(Instant, usize),
    /// Their page was opened then.
    Opened(Instant, Start),
}

#[derive(Clone, Copy)]
pub enum Start {
    /// The lines have to be laid out once first.
    Waiting,
    /// They began to come in then, from the first line in view.
    At(Instant, usize),
}

impl Entrance {
    fn pace(&self) -> &'static Pace {
        match self {
            Self::Replaced(..) => &REPLACED,
            Self::Opened(..) => &OPENED,
        }
    }

    /// How far line `ix` has come in, 0..=1.
    pub fn line(&self, ix: usize) -> f32 {
        let (since, distance) = match *self {
            Self::Replaced(at, from) => (at, ix.abs_diff(from)),
            Self::Opened(_, Start::At(at, first)) => (at, ix.saturating_sub(first)),
            Self::Opened(_, Start::Waiting) => return 0.,
        };
        entering(self.pace(), since.elapsed(), distance)
    }

    /// How far below its place line `ix` is, in text sizes.
    pub fn drift(&self, ix: usize) -> f32 {
        self.pace().drift * (1. - self.line(ix))
    }

    /// All lines are in.
    pub fn over(&self) -> bool {
        match *self {
            Self::Replaced(at, _) | Self::Opened(_, Start::At(at, _)) => {
                entered(self.pace(), at.elapsed())
            }
            Self::Opened(_, Start::Waiting) => false,
        }
    }
}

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
fn entering(pace: &Pace, since: Duration, distance: usize) -> f32 {
    let delay = pace.stagger * distance.min(FURTHEST) as f32;
    // Quick at first, then settling.
    let left = 1. - ((since.as_secs_f32() - delay) / pace.enter).clamp(0., 1.);
    1. - left * left * left
}

fn entered(pace: &Pace, since: Duration) -> bool {
    since.as_secs_f32() >= pace.enter + pace.stagger * FURTHEST as f32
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
        assert_eq!(entering(&REPLACED, Duration::ZERO, 0), 0.);
    }

    #[test]
    fn lines_come_in_from_the_one_being_sung() {
        let at = |ms, distance| entering(&REPLACED, Duration::from_millis(ms), distance);
        assert!(at(100, 0) > at(100, 1) && at(100, 1) > 0.);
        assert_eq!(at(100, 3), 0.);
        assert_eq!(at(600, 50), at(600, FURTHEST));

        let all = Duration::from_millis(910);
        assert!(entered(&REPLACED, all) && at(910, 1000) == 1.);
        assert!(!entered(&REPLACED, Duration::from_millis(850)));
    }

    #[test]
    fn an_opened_page_comes_in_from_the_top() {
        let now = Instant::now();
        let waiting = Entrance::Opened(now, Start::Waiting);
        assert_eq!((waiting.line(0), waiting.drift(0)), (0., OPENED.drift));
        assert!(!waiting.over());

        let Some(at) = now.checked_sub(Duration::from_millis(100)) else {
            return;
        };
        let opened = Entrance::Opened(at, Start::At(at, 5));
        // Lines above the view don't hold up the ones in it.
        assert!(opened.line(5) > opened.line(6) && opened.line(6) > opened.line(7));
        assert!(opened.line(0) > opened.line(6));
        assert!(opened.drift(5) < opened.drift(6));
    }
}
