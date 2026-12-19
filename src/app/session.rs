//! What was playing, remembered from one launch to the next.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{
    app::state::QueueSource,
    storage::{Health, POSITION, QUEUE, SETTINGS},
};

/// Saved as `queue.json` whenever the queue changes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SavedQueue {
    pub(crate) songs: Vec<PathBuf>,
    /// What the queue refills from. Missing in files from older versions.
    pub(crate) source: Option<QueueSource>,
    /// How many songs right after the first were added by hand.
    pub(crate) added_by_hand: usize,
}

/// Saved as `position.json` every second while playing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct SavedPosition {
    /// The selected song, by path so it survives missing files.
    pub(crate) song: Option<PathBuf>,
    pub(crate) position_ms: u64,
}

/// Older versions kept all of it in `settings.json`.
#[derive(Default, Deserialize)]
#[serde(default)]
struct OldSettings {
    playlist: Vec<PathBuf>,
    queue_source: Option<QueueSource>,
    added_by_hand: usize,
    last_track: Option<PathBuf>,
    last_position_ms: u64,
}

impl OldSettings {
    fn split(self) -> (SavedQueue, SavedPosition) {
        let queue = SavedQueue {
            songs: self.playlist,
            source: self.queue_source,
            added_by_hand: self.added_by_hand,
        };
        let position = SavedPosition {
            song: self.last_track,
            position_ms: self.last_position_ms,
        };
        (queue, position)
    }
}

#[derive(Default)]
pub(crate) struct Session {
    pub(crate) queue: SavedQueue,
    pub(crate) position: SavedPosition,
    /// Both files hold just this, so they needn't be saved.
    pub(crate) saved: bool,
    /// It was still in `settings.json`.
    pub(crate) moved: bool,
}

pub(crate) fn load() -> Session {
    let queue = QUEUE.load::<SavedQueue>();
    if queue.health == Health::Missing {
        let (queue, position) = SETTINGS.peek::<OldSettings>().split();
        let moved = !queue.songs.is_empty();
        if moved {
            // Before anything saves the settings without them.
            let _ = QUEUE.save(&queue);
            let _ = POSITION.save(&position);
        }
        return Session {
            queue,
            position,
            saved: false,
            moved,
        };
    }
    let position = POSITION.load::<SavedPosition>();
    let saved = queue.health == Health::Good && position.health == Health::Good;
    let queue = queue.value;
    let position = match position.health {
        Health::Good => position.value,
        // The playing song is the first in the queue.
        _ => SavedPosition {
            song: queue.songs.first().cloned(),
            position_ms: 0,
        },
    };
    Session {
        queue,
        position,
        saved,
        moved: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_over_the_queue_from_old_settings() {
        let old = r#"{ "volume": 0.5, "playlist": ["a.mp3", "b.mp3"], "queue_source": "Favorites",
            "added_by_hand": 1, "last_track": "a.mp3", "last_position_ms": 4200 }"#;
        let (queue, position) = serde_json::from_str::<OldSettings>(old).unwrap().split();
        assert_eq!(queue.songs, [PathBuf::from("a.mp3"), "b.mp3".into()]);
        assert_eq!(queue.source, Some(QueueSource::Favorites));
        assert_eq!(queue.added_by_hand, 1);
        assert_eq!(position.song, Some("a.mp3".into()));
        assert_eq!(position.position_ms, 4200);
    }
}
