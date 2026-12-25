//! Media keys (play/pause, next, previous, stop) and the Windows media
//! flyout, through the System Media Transport Controls.
//!
//! Windows routes the keys to whichever app's media session is current, so
//! they work while the player is in the background or minimized, and other
//! players aren't hijacked. The same session shows the song, artist, cover and
//! a seek bar in the volume flyout and on the lock screen.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{Image, SharedString, Window};

use crate::audio::playback::Repeat;

/// Something asked for with the keyboard, a headset or the media flyout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKey {
    Play,
    Pause,
    Next,
    Previous,
    Stop,
    Seek(Duration),
    Shuffle(bool),
    Repeat(Repeat),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayState {
    Playing,
    Paused,
    Stopped,
}

/// What Windows should show for the current song.
#[derive(Clone)]
pub struct NowPlaying {
    pub title: SharedString,
    pub artist: SharedString,
    pub album: SharedString,
    pub cover: Option<Arc<Image>>,
}

impl PartialEq for NowPlaying {
    fn eq(&self, other: &Self) -> bool {
        self.title == other.title
            && self.artist == other.artist
            && self.album == other.album
            && self.cover.as_ref().map(|c| c.id) == other.cover.as_ref().map(|c| c.id)
    }
}

/// What Windows should know about the player.
pub struct Status {
    pub state: PlayState,
    pub song: Option<NowPlaying>,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub position: Duration,
    /// None if there's nothing to seek in.
    pub length: Option<Duration>,
}

/// How often Windows wants to hear how far the song is. It counts on by itself
/// in between.
const TIMELINE_EVERY: Duration = Duration::from_secs(5);
/// How far off its count can be before it's told sooner.
const TIMELINE_SLACK: Duration = Duration::from_secs(1);

/// How far the song was at a moment.
#[derive(Clone, Copy)]
struct Timeline {
    position: Duration,
    length: Option<Duration>,
    playing: bool,
    at: Instant,
}

impl Timeline {
    /// Whether Windows, last told `self`, needs to be told `now`.
    fn outdated(&self, now: &Self) -> bool {
        if self.length != now.length || self.playing != now.playing {
            return true;
        }
        if now.length.is_none() {
            return false;
        }
        let since = if now.playing {
            now.at.saturating_duration_since(self.at)
        } else {
            Duration::ZERO
        };
        since >= TIMELINE_EVERY || (self.position + since).abs_diff(now.position) > TIMELINE_SLACK
    }
}

#[cfg(windows)]
pub use win::MediaKeys;

#[cfg(windows)]
mod win {
    use std::{
        sync::mpsc::{Receiver, channel},
        time::{Duration, Instant},
    };

    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::{
        Foundation::{TimeSpan, TypedEventHandler},
        Media::{
            AutoRepeatModeChangeRequestedEventArgs, MediaPlaybackAutoRepeatMode,
            MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
            ShuffleEnabledChangeRequestedEventArgs, SystemMediaTransportControls,
            SystemMediaTransportControlsButton as Button,
            SystemMediaTransportControlsButtonPressedEventArgs,
            SystemMediaTransportControlsTimelineProperties,
        },
        Storage::Streams::{IRandomAccessStream, RandomAccessStreamReference},
        Win32::{
            Foundation::HWND,
            System::WinRT::{
                BSOS_DEFAULT, CreateRandomAccessStreamOverStream,
                ISystemMediaTransportControlsInterop,
            },
            UI::Shell::SHCreateMemStream,
        },
        core::{HSTRING, Result, factory},
    };

    use super::{Image, MediaKey, NowPlaying, PlayState, Repeat, Status, Timeline, Window};

    pub struct MediaKeys {
        controls: SystemMediaTransportControls,
        /// Presses arrive on a Windows worker thread and wait here.
        pressed: Receiver<MediaKey>,
        shown_state: Option<PlayState>,
        shown_song: Option<NowPlaying>,
        shown_shuffle: Option<bool>,
        shown_repeat: Option<Repeat>,
        shown_timeline: Option<Timeline>,
    }

