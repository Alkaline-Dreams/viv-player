//! Colors taken from covers, to tint the page and the player with, and the
//! large cover of the playing song.

use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{Context, Image, Window};

use crate::{
    app::{
        MusicPlayer,
        state::{NavView, QueueSource},
    },
    library::{PlaylistCoverMode, UserPlaylist},
    lyrics::backdrop::{LyricsBackdrop, tint_of, vivid_tint_of},
    settings::palette,
    theme::{PANEL, lerp},
    ui::{color_picker::blend_rgb, decoded_images::prepare_large_art},
};

/// How long the player takes to change to the next song's color.
const FADE: Duration = Duration::from_millis(450);
/// Covers to remember the colors of.
const MAX_KNOWN: usize = 256;
/// Longest the previous song's large cover stays up while the next one loads.
const LONGEST_WAIT: Duration = Duration::from_millis(500);

/// A color and how much of it there is, from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Tint {
    pub(crate) color: u32,
    pub(crate) strength: f32,
}

impl Tint {
    /// The accent color, as bright as the covers' colors.
    pub(crate) fn accent() -> Self {
        Self::new(Some(tint_of(palette().accent)))
    }

    const NONE: Self = Self {
        color: PANEL,
        strength: 0.,
    };

    fn new(color: Option<u32>) -> Self {
        color.map_or(Self::NONE, |color| Self {
            color,
            strength: 1.,
        })
    }

    fn mix(self, other: Self, t: f32) -> Self {
        // Something without a color fades in or out in the other's.
        let color = if self.strength == 0. {
            other.color
        } else if other.strength == 0. {
            self.color
        } else {
            blend_rgb(self.color, other.color, t)
        };
        Self {
            color,
            strength: lerp(self.strength, other.strength, t),
        }
    }

    /// `base` with at most `amount` of the color in it.
    pub(crate) fn over(self, base: u32, amount: f32) -> u32 {
        blend_rgb(base, self.color, self.strength * amount)
    }
}

#[derive(Clone, Copy)]
enum TintSlot {
    Pending,
    /// `None` if the cover can't be read.
    Ready(Option<u32>),
}

fn color_of(cover: &Image) -> Option<u32> {
    let decoded = image::load_from_memory(&cover.bytes).ok()?;
    Some(LyricsBackdrop::from_image(&decoded, cover.id).tint())
}

pub(crate) struct Tints {
    /// By image id.
    known: HashMap<u64, TintSlot>,
    /// Those ids, oldest first.
    order: VecDeque<u64>,
    from: Tint,
    to: Tint,
    changed: Option<Instant>,
    /// The playing song's color.
    pub(crate) song: Tint,
    /// The colors on the left and right of the album, artist or playlist whose
    /// page is open, from its cover or its icon's gradient.
    pub(crate) page: Option<(u32, u32)>,
    /// The playing song's cover in the sidebar.
    pub(crate) cover: Option<Arc<Image>>,
    /// Since when the next one has been waited for.
    pub(crate) cover_wait: Option<Instant>,
    /// When that cover came on screen.
    cover_opened: Option<Instant>,
}

impl Default for Tints {
    fn default() -> Self {
        Self {
            known: HashMap::new(),
            order: VecDeque::new(),
            from: Tint::NONE,
            to: Tint::NONE,
            changed: None,
            song: Tint::NONE,
            page: None,
            cover: None,
            cover_wait: None,
            cover_opened: None,
        }
    }
}

impl Tints {
    fn insert_slot(&mut self, id: u64, slot: TintSlot) {
        if let Some(existing) = self.known.get_mut(&id) {
            *existing = slot;
            return;
        }
        while self.known.len() >= MAX_KNOWN {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.known.remove(&oldest);
        }
        self.order.push_back(id);
        self.known.insert(id, slot);
    }

