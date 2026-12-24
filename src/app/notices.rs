//! Short messages for the user. They're shown by [`crate::ui::notices`].

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use gpui::SharedString;

/// How often to bring up something that keeps going wrong.
const REMIND_EVERY: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    pub(crate) text: SharedString,
    /// Something went wrong.
    pub(crate) problem: bool,
}

/// What there is to tell the user that isn't on screen yet.
#[derive(Default)]
pub(crate) struct Notices {
    waiting: Vec<Notice>,
    /// When things that are tried again and again were last brought up.
    reminded: HashMap<SharedString, Instant>,
}

impl Notices {
    pub(crate) fn problem(&mut self, text: impl Into<SharedString>) {
        self.waiting.push(Notice {
            text: text.into(),
            problem: true,
        });
    }

    pub(crate) fn news(&mut self, text: impl Into<SharedString>) {
        self.waiting.push(Notice {
            text: text.into(),
            problem: false,
        });
    }

    /// A problem with something that's tried again every second.
    pub(crate) fn repeated_problem(&mut self, text: impl Into<SharedString>, now: Instant) {
        let text = text.into();
        self.reminded
            .retain(|_, at| now.duration_since(*at) < REMIND_EVERY);
        if !self.reminded.contains_key(&text) {
            self.reminded.insert(text.clone(), now);
            self.problem(text);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }

    pub(crate) fn take(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.waiting)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_keeps_failing_is_not_repeated_every_time() {
        let mut notices = Notices::default();
        let start = Instant::now();
        for second in 0..60 {
            let now = start + Duration::from_secs(second);
            notices.repeated_problem("Couldn't save settings", now);
            notices.repeated_problem("Couldn't save library", now);
        }
        assert_eq!(notices.take().len(), 2);
        notices.repeated_problem("Couldn't save library", start + REMIND_EVERY);
        assert_eq!(notices.take().len(), 1);

        // What the user does again is answered again.
        notices.problem("Only M3U playlists can be imported.");
        notices.problem("Only M3U playlists can be imported.");
        assert_eq!(notices.take().len(), 2);
        assert!(notices.is_empty());
    }
}
