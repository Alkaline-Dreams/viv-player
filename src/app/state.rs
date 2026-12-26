//! The smaller pieces of state that [`super::MusicPlayer`] is made of.

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{Bounds, Pixels, Point, SharedString};
use serde::{Deserialize, Serialize};

use crate::{
    files::file_title,
    library::{self, AlbumKey, LibraryTrack},
    tags::metadata,
};

/// One entry in the active playback queue.
#[derive(Clone)]
pub(crate) struct Track {
    pub(crate) id: u64,
    pub(crate) path: PathBuf,
    pub(crate) title: SharedString,
    pub(crate) artist: Option<SharedString>,
    pub(crate) album: Option<SharedString>,
    pub(crate) duration: Option<Duration>,
    pub(crate) thumb: Option<Arc<gpui::Image>>,
    pub(crate) tags_loaded: bool,
    /// Added by hand, or no longer in the playlist or favorites the queue was
    /// started from.
    pub(crate) transient: bool,
    /// Waiting because of "Play next" or "Add to queue": plays before the
    /// rest, and shuffle leaves it alone.
    pub(crate) by_hand: bool,
}

impl Track {
    pub(crate) fn new(id: u64, path: PathBuf) -> Self {
        Self {
            id,
            title: file_title(&path).into(),
            path,
            artist: None,
            album: None,
            duration: None,
            thumb: None,
            tags_loaded: false,
            transient: false,
            by_hand: false,
        }
    }

    pub(crate) fn from_library(id: u64, lib: &LibraryTrack) -> Self {
        Self {
            id,
            path: lib.path.clone(),
            title: lib.title.clone(),
            artist: lib.artist.clone(),
            album: lib.album.clone(),
            duration: lib.duration,
            thumb: lib.thumb.clone(),
            tags_loaded: lib.tags_loaded,
            transient: false,
            by_hand: false,
        }
    }

    pub(crate) fn apply_tags(&mut self, tags: &metadata::BasicTags) {
        if let Some(title) = &tags.title {
            self.title = title.clone().into();
        }
        self.artist = tags.artist.clone().map(Into::into);
        self.album = tags.album.clone().map(Into::into);
        self.duration = tags.duration;
        if tags.thumb.is_some() {
            self.thumb = tags.thumb.clone();
        }
        self.tags_loaded = true;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SliderKind {
    Seek,
    Volume,
    /// The cover of the full-screen player on a phone.
    Cover,
    /// The small player on a phone, which pulls up the full-screen one.
    Player,
    ColorSv,
    ColorHue,
    /// Moving the image in the crop window.
    CropMove,
    CropZoom,
    /// Moving around the enlarged cover.
    Viewer,
    /// Dragging the sidebar's right edge.
    Sidebar,
    /// Sliding a song table sideways by its header.
    Table,
    /// Dragging a list's scrollbar thumb.
    Scrollbar(ScrollTarget),
    /// Drag-selecting text in the playlist name field.
    TextSelect,
    /// Drag-selecting text in the search field.
    SearchSelect,
    /// Drag-selecting text in the search field of the song picker.
    PickerSelect,
    /// Drag-selecting text in a box of the song editor.
    TagSelect(usize),
    /// Drag-selecting text in a line of the Lyrics Editor.
    LyricSelect,
    /// Scrubbing the zoomable waveform inside the Lyrics Editor.
    LyricsWaveform,
}

/// Which scrolling track list or grid a scrollbar drives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ScrollTarget {
    /// Songs, Favorites, album/artist tracks and playlists (`library_scroll`).
    Library,
    /// Albums and Artists card grids (`grid_scroll`).
    Grid,
    /// The playback queue (`playlist_scroll`).
    Queue,
    /// The list of third-party licenses (`credits_smooth`).
    Credits,
    /// The Settings dialog (`settings_smooth`).
    Settings,
    /// The Stats page (`stats_smooth`).
    Stats,
    /// The songs that can be added to a playlist (`picker_scroll`).
    Picker,
}

/// Which text field is capturing typed keystrokes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ActiveInput {
    Search,
    /// The search field of the song picker.
    PickerSearch,
    PlaylistName(usize),
    ColorHex,
    /// A box of the song editor.
    Tag(usize),
    /// Editing a lyric line inside the Lyrics Editor.
    LyricLine,
}

