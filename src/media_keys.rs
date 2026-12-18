//! Media keys (play/pause, next, previous, stop) and the Windows media
//! flyout, through the System Media Transport Controls.
//!
//! Windows routes the keys to whichever app's media session is current, so
//! they work while the player is in the background or minimized, and other
//! players aren't hijacked. The same session shows the song, artist and cover
//! in the volume flyout and on the lock screen.

use std::sync::Arc;

use gpui::{Image, SharedString, Window};

/// A button pressed on the keyboard, a headset or the media flyout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKey {
    Play,
    Pause,
    Next,
    Previous,
    Stop,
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

#[cfg(windows)]
pub use win::MediaKeys;

#[cfg(windows)]
mod win {
    use std::sync::mpsc::{Receiver, channel};

    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::{
        Foundation::TypedEventHandler,
        Media::{
            MediaPlaybackStatus, MediaPlaybackType, SystemMediaTransportControls,
            SystemMediaTransportControlsButton as Button,
            SystemMediaTransportControlsButtonPressedEventArgs,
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

    use super::{Image, MediaKey, NowPlaying, PlayState, Window};

    pub struct MediaKeys {
        controls: SystemMediaTransportControls,
        /// Presses arrive on a Windows worker thread and wait here.
        pressed: Receiver<MediaKey>,
        shown_state: Option<PlayState>,
        shown_song: Option<NowPlaying>,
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
            })
        }

        /// Keys pressed since the last call, in order.
        pub fn take_pressed(&self) -> Vec<MediaKey> {
            self.pressed.try_iter().collect()
        }

        /// Tell Windows what's playing. Cheap when nothing changed.
        pub fn update(&mut self, state: PlayState, song: Option<NowPlaying>) {
            if self.shown_song != song {
                self.show_song(song.as_ref()).ok();
                self.shown_song = song;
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

#[cfg(not(windows))]
pub struct MediaKeys;

#[cfg(not(windows))]
impl MediaKeys {
    pub fn new(_window: &Window) -> Option<Self> {
        None
    }

    pub fn take_pressed(&self) -> Vec<MediaKey> {
        Vec::new()
    }

    pub fn update(&mut self, _state: PlayState, _song: Option<NowPlaying>) {}
}
