//! The order songs play in.
//!
//! The queue is that order: the playing song is first, and the rest follow
//! from top to bottom. Songs added by hand come right after the playing one.
//! Moving on takes songs off the top; what was taken is kept so that going
//! back can return the queue to exactly how it was.

use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
};

use crate::{app::state::Track, audio::playback::Rng};

/// Where the next song added by hand goes: below the ones already waiting.
pub(crate) fn hand_added_end(queue: &[Track]) -> usize {
    let last = queue.iter().skip(1).rposition(|t| t.by_hand);
    last.map_or(1, |ix| ix + 2).min(queue.len())
}

/// Make the song at `ix` the first. The songs above it leave the queue, but
/// any added by hand are still to come. Returns what was above it.
pub(crate) fn skip_to(queue: &mut Vec<Track>, ix: usize) -> Vec<Track> {
    let above: Vec<Track> = queue.drain(..ix).collect();
    let waiting: Vec<Track> = above
        .iter()
        .skip(1)
        .filter(|t| t.by_hand)
        .cloned()
        .collect();
    let after_first = 1.min(queue.len());
    queue.splice(after_first..after_first, waiting);
    above
}

/// Undo [`skip_to`], given what it returned.
pub(crate) fn go_back(queue: &mut Vec<Track>, above: Vec<Track>) {
    queue.retain(|t| above.iter().all(|a| a.id != t.id));
    queue.splice(0..0, above);
}

/// Gather the songs added by hand right below the playing one. Returns where
/// the rest begins.
fn gather_hand_added(queue: &mut [Track]) -> usize {
    if queue.is_empty() {
        return 0;
    }
    // A stable sort, so each part keeps its order.
    queue[1..].sort_by_key(|t| !t.by_hand);
    hand_added_end(queue)
}

/// Shuffle what comes after the playing song and the songs added by hand.
pub(crate) fn shuffle_rest(queue: &mut [Track], rng: &mut Rng) {
    let start = gather_hand_added(queue);
    rng.shuffle(&mut queue[start..]);
}

/// Put what comes after the playing song and the songs added by hand back in
/// the order of the `list` they're from: on from row `next_row`, then around
/// from the top. Songs that aren't in the list go last.
pub(crate) fn unshuffle_rest(queue: &mut Vec<Track>, list: &[PathBuf], next_row: usize) {
    let start = gather_hand_added(queue);
    let next_row = next_row.min(list.len());
    let mut places: HashMap<&Path, VecDeque<usize>> = HashMap::new();
    for (place, path) in list[next_row..].iter().chain(&list[..next_row]).enumerate() {
        places.entry(path).or_default().push_back(place);
    }
    let mut rest: Vec<(usize, Track)> = queue
        .drain(start..)
        .map(|t| {
            let place = places
                .get_mut(t.path.as_path())
                .and_then(VecDeque::pop_front);
            (place.unwrap_or(usize::MAX), t)
        })
        .collect();
    rest.sort_by_key(|(place, _)| *place);
    queue.extend(rest.into_iter().map(|(_, t)| t));
}