/// What a right-click menu is acting upon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ContextTarget {
    /// A queue entry, by id: the queue moves up as songs finish.
    Queue(u64),
    Library {
        path: PathBuf,
        /// `(playlist_index, track_index_in_playlist)` when opened inside a user playlist.
        playlist_row: Option<(usize, usize)>,
    },
    /// The song in the player bar. Unlike a song in a list, the selection has
    /// nothing to do with it.
    Playing(PathBuf),
    /// A song that was slid to where it's added to a playlist.
    AddToPlaylist {
        path: PathBuf,
        /// The playlist it's in there, which is left out.
        open_playlist: Option<usize>,
    },
    /// All of the selected songs.
    Selected,
    Album(AlbumKey),
    /// By [`library::artist_key_for`].
    Artist(String),
    SidebarPlaylist(usize),
}

pub(crate) struct ContextMenu {
    pub(crate) target: ContextTarget,
    pub(crate) position: Point<Pixels>,
}

/// One row inside a cached playlist view, pointing back to `library_tracks`
/// without cloning `LibraryTrack` structs on every frame.
pub(crate) struct PlaylistRowRef {
    pub(crate) orig_ix: usize,
    pub(crate) lib_ix: Option<usize>,
    pub(crate) fallback_path: PathBuf,
}

/// What the queue was started from. The queue refills from it once every song
/// has played. Favorites and playlists are looked up at that moment, and
/// changes to them show up in the queue right away.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum QueueSource {
    /// These songs: from Songs, an album, an artist or a search. None at all
    /// if the queue was put together by hand.
    Songs(Vec<PathBuf>),
    Favorites,
    Playlist(usize),
}

impl Default for QueueSource {
    fn default() -> Self {
        Self::Songs(Vec::new())
    }
}

/// Cached resolved & filtered view for the active playlist so 60–144 FPS
/// playback frames never re-filter or clone tracks.
pub(crate) struct PlaylistViewCache {
    pub(crate) pl_ix: usize,
    pub(crate) total_count: usize,
    pub(crate) total_duration: Duration,
    pub(crate) visible_paths: Vec<PathBuf>,
    pub(crate) rows: Vec<PlaylistRowRef>,
}

/// Cached filtered/sorted/grouped library views so 60–144 FPS playback frames
/// and search keystrokes only rebuild what the active view actually needs.
pub(crate) struct ViewCache {
    pub(crate) songs_dirty: bool,
    pub(crate) albums_dirty: bool,
    pub(crate) albums_filter_dirty: bool,
    pub(crate) artists_dirty: bool,
    pub(crate) artists_filter_dirty: bool,
    pub(crate) playlist_dirty: bool,
    pub(crate) playlist_grids_dirty: bool,

    pub(crate) songs: Arc<[usize]>,
    pub(crate) favorites: Arc<[usize]>,
    /// The open list of the History page.
    pub(crate) history: Option<(HistoryList, Arc<[usize]>)>,
    pub(crate) history_dirty: bool,
    pub(crate) filtered_albums: Option<Vec<library::AlbumSummary>>,
    pub(crate) all_albums: Vec<library::AlbumSummary>,
    pub(crate) filtered_artists: Option<Vec<library::ArtistSummary>>,
    pub(crate) all_artists: Vec<library::ArtistSummary>,
    /// Cached indices into `all_albums` (sorted oldest-first) for the open ArtistDetail page.
    pub(crate) artist_albums: Option<(String, Vec<usize>)>,
    /// The songs of the open artist, by key, in the order they're shown.
    pub(crate) artist_songs: Option<(String, Arc<[usize]>)>,
    pub(crate) playlist: Option<PlaylistViewCache>,
    /// Up to 4 distinct album-art thumbnails per playlist (indexed by `pl_ix`)
    /// for O(1) rendering of 2x2 collage covers in the sidebar and header.
    pub(crate) playlist_grid_thumbs: Vec<Vec<Arc<gpui::Image>>>,
}