    /// A cover's color, or `None` while it's being worked out on another thread.
    fn soon(&mut self, cover: &Arc<Image>, cx: &mut Context<MusicPlayer>) -> Option<Option<u32>> {
        let id = cover.id;
        match self.known.get(&id) {
            Some(TintSlot::Ready(color)) => return Some(*color),
            Some(TintSlot::Pending) => return None,
            None => self.insert_slot(id, TintSlot::Pending),
        }
        let cover = cover.clone();
        let task = cx
            .background_executor()
            .spawn(async move { color_of(&cover) });
        cx.spawn(async move |this, cx| {
            let color = task.await;
            this.update(cx, |this, cx| {
                this.tints.insert_slot(id, TintSlot::Ready(color));
                cx.notify();
            })
            .ok();
        })
        .detach();
        None
    }

    /// A cover's color, worked out right here if it has to be. That takes a few
    /// milliseconds, once, and a page that opens without it would flash.
    fn now(&mut self, cover: &Image) -> Option<u32> {
        if let Some(TintSlot::Ready(color)) = self.known.get(&cover.id) {
            return *color;
        }
        let color = color_of(cover);
        self.insert_slot(cover.id, TintSlot::Ready(color));
        color
    }

    /// What to head for: the song's color, or while that isn't known yet, the
    /// one from before, so that it fades from one to the other.
    fn target(&self, song: Option<Option<u32>>) -> Tint {
        song.map_or(self.to, Tint::new)
    }

    /// The sidebar's cover has only been on screen for a moment.
    pub(crate) fn cover_just_opened(&self) -> bool {
        self.cover_opened
            .is_some_and(|at| at.elapsed() < LONGEST_WAIT)
    }

    /// Head for the playing song's color. Returns whether it's still changing.
    fn step_song(&mut self, to: Tint, now: Instant) -> bool {
        if to != self.to {
            self.from = self.song;
            // There's nothing to change from when the app has just opened.
            self.changed = (self.to != Tint::NONE).then_some(now);
            self.to = to;
        }
        let t = self.changed.map_or(1., |at| {
            now.saturating_duration_since(at).as_secs_f32() / FADE.as_secs_f32()
        });
        if t >= 1. {
            self.changed = None;
            self.song = self.to;
        } else {
            self.song = self.from.mix(self.to, t * t * (3. - 2. * t));
        }
        self.changed.is_some()
    }
}

impl MusicPlayer {
    /// Bring the colors and the sidebar's cover up to date before drawing.
    pub(crate) fn step_tints(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cover = self
            .current_track()
            .and_then(|t| t.thumb.clone())
            .or_else(|| self.meta.as_ref()?.art.clone());
        let song = cover.map_or(Some(None), |cover| self.tints.soon(&cover, cx));
        let target = self.tints.target(song);
        if self.tints.step_song(target, Instant::now()) {
            window.request_animation_frame();
        }

        let cover = match &self.nav {
            NavView::AlbumDetail(key) => {
                let album = self.view_cache.all_albums.iter().find(|a| a.key == *key);
                album.and_then(|a| a.thumb.clone())
            }
            NavView::ArtistDetail(key) => {
                let artist = self.view_cache.all_artists.iter().find(|a| a.key == *key);
                artist.and_then(|a| self.artist_picture(a))
            }
            NavView::Playlist(ix) => {
                let playlist = self.library_store.playlists.get(*ix);
                playlist.and_then(|pl| self.playlist_cover_image(*ix, pl))
            }
            _ => None,
        };
        let page_color = if self.compact_layout() {
            cover.and_then(|c| self.tints.soon(&c, cx)).flatten()
        } else {
            cover.and_then(|c| self.tints.now(&c))
        };
        self.tints.page = match (page_color, &self.nav) {
            // Only the cover's own color, a little darker on the right.
            (Some(color), _) => {
                let color = vivid_tint_of(color);
                Some((color, blend_rgb(color, 0x000000, 0.22)))
            }
            // The icon's tile, from one corner to the other.
            (None, NavView::Playlist(ix)) => self.library_store.playlists.get(*ix).map(|pl| {
                let (start, end) = pl.gradient.stops(palette().accent);
                (vivid_tint_of(start), vivid_tint_of(end))
            }),
            _ => None,
        };
        self.step_sidebar_cover(window, cx);
    }