    impl MediaKeys {
        /// None if Windows won't give us a session; the player works without.
        pub fn new(window: &Window) -> Option<Self> {
            let handle = HasWindowHandle::window_handle(window).ok()?;
            let RawWindowHandle::Win32(handle) = handle.as_raw() else {
                return None;
            };
            Self::for_window(HWND(handle.hwnd.get() as *mut _)).ok()
        }

        fn for_window(hwnd: HWND) -> Result<Self> {
            let interop =
                factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
            // SAFETY: `hwnd` is this app's live main window.
            let controls: SystemMediaTransportControls = unsafe { interop.GetForWindow(hwnd)? };
            let (tx, pressed) = channel();
            let (seek_tx, shuffle_tx, repeat_tx) = (tx.clone(), tx.clone(), tx.clone());
            controls.ButtonPressed(&TypedEventHandler::<
                SystemMediaTransportControls,
                SystemMediaTransportControlsButtonPressedEventArgs,
            >::new(move |_, args| {
                let key = match args.ok()?.Button()? {
                    Button::Play => MediaKey::Play,
                    Button::Pause => MediaKey::Pause,
                    Button::Next => MediaKey::Next,
                    Button::Previous => MediaKey::Previous,
                    Button::Stop => MediaKey::Stop,
                    _ => return Ok(()),
                };
                // Fails only once the player is gone.
                tx.send(key).ok();
                Ok(())
            }))?;
            controls.PlaybackPositionChangeRequested(&TypedEventHandler::<
                SystemMediaTransportControls,
                PlaybackPositionChangeRequestedEventArgs,
            >::new(move |_, args| {
                let to = args.ok()?.RequestedPlaybackPosition()?;
                seek_tx.send(MediaKey::Seek(from_span(to))).ok();
                Ok(())
            }))?;
            controls.ShuffleEnabledChangeRequested(&TypedEventHandler::<
                SystemMediaTransportControls,
                ShuffleEnabledChangeRequestedEventArgs,
            >::new(move |_, args| {
                let on = args.ok()?.RequestedShuffleEnabled()?;
                shuffle_tx.send(MediaKey::Shuffle(on)).ok();
                Ok(())
            }))?;
            controls.AutoRepeatModeChangeRequested(&TypedEventHandler::<
                SystemMediaTransportControls,
                AutoRepeatModeChangeRequestedEventArgs,
            >::new(move |_, args| {
                let repeat = match args.ok()?.RequestedAutoRepeatMode()? {
                    MediaPlaybackAutoRepeatMode::Track => Repeat::One,
                    MediaPlaybackAutoRepeatMode::List => Repeat::All,
                    _ => Repeat::Off,
                };
                repeat_tx.send(MediaKey::Repeat(repeat)).ok();
                Ok(())
            }))?;
            controls.SetIsEnabled(true)?;
            controls.SetIsPlayEnabled(true)?;
            controls.SetIsPauseEnabled(true)?;
            controls.SetIsNextEnabled(true)?;
            controls.SetIsPreviousEnabled(true)?;
            controls.SetIsStopEnabled(true)?;
            Ok(Self {
                controls,
                pressed,
                shown_state: None,
                shown_song: None,
                shown_shuffle: None,
                shown_repeat: None,
                shown_timeline: None,
            })
        }

        /// Keys pressed since the last call, in order.
        pub fn take_pressed(&self) -> Vec<MediaKey> {
            self.pressed.try_iter().collect()
        }