impl Default for ViewCache {
    fn default() -> Self {
        Self {
            songs_dirty: true,
            albums_dirty: true,
            albums_filter_dirty: true,
            artists_dirty: true,
            artists_filter_dirty: true,
            playlist_dirty: true,
            playlist_grids_dirty: true,
            songs: Arc::from([]),
            favorites: Arc::from([]),
            history: None,
            history_dirty: true,
            filtered_albums: None,
            all_albums: Vec::new(),
            filtered_artists: None,
            all_artists: Vec::new(),
            artist_albums: None,
            artist_songs: None,
            playlist: None,
            playlist_grid_thumbs: Vec::new(),
        }
    }
}

impl ViewCache {
    /// The songs of the open list on the History page.
    pub(crate) fn history_songs(&self) -> Arc<[usize]> {
        let songs = self.history.as_ref().map(|(_, songs)| songs.clone());
        songs.unwrap_or_else(|| Arc::from([]))
    }

    /// Every song of the open artist, in the order they're shown and played.
    pub(crate) fn songs_of_artist(&self, key: &str) -> &[usize] {
        match &self.artist_songs {
            Some((k, songs)) if k == key => songs,
            _ => &[],
        }
    }

    pub(crate) fn songs_of_artist_arc(&self, key: &str) -> Arc<[usize]> {
        match &self.artist_songs {
            Some((k, songs)) if k == key => songs.clone(),
            _ => Arc::from([]),
        }
    }

    pub(crate) fn album(&self, key: &AlbumKey) -> Option<&library::AlbumSummary> {
        self.all_albums.iter().find(|album| album.key == *key)
    }

    pub(crate) fn artist(&self, key: &str) -> Option<&library::ArtistSummary> {
        self.all_artists.iter().find(|artist| artist.key == key)
    }

    pub(crate) fn visible_albums(&self) -> &[library::AlbumSummary] {
        self.filtered_albums.as_deref().unwrap_or(&self.all_albums)
    }

    pub(crate) fn visible_artists(&self) -> &[library::ArtistSummary] {
        self.filtered_artists
            .as_deref()
            .unwrap_or(&self.all_artists)
    }
}

/// State of the Track Info modal.
pub(crate) enum InfoModalState {
    Loading(PathBuf),
    Ready(Box<metadata::TrackInfo>),
}

pub(crate) struct PlaylistDrag {
    pub(crate) from: usize,
    /// The whole selection is being dragged, not just the song at `from`.
    pub(crate) many: bool,
    pub(crate) gap: Option<usize>,
    pub(crate) pointer: Point<Pixels>,
    pub(crate) list: Bounds<Pixels>,
    pub(crate) last_frame: Option<Instant>,
}

/// Which view occupies the main content area.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NavView {
    Songs,
    Albums,
    AlbumDetail(AlbumKey),
    Artists,
    ArtistDetail(String),
    /// Mobile hub for Playlists, Favorites, History, Stats, and library actions.
    Library,
    Favorites,
    History(HistoryList),
    Stats,
    Playlist(usize),
    Queue,
    Lyrics,
}

impl NavView {
    /// It has a tab of its own at the bottom of a phone.
    pub(crate) fn is_tab(&self) -> bool {
        matches!(
            self,
            Self::Songs | Self::Albums | Self::Artists | Self::Library | Self::Queue
        )
    }
}

/// The lists on the History page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HistoryList {
    Recent,
    MostPlayed,
    /// Loved, but not played for months.
    Forgotten,
}

impl HistoryList {
    pub(crate) const ALL: [HistoryList; 3] = [
        HistoryList::Recent,
        HistoryList::MostPlayed,
        HistoryList::Forgotten,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            HistoryList::Recent => "Recently played",
            HistoryList::MostPlayed => "Most played",
            HistoryList::Forgotten => "Forgotten favorites",
        }
    }
}
