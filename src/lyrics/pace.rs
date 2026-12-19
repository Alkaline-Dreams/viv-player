//! Keeping to a frame rate below the monitor's.

use std::time::{Duration, Instant};

/// Frames can only go out when the monitor refreshes. One this close to its
/// time goes out now, rather than a whole refresh late.
const EARLY: Duration = Duration::from_millis(2);

/// Says when it's time for the next frame. Right on average, even at rates the
/// monitor's isn't a multiple of.
#[derive(Default)]
pub struct FramePacer {
    next: Option<Instant>,
}

impl FramePacer {
    pub fn due(&self, now: Instant) -> bool {
        self.next.is_none_or(|next| now + EARLY >= next)
    }

    /// A frame was drawn. Without an `interval`, the next one is due at once.
    pub fn drew(&mut self, now: Instant, interval: Option<Duration>) {
        self.next = interval.map(|interval| {
            // After a pause, start over instead of catching up.
            let was_due = self.next.filter(|next| *next + interval > now);
            was_due.unwrap_or(now) + interval
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many frames go out in 10 seconds.
    fn frames(monitor: f64, limit: Option<u32>) -> u32 {
        let start = Instant::now();
        let mut pacer = FramePacer::default();
        let mut drawn = 0;
        for refresh in 0..(monitor * 10.) as u32 {
            let now = start + Duration::from_secs_f64(f64::from(refresh) / monitor);
            if pacer.due(now) {
                pacer.drew(now, limit.map(|fps| Duration::from_secs(1) / fps));
                drawn += 1;
            }
        }
        drawn
    }

    #[test]
    fn keeps_to_the_limit_on_any_monitor() {
        for monitor in [59.94, 119.88, 143.9, 240.] {
            for limit in [15, 30, 60, 120] {
                let want = f64::from(limit).min(monitor) * 10.;
                let got = f64::from(frames(monitor, Some(limit)));
                assert!(
                    (got - want).abs() <= want * 0.02 + 1.,
                    "{limit} fps on {monitor} Hz drew {got}, not {want}"
                );
            }
        }
    }

    #[test]
    fn without_a_limit_every_refresh_counts() {
        assert_eq!(frames(144., None), 1440);
    }

    #[test]
    fn a_pause_is_not_caught_up_on() {
        let interval = Some(Duration::from_millis(100));
        let start = Instant::now();
        let mut pacer = FramePacer::default();
        pacer.drew(start, interval);
        let later = start + Duration::from_secs(5);
        assert!(pacer.due(later));
        pacer.drew(later, interval);
        assert!(!pacer.due(later + Duration::from_millis(50)));
    }
}