        /// Tell Windows what's playing. Cheap when nothing changed.
        pub fn update(&mut self, status: Status) {
            let Status { state, song, .. } = status;
            if self.shown_song != song {
                self.show_song(song.as_ref()).ok();
                self.shown_song = song;
                self.shown_timeline = None;
            }
            if self.shown_shuffle != Some(status.shuffle) {
                self.controls.SetShuffleEnabled(status.shuffle).ok();
                self.shown_shuffle = Some(status.shuffle);
            }
            if self.shown_repeat != Some(status.repeat) {
                self.controls
                    .SetAutoRepeatMode(match status.repeat {
                        Repeat::Off => MediaPlaybackAutoRepeatMode::None,
                        Repeat::All => MediaPlaybackAutoRepeatMode::List,
                        Repeat::One => MediaPlaybackAutoRepeatMode::Track,
                    })
                    .ok();
                self.shown_repeat = Some(status.repeat);
            }
            if self.shown_state != Some(state) {
                self.controls
                    .SetPlaybackStatus(match state {
                        PlayState::Playing => MediaPlaybackStatus::Playing,
                        PlayState::Paused => MediaPlaybackStatus::Paused,
                        PlayState::Stopped => MediaPlaybackStatus::Stopped,
                    })
                    .ok();
                self.shown_state = Some(state);
            }
            let timeline = Timeline {
                position: status.position,
                length: status.length,
                playing: state == PlayState::Playing,
                at: Instant::now(),
            };
            if self.shown_timeline.is_none_or(|t| t.outdated(&timeline)) {
                self.show_timeline(&timeline).ok();
                self.shown_timeline = Some(timeline);
            }
        }

        fn show_timeline(&self, timeline: &Timeline) -> Result<()> {
            // All zero, there's no seek bar.
            let properties = SystemMediaTransportControlsTimelineProperties::new()?;
            if let Some(length) = timeline.length {
                properties.SetEndTime(to_span(length))?;
                properties.SetMaxSeekTime(to_span(length))?;
                properties.SetPosition(to_span(timeline.position.min(length)))?;
            }
            self.controls.UpdateTimelineProperties(&properties)
        }

        fn show_song(&self, song: Option<&NowPlaying>) -> Result<()> {
            let display = self.controls.DisplayUpdater()?;
            display.ClearAll()?;
            if let Some(song) = song {
                display.SetType(MediaPlaybackType::Music)?;
                let music = display.MusicProperties()?;
                music.SetTitle(&HSTRING::from(song.title.as_ref()))?;
                music.SetArtist(&HSTRING::from(song.artist.as_ref()))?;
                music.SetAlbumTitle(&HSTRING::from(song.album.as_ref()))?;
                // A cover Windows can't take shouldn't cost us the title.
                if let Some(cover) = song.cover.as_ref().and_then(|c| cover_stream(c)) {
                    display.SetThumbnail(&cover).ok();
                }
            }
            display.Update()
        }
    }

    /// Windows counts in steps of 100 nanoseconds.
    fn to_span(time: Duration) -> TimeSpan {
        TimeSpan {
            Duration: i64::try_from(time.as_nanos() / 100).unwrap_or(i64::MAX),
        }
    }

    fn from_span(time: TimeSpan) -> Duration {
        Duration::from_micros(time.Duration.max(0) as u64 / 10)
    }

    fn cover_stream(cover: &Image) -> Option<RandomAccessStreamReference> {
        // SAFETY: SHCreateMemStream copies the bytes; both calls only create
        // reference-counted COM objects.
        let stream: IRandomAccessStream = unsafe {
            let mem = SHCreateMemStream(Some(&cover.bytes))?;
            CreateRandomAccessStreamOverStream(&mem, BSOS_DEFAULT).ok()?
        };
        RandomAccessStreamReference::CreateFromStream(&stream).ok()
    }
}

#[cfg(target_os = "android")]
pub use android_media::MediaKeys;

#[cfg(target_os = "android")]
mod android_media {
    use std::{
        sync::mpsc::{Receiver, channel},
        time::{Duration, Instant},
    };

    use gpui_mobile::packages::media_session::{self, MediaAction};

    use super::{MediaKey, NowPlaying, PlayState, Status, Timeline, Window};

