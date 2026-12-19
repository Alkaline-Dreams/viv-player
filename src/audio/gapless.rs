//! Lets the next song wait right behind the playing one, so it starts on the
//! very next sample, yet can still be taken back until then.

use std::{
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use rodio::{ChannelCount, Sample, SampleRate, Source, source::SeekError};

/// The song, until either playback or a change of plans takes it. Only one of
/// the two can, so they never disagree about whether it plays.
type Slot<S> = Arc<Mutex<Option<S>>>;

fn lock<S>(slot: &Slot<S>) -> MutexGuard<'_, Option<S>> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The app's handle on a [`Waiting`] song.
pub struct Ticket<S>(Slot<S>);

impl<S> Ticket<S> {
    pub fn has_started(&self) -> bool {
        lock(&self.0).is_none()
    }

    /// Take the song back and close its file. Returns the ticket if it's too
    /// late because the song is playing.
    pub fn cancel(self) -> Result<(), Self> {
        let song = lock(&self.0).take();
        if song.is_some() { Ok(()) } else { Err(self) }
    }
}

/// A song that waits its turn in the player. Ends at once if it was canceled.
pub struct Waiting<S> {
    slot: Slot<S>,
    /// The song once it plays.
    song: Option<S>,
    span_len: Option<usize>,
    channels: ChannelCount,
    sample_rate: SampleRate,
    total_duration: Option<Duration>,
}

impl<S: Source> Waiting<S> {
    pub fn new(song: S) -> (Self, Ticket<S>) {
        let (span_len, total_duration) = (song.current_span_len(), song.total_duration());
        let (channels, sample_rate) = (song.channels(), song.sample_rate());
        let slot = Arc::new(Mutex::new(Some(song)));
        let waiting = Self {
            slot: slot.clone(),
            song: None,
            span_len,
            channels,
            sample_rate,
            total_duration,
        };
        (waiting, Ticket(slot))
    }
}

impl<S: Source> Iterator for Waiting<S> {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        if self.song.is_none() {
            self.song = lock(&self.slot).take();
            if self.song.is_none() {
                self.span_len = Some(0);
            }
        }
        self.song.as_mut()?.next()
    }
}

impl<S: Source> Source for Waiting<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.song
            .as_ref()
            .map_or(self.span_len, Source::current_span_len)
    }

    fn channels(&self) -> ChannelCount {
        self.song.as_ref().map_or(self.channels, Source::channels)
    }

    fn sample_rate(&self) -> SampleRate {
        self.song
            .as_ref()
            .map_or(self.sample_rate, Source::sample_rate)
    }

    fn total_duration(&self) -> Option<Duration> {
        self.total_duration
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        match &mut self.song {
            Some(song) => song.try_seek(pos),
            None => Err(SeekError::NotSupported {
                underlying_source: std::any::type_name::<S>(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::{Player, buffer::SamplesBuffer};

    fn song(value: f32, samples: usize) -> SamplesBuffer {
        SamplesBuffer::new(
            ChannelCount::new(2).unwrap(),
            SampleRate::new(1000).unwrap(),
            vec![value; samples],
        )
    }

    #[test]
    fn the_next_song_starts_without_a_gap() {
        let (player, output) = Player::new();
        player.append(song(0.25, 1000));
        let (waiting, ticket) = Waiting::new(song(0.5, 1000));
        player.append(waiting);
        let mut output = output;
        let first: Vec<f32> = output.by_ref().take(1000).collect();
        assert!(first.iter().all(|s| *s == 0.25));
        assert!(!ticket.has_started());
        let second: Vec<f32> = output.by_ref().take(1000).collect();
        assert!(second.iter().all(|s| *s == 0.5));
        assert!(ticket.has_started());
        assert!(ticket.cancel().is_err(), "too late to take it back");
    }

    #[test]
    fn a_canceled_song_never_plays() {
        let (player, mut output) = Player::new();
        player.append(song(0.25, 1000));
        let (waiting, ticket) = Waiting::new(song(0.5, 1000));
        player.append(waiting);
        assert!(ticket.cancel().is_ok());
        let (waiting, ticket) = Waiting::new(song(0.75, 1000));
        player.append(waiting);
        let heard: Vec<f32> = output.by_ref().take(2000).collect();
        assert!(heard[..1000].iter().all(|s| *s == 0.25));
        assert!(heard[1000..].iter().all(|s| *s == 0.75));
        assert!(ticket.has_started());
    }
}