    /// The image that a playlist's cover is, or starts with.
    fn playlist_cover_image(&self, ix: usize, playlist: &UserPlaylist) -> Option<Arc<Image>> {
        match playlist.cover_mode {
            PlaylistCoverMode::Image(_) => {
                let cover = playlist.custom_cover()?;
                self.custom_covers.get(&cover).cloned()
            }
            PlaylistCoverMode::Grid => {
                let thumbs = self.view_cache.playlist_grid_thumbs.get(ix)?;
                thumbs.first().cloned()
            }
            PlaylistCoverMode::Icon => None,
        }
    }

    /// Change the sidebar's cover once the next one can be drawn, so that it
    /// never blinks.
    fn step_sidebar_cover(&mut self, window: &mut Window, cx: &mut gpui::App) {
        self.step_cover_slide(window);
        let visible =
            self.cover_sliding().is_some() || self.large_cover_fits() && !self.page_shows_cover();
        let Some(track) = self.current_track().filter(|_| visible) else {
            self.tints.cover = None;
            self.tints.cover_wait = None;
            self.tints.cover_opened = None;
            return;
        };
        let small = track.thumb.clone();
        let next = match &self.meta {
            Some(meta) => Some(meta.large_art.clone()),
            // Nothing is going to be read: the file is gone, for one.
            None if self.meta_loading.is_none() => Some(small.clone()),
            None => None,
        };
        self.tints.cover_opened.get_or_insert_with(Instant::now);
        // There's no previous cover to leave up, so it's decoded as it's drawn.
        let at_once = self.tints.cover_just_opened();
        let shown = self.tints.cover.as_ref().map(|c| c.id);
        let ready = next.filter(|next| match next {
            Some(cover) if !at_once && shown != Some(cover.id) => {
                prepare_large_art(cover, window, cx)
            }
            _ => true,
        });
        match ready {
            Some(cover) => {
                self.tints.cover = cover;
                self.tints.cover_wait = None;
            }
            None => {
                let since = self.tints.cover_wait.get_or_insert_with(Instant::now);
                if since.elapsed() >= LONGEST_WAIT {
                    self.tints.cover = small;
                }
            }
        }
    }

    /// The queue was started from this playlist.
    pub(crate) fn playing_from_playlist(&self, ix: usize) -> bool {
        self.current.is_some() && self.active && self.queue_source == QueueSource::Playlist(ix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_song_color_fades_to_the_next() {
        let start = Instant::now();
        let mut tints = Tints::default();
        // At once when the app opens.
        let red = Tint::new(Some(0x80_0000));
        assert!(!tints.step_song(red, start));
        assert_eq!(tints.song, red);

        let blue = Tint::new(Some(0x00_0080));
        assert!(tints.step_song(blue, start));
        assert_eq!(tints.song, red);
        assert!(tints.step_song(blue, start + FADE / 2));
        assert_eq!(tints.song.color, 0x40_0040);
        assert!(!tints.step_song(blue, start + FADE));
        assert_eq!(tints.song, blue);

        // Until the next one is known, it stays as it is.
        assert_eq!(tints.target(None), blue);
        assert_eq!(tints.target(Some(Some(0x80_0000))), red);
        assert_eq!(tints.target(Some(None)), Tint::NONE);

        // Without a cover the color goes, rather than turning gray.
        assert!(tints.step_song(Tint::NONE, start + FADE));
        assert!(tints.step_song(Tint::NONE, start + FADE + FADE / 2));
        assert_eq!(tints.song.color, blue.color);
        assert!((tints.song.strength - 0.5).abs() < 0.01);
    }
}