    pub struct MediaKeys {
        events: Receiver<MediaKey>,
        shown_state: Option<PlayState>,
        shown_song: Option<NowPlaying>,
        shown_length: Option<Duration>,
        shown_timeline: Option<Timeline>,
    }

    impl MediaKeys {
        pub fn new(_window: &Window) -> Option<Self> {
            if let Err(err) = media_session::init() {
                log::warn!("Android media_session init failed: {err}");
                return None;
            }
            let (tx, rx) = channel();
            let action_tx = tx.clone();
            media_session::set_action_handler(move |action| {
                let key = match action {
                    MediaAction::Play => MediaKey::Play,
                    MediaAction::Pause => MediaKey::Pause,
                    MediaAction::Stop => MediaKey::Stop,
                    MediaAction::Next => MediaKey::Next,
                    MediaAction::Previous => MediaKey::Previous,
                };
                let _ = action_tx.send(key);
            });
            media_session::set_seek_handler(move |pos_ms| {
                let _ = tx.send(MediaKey::Seek(Duration::from_millis(pos_ms)));
            });
            Some(Self {
                events: rx,
                shown_state: None,
                shown_song: None,
                shown_length: None,
                shown_timeline: None,
            })
        }

        pub fn take_pressed(&self) -> Vec<MediaKey> {
            self.events.try_iter().collect()
        }

        pub fn update(&mut self, status: Status) {
            if self.shown_song != status.song || self.shown_length != status.length {
                if let Some(song) = &status.song {
                    let duration_ms = status
                        .length
                        .map_or(0, |d| d.as_millis().min(u64::MAX as u128) as u64);
                    let _ = media_session::set_metadata(&song.title, &song.artist, duration_ms);
                }
                self.shown_song = status.song;
                self.shown_length = status.length;
            }

            let now_timeline = Timeline {
                position: status.position,
                length: status.length,
                playing: status.state == PlayState::Playing,
                at: Instant::now(),
            };
            let state_changed = self.shown_state != Some(status.state);
            let timeline_outdated = self
                .shown_timeline
                .as_ref()
                .is_none_or(|prev| prev.outdated(&now_timeline));
            if state_changed || timeline_outdated {
                let is_playing = status.state == PlayState::Playing;
                let pos_ms = status.position.as_millis().min(u64::MAX as u128) as u64;
                let speed = if is_playing { 1.0 } else { 0.0 };
                let _ = media_session::set_playback_state(is_playing, pos_ms, speed);
                self.shown_state = Some(status.state);
                self.shown_timeline = Some(now_timeline);
            }
        }
    }

    impl Drop for MediaKeys {
        fn drop(&mut self) {
            let _ = media_session::release();
        }
    }
}

#[cfg(not(any(windows, target_os = "android")))]
pub struct MediaKeys;

#[cfg(not(any(windows, target_os = "android")))]
impl MediaKeys {
    pub fn new(_window: &Window) -> Option<Self> {
        None
    }

    pub fn take_pressed(&self) -> Vec<MediaKey> {
        Vec::new()
    }

    pub fn update(&mut self, _status: Status) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_is_told_when_its_count_is_off() {
        let start = Instant::now();
        let secs = Duration::from_secs;
        let at = |position: u64, after: u64, playing: bool| Timeline {
            position: secs(position),
            length: Some(secs(200)),
            playing,
            at: start + secs(after),
        };
        let told = at(10, 0, true);
        // It has counted along.
        assert!(!told.outdated(&at(13, 3, true)));
        // Every few seconds anyway, and at once after a seek or pause.
        assert!(told.outdated(&at(15, 5, true)));
        assert!(told.outdated(&at(90, 1, true)));
        assert!(told.outdated(&at(11, 1, false)));
        // Paused, it stays right however long that takes.
        assert!(!at(10, 0, false).outdated(&at(10, 500, false)));
        assert!(at(10, 0, false).outdated(&at(90, 1, false)));
        // Another song.
        let longer = Timeline {
            length: Some(secs(300)),
            ..told
        };
        assert!(told.outdated(&longer));
    }
}