/// After songs were dragged to `moved`, decide which count as added by hand:
/// those dropped among such songs, and those already so and still next to them.
pub(crate) fn mark_moved(queue: &mut [Track], moved: std::ops::Range<usize>) {
    let next = queue.get(moved.end).is_some_and(|t| t.by_hand);
    let mut above = moved.start <= 1 || queue[moved.start - 1].by_hand;
    for track in &mut queue[moved] {
        track.by_hand = next || (track.by_hand && above);
        above = track.by_hand;
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// Songs from [`list`], each with its row as its id.
    fn queue(ids: &[u64]) -> Vec<Track> {
        ids.iter()
            .map(|&id| Track::new(id, format!("{id}.mp3").into()))
            .collect()
    }

    fn list(len: usize) -> Vec<PathBuf> {
        (0..len).map(|row| format!("{row}.mp3").into()).collect()
    }

    /// The same, with songs 100 and up added by hand after the first.
    fn with_added(ids: &[u64], added: &[u64]) -> Vec<Track> {
        let mut songs = queue(ids);
        songs.splice(
            1..1,
            added.iter().map(|&id| Track {
                by_hand: true,
                ..Track::new(id, format!("{id}.mp3").into())
            }),
        );
        songs
    }

    fn ids(queue: &[Track]) -> Vec<u64> {
        queue.iter().map(|t| t.id).collect()
    }

    #[test]
    fn going_back_returns_the_queue_to_how_it_was() {
        let start = with_added(&[0, 1, 2, 3, 4], &[100, 101]);
        let mut q = start.clone();
        let mut left = Vec::new();
        // On to each added song, then jump ahead, then on again.
        for ix in [1, 1, 3, 1] {
            left.push(skip_to(&mut q, ix));
        }
        assert_eq!(ids(&q), [4]);
        while let Some(above) = left.pop() {
            go_back(&mut q, above);
        }
        assert_eq!(ids(&q), ids(&start));
        assert!(q[1].by_hand && q[2].by_hand);
    }

    #[test]
    fn jumping_ahead_keeps_songs_added_by_hand() {
        let mut q = with_added(&[0, 1, 2, 3], &[100, 101]);
        let above = skip_to(&mut q, 4);
        assert_eq!(ids(&q), [2, 100, 101, 3]);
        go_back(&mut q, above);
        assert_eq!(ids(&q), [0, 100, 101, 1, 2, 3]);
    }

    #[test]
    fn songs_added_after_a_move_stay_when_going_back() {
        let mut q = queue(&[0, 1, 2]);
        let above = skip_to(&mut q, 1);
        q.splice(1..1, with_added(&[9], &[100]).drain(1..));
        assert_eq!(ids(&q), [1, 100, 2]);
        go_back(&mut q, above);
        assert_eq!(ids(&q), [0, 1, 100, 2]);
    }

    #[test]
    fn shuffling_leaves_the_playing_and_added_songs_on_top() {
        let rows: Vec<u64> = (0..30).collect();
        let mut q = with_added(&rows, &[100, 101]);
        let before = ids(&q);
        shuffle_rest(&mut q, &mut Rng::new(5));
        assert_eq!(ids(&q)[..3], [0, 100, 101]);
        assert_ne!(ids(&q), before);
        unshuffle_rest(&mut q, &list(30), 1);
        assert_eq!(ids(&q), before);
    }

    #[test]
    fn unshuffling_goes_on_from_the_playing_song() {
        let mut q = queue(&[3, 5, 1, 4, 0]);
        unshuffle_rest(&mut q, &list(6), 4);
        assert_eq!(ids(&q), [3, 4, 5, 0, 1]);
    }

    #[test]
    fn a_song_listed_twice_keeps_its_later_place() {
        let list: Vec<PathBuf> = ["0.mp3", "1.mp3", "0.mp3", "3.mp3"].map(Into::into).into();
        let mut q = queue(&[1, 3, 0]);
        unshuffle_rest(&mut q, &list, 2);
        assert_eq!(ids(&q), [1, 0, 3]);
    }

    #[test]
    fn shuffling_after_going_back_still_finds_songs_added_by_hand() {
        // Song 100 was added while 1 was playing, then back to 0.
        let mut q = queue(&[0, 1, 2, 3]);
        q.insert(2, with_added(&[9], &[100]).remove(1));
        assert_eq!(hand_added_end(&q), 3);
        shuffle_rest(&mut q, &mut Rng::new(5));
        assert_eq!(ids(&q)[..2], [0, 100]);
    }

    #[test]
    fn dragging_changes_what_counts_as_added_by_hand() {
        let by_hand = |q: &[Track]| q.iter().map(|t| t.by_hand).collect::<Vec<_>>();
        // Song 3 dropped between the two added ones joins them.
        let mut q = with_added(&[0, 3, 1], &[100, 101]);
        q.swap(2, 3);
        mark_moved(&mut q, 2..3);
        assert_eq!(by_hand(&q), [false, true, true, true, false]);
        // An added song dropped further down is an ordinary one again.
        let mut q = with_added(&[0, 1, 2], &[100]);
        q.swap(1, 2);
        mark_moved(&mut q, 2..3);
        assert_eq!(by_hand(&q), [false; 4]);
    }

    #[test]
    fn nothing_breaks_on_an_empty_or_single_queue() {
        for songs in [queue(&[]), queue(&[0])] {
            let mut q = songs.clone();
            shuffle_rest(&mut q, &mut Rng::new(1));
            unshuffle_rest(&mut q, &[], 1);
            assert_eq!(ids(&q), ids(&songs));
        }
    }
}
