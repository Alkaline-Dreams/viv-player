//! Persistent music library: watched folders, tag cache, albums, artists,
//! favorites, user playlists, sorting and multi-word search.
//!
//! Stored at `%APPDATA%\V.IV Player\library.json` alongside `settings.json`.
//! Caching parsed text tags + file timestamps lets multi-thousand-track
//! libraries open instantaneously on subsequent launches while only re-reading
//! new or modified files.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io::Write as _,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering as AtomicOrdering},
    },
    time::{Duration, UNIX_EPOCH},
};

use gpui::{Image, SharedString};
use serde::{Deserialize, Serialize};

use crate::{icons::Icon, metadata::BasicTags, playback::Rng};

pub const UNKNOWN_ARTIST: &str = "Unknown Artist";
pub const UNKNOWN_ALBUM: &str = "Unknown Album";

/// Cached text metadata for one audio file, validated by mtime + byte length.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CachedTags {
    pub mtime_secs: u64,
    pub file_size: u64,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub year: Option<u32>,
    pub duration_ms: Option<u64>,
    /// Hash key into `%APPDATA%\V.IV Player\thumbs\<key>.(jpg|png)` when cached on disk.
    pub thumb_key: Option<u64>,
    /// True once we scanned this track (or its album) and confirmed it has no cover art,
    /// so subsequent launches don't re-open art-less albums on disk every time.
    pub no_art: bool,
    /// Unix timestamp (seconds) when the track was first indexed into the Library.
    /// Preserved across re-tagging so editing metadata doesn't bump old songs to the top.
    pub added_at: u64,
}

impl CachedTags {
    pub fn from_basic(tags: &BasicTags, stamp: (u64, u64)) -> Self {
        Self {
            mtime_secs: stamp.0,
            file_size: stamp.1,
            title: tags.title.clone(),
            artist: tags.artist.clone(),
            album_artist: tags.album_artist.clone(),
            album: tags.album.clone(),
            track_number: tags.track_number,
            disc_number: tags.disc_number,
            year: tags.year,
            duration_ms: tags.duration.map(|d| d.as_millis() as u64),
            thumb_key: None,
            no_art: false,
            added_at: stamp.0,
        }
    }

    pub fn with_added_at(mut self, ts: u64) -> Self {
        self.added_at = ts;
        self
    }

    pub fn added_timestamp(&self) -> u64 {
        if self.added_at > 0 {
            self.added_at
        } else {
            self.mtime_secs
        }
    }

    pub fn matches_stamp(&self, stamp: (u64, u64)) -> bool {
        self.mtime_secs == stamp.0 && self.file_size == stamp.1
    }

    pub fn to_basic(&self) -> BasicTags {
        BasicTags {
            title: self.title.clone(),
            artist: self.artist.clone(),
            album_artist: self.album_artist.clone(),
            album: self.album.clone(),
            track_number: self.track_number,
            disc_number: self.disc_number,
            year: self.year,
            duration: self.duration_ms.map(Duration::from_millis),
            thumb: None,
        }
    }
}

/// Returns `(mtime_secs, file_size)` for cache validation.
pub fn file_stamp(path: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    Some((mtime, meta.len()))
}

/// Selectable icon for user and auto-generated playlists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaylistIcon {
    #[default]
    ListMusic,
    Sparkles,
    Flame,
    Moon,
    Sun,
    Bolt,
    Headphones,
    Star,
    Heart,
    Disc,
    Compass,
    Wolf,
}

impl PlaylistIcon {
    pub const ALL: [PlaylistIcon; 12] = [
        PlaylistIcon::ListMusic,
        PlaylistIcon::Sparkles,
        PlaylistIcon::Flame,
        PlaylistIcon::Moon,
        PlaylistIcon::Sun,
        PlaylistIcon::Bolt,
        PlaylistIcon::Headphones,
        PlaylistIcon::Star,
        PlaylistIcon::Heart,
        PlaylistIcon::Disc,
        PlaylistIcon::Compass,
        PlaylistIcon::Wolf,
    ];

    pub fn icon(self) -> Icon {
        match self {
            PlaylistIcon::ListMusic => Icon::ListMusic,
            PlaylistIcon::Sparkles => Icon::Sparkles,
            PlaylistIcon::Flame => Icon::Flame,
            PlaylistIcon::Moon => Icon::Moon,
            PlaylistIcon::Sun => Icon::Sun,
            PlaylistIcon::Bolt => Icon::Bolt,
            PlaylistIcon::Headphones => Icon::Headphones,
            PlaylistIcon::Star => Icon::Star,
            PlaylistIcon::Heart => Icon::Heart,
            PlaylistIcon::Disc => Icon::Disc,
            PlaylistIcon::Compass => Icon::Compass,
            PlaylistIcon::Wolf => Icon::Wolf,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PlaylistIcon::ListMusic => "Playlist",
            PlaylistIcon::Sparkles => "Sparkles",
            PlaylistIcon::Flame => "Flame",
            PlaylistIcon::Moon => "Moon",
            PlaylistIcon::Sun => "Sun",
            PlaylistIcon::Bolt => "Bolt",
            PlaylistIcon::Headphones => "Headphones",
            PlaylistIcon::Star => "Star",
            PlaylistIcon::Heart => "Heart",
            PlaylistIcon::Disc => "Disc",
            PlaylistIcon::Compass => "Compass",
            PlaylistIcon::Wolf => "Wolf",
        }
    }
}

/// Rule for a live auto-generated playlist computed from the library & play stats.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutoRule {
    /// Random mix of `limit` tracks from the library (refreshable with a new seed).
    QuickMix { limit: usize, seed: u64 },
    /// Newest `limit` tracks by file modification time.
    RecentlyAdded { limit: usize },
    /// Top `limit` tracks by play count.
    MostPlayed { limit: usize },
    /// Last `limit` played tracks, most recent first.
    RecentlyPlayed { limit: usize },
    /// Tracks with zero plays, sampled up to `limit`.
    Unplayed { limit: usize, seed: u64 },
    /// Short, punchy tracks (`duration <= max_secs`).
    ShortTracks { max_secs: u64 },
    /// Extended tracks (`duration >= min_secs`).
    LongTracks { min_secs: u64 },
    /// All tracks released in `start_year..start_year + 10` (e.g. 2020s).
    Decade { start_year: u32 },
    /// All tracks by a specific artist (case-insensitive).
    Artist { artist: String },
}

impl AutoRule {
    pub fn default_name(&self) -> String {
        match self {
            AutoRule::QuickMix { .. } => "Quick Mix".into(),
            AutoRule::RecentlyAdded { .. } => "Recently Added".into(),
            AutoRule::MostPlayed { .. } => "Most Played".into(),
            AutoRule::RecentlyPlayed { .. } => "Recently Played".into(),
            AutoRule::Unplayed { .. } => "Unplayed Gems".into(),
            AutoRule::ShortTracks { .. } => "Short & Punchy".into(),
            AutoRule::LongTracks { .. } => "Long Tracks".into(),
            AutoRule::Decade { start_year } => format!("{start_year}s"),
            AutoRule::Artist { artist } => format!("{artist} Mix"),
        }
    }

    pub fn default_icon(&self) -> PlaylistIcon {
        match self {
            AutoRule::QuickMix { .. } => PlaylistIcon::Bolt,
            AutoRule::RecentlyAdded { .. } => PlaylistIcon::Sparkles,
            AutoRule::MostPlayed { .. } => PlaylistIcon::Flame,
            AutoRule::RecentlyPlayed { .. } => PlaylistIcon::Headphones,
            AutoRule::Unplayed { .. } => PlaylistIcon::Compass,
            AutoRule::ShortTracks { .. } => PlaylistIcon::Sun,
            AutoRule::LongTracks { .. } => PlaylistIcon::Moon,
            AutoRule::Decade { .. } => PlaylistIcon::Disc,
            AutoRule::Artist { .. } => PlaylistIcon::Star,
        }
    }

    pub fn description(&self) -> String {
        match self {
            AutoRule::QuickMix { limit, .. } => format!("{limit} random songs · Refresh anytime"),
            AutoRule::RecentlyAdded { limit } => format!("Newest {limit} songs added to Library"),
            AutoRule::MostPlayed { limit } => format!("Top {limit} songs by play count"),
            AutoRule::RecentlyPlayed { limit } => format!("Last {limit} songs you listened to"),
            AutoRule::Unplayed { limit, .. } => format!("Up to {limit} songs you haven't played yet"),
            AutoRule::ShortTracks { max_secs } => format!("Songs {} min or shorter", max_secs / 60),
            AutoRule::LongTracks { min_secs } => format!("Songs {} min or longer", min_secs / 60),
            AutoRule::Decade { start_year } => {
                format!("Songs from {start_year}–{}", start_year + 9)
            }
            AutoRule::Artist { artist } => format!("All songs by {artist}"),
        }
    }

    pub fn is_reshuffleable(&self) -> bool {
        matches!(self, AutoRule::QuickMix { .. } | AutoRule::Unplayed { .. })
    }

    pub fn reseed(&mut self, new_seed: u64) {
        match self {
            AutoRule::QuickMix { seed, .. } | AutoRule::Unplayed { seed, .. } => *seed = new_seed,
            _ => {}
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserPlaylist {
    pub name: String,
    pub icon: PlaylistIcon,
    /// When `Some`, tracks are computed dynamically from the library & stats.
    pub auto_rule: Option<AutoRule>,
    pub tracks: Vec<PathBuf>,
}

/// Everything persisted in `library.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LibraryStore {
    /// Watched root folders scanned for audio files.
    pub folders: Vec<PathBuf>,
    /// Individual audio files added outside watched folders.
    pub standalone_files: Vec<PathBuf>,
    /// Favorited song paths.
    pub favorites: BTreeSet<PathBuf>,
    /// User-created and auto-generated playlists.
    pub playlists: Vec<UserPlaylist>,
    /// Cached tags keyed by file path so restarts don't re-parse unchanged files.
    pub tag_cache: BTreeMap<PathBuf, CachedTags>,
    /// Number of times each track has been played.
    pub play_counts: BTreeMap<PathBuf, u32>,
    /// Last played Unix timestamp (seconds) per track.
    pub last_played: BTreeMap<PathBuf, u64>,
}

impl LibraryStore {
    pub fn path() -> Option<PathBuf> {
        let base = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("XDG_CONFIG_HOME"))
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".config")))?;
        Some(base.join("V.IV Player").join("library.json"))
    }

    pub fn exists_on_disk() -> bool {
        Self::path().is_some_and(|p| p.exists())
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<LibraryStore>(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(path) = Self::path() else { return Ok(()) };
        self.save_to(&path)
    }

    pub(crate) fn save_to(&self, path: &Path) -> std::io::Result<()> {
        static SAVE_LOCK: Mutex<()> = Mutex::new(());
        static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

        let _guard = SAVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_string(self).map_err(std::io::Error::other)?;
        let seq = TMP_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
        let pid = std::process::id();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("library.json");
        let tmp = path.with_file_name(format!("{file_name}.{pid}.{seq}.tmp"));
        let write_res = (|| -> std::io::Result<()> {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(json.as_bytes())?;
            file.sync_all()?;
            Ok(())
        })();
        if let Err(err) = write_res {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }
        if let Err(err) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }
        Ok(())
    }
}

/// The user's OS `Music` directory (`%USERPROFILE%\Music` on Windows), if present.
pub fn default_music_folder() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    let dir = Path::new(&home).join("Music");
    dir.is_dir().then_some(dir)
}

/// One unique track in the in-memory music library.
#[derive(Clone)]
pub struct LibraryTrack {
    pub path: PathBuf,
    pub title: SharedString,
    pub artist: Option<SharedString>,
    pub album_artist: Option<SharedString>,
    pub album: Option<SharedString>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub year: Option<u32>,
    pub duration: Option<Duration>,
    pub thumb: Option<Arc<Image>>,
    pub thumb_key: Option<u64>,
    pub no_art: bool,
    pub tags_loaded: bool,
    pub added_order: usize,
}

impl LibraryTrack {
    pub fn new(path: PathBuf, added_order: usize) -> Self {
        let title = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        Self {
            path,
            title: title.into(),
            artist: None,
            album_artist: None,
            album: None,
            track_number: None,
            disc_number: None,
            year: None,
            duration: None,
            thumb: None,
            thumb_key: None,
            no_art: false,
            tags_loaded: false,
            added_order,
        }
    }

    pub fn apply_tags(&mut self, tags: BasicTags) {
        if let Some(title) = tags.title {
            self.title = title.into();
        }
        self.artist = tags.artist.map(Into::into);
        self.album_artist = tags.album_artist.map(Into::into);
        self.album = tags.album.map(Into::into);
        self.track_number = tags.track_number;
        self.disc_number = tags.disc_number;
        self.year = tags.year;
        self.duration = tags.duration;
        if tags.thumb.is_some() {
            self.thumb = tags.thumb;
        }
        self.tags_loaded = true;
    }

    pub fn display_artist(&self) -> &str {
        self.artist.as_deref().unwrap_or(UNKNOWN_ARTIST)
    }

    pub fn group_artist(&self) -> &str {
        self.album_artist
            .as_deref()
            .or(self.artist.as_deref())
            .unwrap_or(UNKNOWN_ARTIST)
    }

    pub fn display_album(&self) -> &str {
        self.album.as_deref().unwrap_or(UNKNOWN_ALBUM)
    }
}

/// Column sort modes for the Library Songs table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SongSort {
    #[default]
    Title,
    Artist,
    Album,
    Duration,
    Added,
}

/// Zero-allocation case-insensitive natural sort ("2 - Track" before "10 - Track").
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut ra, mut rb) = (a, b);
    while let (Some(ac), Some(bc)) = (ra.chars().next(), rb.chars().next()) {
        if ac.is_ascii_digit() && bc.is_ascii_digit() {
            let na = ra
                .bytes()
                .position(|b| !b.is_ascii_digit())
                .unwrap_or(ra.len());
            let nb = rb
                .bytes()
                .position(|b| !b.is_ascii_digit())
                .unwrap_or(rb.len());
            let (da, db) = (&ra[..na], &rb[..nb]);
            let (ta, tb) = (da.trim_start_matches('0'), db.trim_start_matches('0'));
            let ord = ta
                .len()
                .cmp(&tb.len())
                .then_with(|| ta.cmp(tb))
                .then_with(|| da.len().cmp(&db.len()));
            if ord != Ordering::Equal {
                return ord;
            }
            ra = &ra[na..];
            rb = &rb[nb..];
        } else {
            let ord = ac.to_ascii_lowercase().cmp(&bc.to_ascii_lowercase());
            if ord != Ordering::Equal {
                return ord;
            }
            ra = &ra[ac.len_utf8()..];
            rb = &rb[bc.len_utf8()..];
        }
    }
    (!ra.is_empty()).cmp(&!rb.is_empty())
}

/// Album-tracklist comparator: disc #, then track #, then natural title.
pub fn album_track_cmp(a: &LibraryTrack, b: &LibraryTrack) -> Ordering {
    a.disc_number
        .unwrap_or(1)
        .cmp(&b.disc_number.unwrap_or(1))
        .then_with(|| {
            a.track_number
                .unwrap_or(u32::MAX)
                .cmp(&b.track_number.unwrap_or(u32::MAX))
        })
        .then_with(|| natural_cmp(&a.title, &b.title))
}

/// Sort a slice of `LibraryTrack` indices according to `sort` and direction.
pub fn sort_track_indices(
    tracks: &[LibraryTrack],
    indices: &mut [usize],
    sort: SongSort,
    ascending: bool,
) {
    indices.sort_by(|&ia, &ib| {
        let (a, b) = (&tracks[ia], &tracks[ib]);
        let ord = match sort {
            SongSort::Title => natural_cmp(&a.title, &b.title)
                .then_with(|| natural_cmp(a.display_artist(), b.display_artist()))
                .then_with(|| natural_cmp(a.display_album(), b.display_album())),
            SongSort::Artist => natural_cmp(a.display_artist(), b.display_artist())
                .then_with(|| a.year.unwrap_or(u32::MAX).cmp(&b.year.unwrap_or(u32::MAX)))
                .then_with(|| natural_cmp(a.display_album(), b.display_album()))
                .then_with(|| album_track_cmp(a, b)),
            SongSort::Album => natural_cmp(a.display_album(), b.display_album())
                .then_with(|| natural_cmp(a.group_artist(), b.group_artist()))
                .then_with(|| album_track_cmp(a, b)),
            SongSort::Duration => {
                let da = a.duration.unwrap_or(Duration::MAX);
                let db = b.duration.unwrap_or(Duration::MAX);
                da.cmp(&db).then_with(|| natural_cmp(&a.title, &b.title))
            }
            SongSort::Added => a.added_order.cmp(&b.added_order),
        };
        if ascending { ord } else { ord.reverse() }
    });
}

/// Case-insensitive multi-word search across title, artist, album artist,
/// album, and year.
pub fn matches_query(track: &LibraryTrack, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    let year_buf = track.year.map(|y| y.to_string());
    query.split_whitespace().all(|token| {
        contains_ignore_case(&track.title, token)
            || track.artist.as_deref().is_some_and(|s| contains_ignore_case(s, token))
            || track
                .album_artist
                .as_deref()
                .is_some_and(|s| contains_ignore_case(s, token))
            || track.album.as_deref().is_some_and(|s| contains_ignore_case(s, token))
            || year_buf.as_deref().is_some_and(|s| s.contains(token))
    })
}

pub fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if haystack.is_ascii() && needle.is_ascii() {
        let nb = needle.as_bytes();
        return haystack
            .as_bytes()
            .windows(nb.len())
            .any(|w| w.eq_ignore_ascii_case(nb));
    }
    let h = haystack.to_lowercase();
    let n = needle.to_lowercase();
    h.contains(&n)
}

/// Case-insensitive key identifying an album: `(album_lower, artist_lower)`.
pub type AlbumKey = (String, String);

pub fn album_key_for(track: &LibraryTrack) -> AlbumKey {
    (
        track.display_album().to_lowercase(),
        track.group_artist().to_lowercase(),
    )
}

pub fn artist_key_for(track: &LibraryTrack) -> String {
    track.display_artist().to_lowercase()
}

#[derive(Clone)]
pub struct AlbumSummary {
    pub key: AlbumKey,
    pub title: SharedString,
    pub artist: SharedString,
    pub year: Option<u32>,
    /// Indices into `LibraryTrack` slice, ordered by disc & track number.
    pub track_indices: Vec<usize>,
    pub total_duration: Duration,
    pub thumb: Option<Arc<Image>>,
}

#[derive(Clone)]
pub struct ArtistSummary {
    pub key: String,
    pub name: SharedString,
    pub album_count: usize,
    /// Indices into `LibraryTrack` slice, ordered chronologically by album & track.
    pub track_indices: Vec<usize>,
    pub total_duration: Duration,
    pub thumb: Option<Arc<Image>>,
}

/// Group library tracks into albums, sorted by album title (and filtered by `query`).
pub fn group_albums(tracks: &[LibraryTrack], query: &str) -> Vec<AlbumSummary> {
    let mut map: HashMap<AlbumKey, AlbumSummary> = HashMap::new();
    for (ix, track) in tracks.iter().enumerate() {
        if !matches_query(track, query) {
            continue;
        }
        let key = album_key_for(track);
        let entry = map.entry(key.clone()).or_insert_with(|| AlbumSummary {
            key,
            title: track.display_album().to_string().into(),
            artist: track.group_artist().to_string().into(),
            year: track.year,
            track_indices: Vec::new(),
            total_duration: Duration::ZERO,
            thumb: track.thumb.clone(),
        });
        entry.track_indices.push(ix);
        if let Some(d) = track.duration {
            entry.total_duration += d;
        }
        if entry.year.is_none() && track.year.is_some() {
            entry.year = track.year;
        }
        if entry.thumb.is_none() && track.thumb.is_some() {
            entry.thumb = track.thumb.clone();
        }
    }

    let mut albums: Vec<AlbumSummary> = map.into_values().collect();
    for album in &mut albums {
        album
            .track_indices
            .sort_by(|&a, &b| album_track_cmp(&tracks[a], &tracks[b]));
    }
    albums.sort_by(|a, b| {
        // Put tagged albums ahead of "Unknown Album".
        let a_unknown = a.title.as_ref() == UNKNOWN_ALBUM;
        let b_unknown = b.title.as_ref() == UNKNOWN_ALBUM;
        a_unknown
            .cmp(&b_unknown)
            .then_with(|| natural_cmp(&a.title, &b.title))
            .then_with(|| natural_cmp(&a.artist, &b.artist))
    });
    albums
}

/// Group library tracks into artists, sorted by artist name (and filtered by `query`).
pub fn group_artists(tracks: &[LibraryTrack], query: &str) -> Vec<ArtistSummary> {
    struct Builder {
        summary: ArtistSummary,
        albums: HashSet<String>,
    }

    let mut map: HashMap<String, Builder> = HashMap::new();
    for (ix, track) in tracks.iter().enumerate() {
        if !matches_query(track, query) {
            continue;
        }
        let key = artist_key_for(track);
        let entry = map.entry(key.clone()).or_insert_with(|| Builder {
            summary: ArtistSummary {
                key,
                name: track.display_artist().to_string().into(),
                album_count: 0,
                track_indices: Vec::new(),
                total_duration: Duration::ZERO,
                thumb: track.thumb.clone(),
            },
            albums: HashSet::new(),
        });
        entry.summary.track_indices.push(ix);
        entry.albums.insert(track.display_album().to_lowercase());
        if let Some(d) = track.duration {
            entry.summary.total_duration += d;
        }
        if entry.summary.thumb.is_none() && track.thumb.is_some() {
            entry.summary.thumb = track.thumb.clone();
        }
    }

    let mut artists: Vec<ArtistSummary> = map
        .into_values()
        .map(|mut b| {
            b.summary.album_count = b.albums.len();
            b.summary.track_indices.sort_by(|&ia, &ib| {
                let (ta, tb) = (&tracks[ia], &tracks[ib]);
                ta.year
                    .unwrap_or(u32::MAX)
                    .cmp(&tb.year.unwrap_or(u32::MAX))
                    .then_with(|| natural_cmp(ta.display_album(), tb.display_album()))
                    .then_with(|| album_track_cmp(ta, tb))
            });
            b.summary
        })
        .collect();

    artists.sort_by(|a, b| {
        let a_unknown = a.name.as_ref() == UNKNOWN_ARTIST;
        let b_unknown = b.name.as_ref() == UNKNOWN_ARTIST;
        a_unknown
            .cmp(&b_unknown)
            .then_with(|| natural_cmp(&a.name, &b.name))
    });
    artists
}

/// Resolve a playlist's effective track paths (static for manual playlists,
/// dynamically computed from the library & play history for auto playlists).
pub fn resolve_playlist_tracks(
    playlist: &UserPlaylist,
    tracks: &[LibraryTrack],
    store: &LibraryStore,
) -> Vec<PathBuf> {
    let Some(rule) = &playlist.auto_rule else {
        return playlist.tracks.clone();
    };
    match rule {
        AutoRule::QuickMix { limit, seed } => {
            let mut indices: Vec<usize> = (0..tracks.len()).collect();
            shuffle_slice(&mut indices, *seed);
            indices
                .into_iter()
                .take(*limit)
                .map(|i| tracks[i].path.clone())
                .collect()
        }
        AutoRule::RecentlyAdded { limit } => {
            let mut items: Vec<(u64, usize)> = tracks
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    let added = store
                        .tag_cache
                        .get(&t.path)
                        .map_or(0, CachedTags::added_timestamp);
                    (added, i)
                })
                .collect();
            items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
            items
                .into_iter()
                .take(*limit)
                .map(|(_, i)| tracks[i].path.clone())
                .collect()
        }
        AutoRule::MostPlayed { limit } => {
            let mut items: Vec<(u32, u64, usize)> = tracks
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    let count = store.play_counts.get(&t.path).copied().unwrap_or(0);
                    (count > 0).then(|| {
                        let last = store.last_played.get(&t.path).copied().unwrap_or(0);
                        (count, last, i)
                    })
                })
                .collect();
            items.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| natural_cmp(&tracks[a.2].title, &tracks[b.2].title))
            });
            items
                .into_iter()
                .take(*limit)
                .map(|(_, _, i)| tracks[i].path.clone())
                .collect()
        }
        AutoRule::RecentlyPlayed { limit } => {
            let mut items: Vec<(u64, usize)> = tracks
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    let ts = store.last_played.get(&t.path).copied().unwrap_or(0);
                    (ts > 0).then_some((ts, i))
                })
                .collect();
            items.sort_by_key(|a| std::cmp::Reverse(a.0));
            items
                .into_iter()
                .take(*limit)
                .map(|(_, i)| tracks[i].path.clone())
                .collect()
        }
        AutoRule::Unplayed { limit, seed } => {
            let mut indices: Vec<usize> = tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| store.play_counts.get(&t.path).copied().unwrap_or(0) == 0)
                .map(|(i, _)| i)
                .collect();
            shuffle_slice(&mut indices, *seed);
            indices
                .into_iter()
                .take(*limit)
                .map(|i| tracks[i].path.clone())
                .collect()
        }
        AutoRule::ShortTracks { max_secs } => {
            let max = Duration::from_secs(*max_secs);
            let mut indices: Vec<usize> = tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| t.duration.is_some_and(|d| !d.is_zero() && d <= max))
                .map(|(i, _)| i)
                .collect();
            sort_track_indices(tracks, &mut indices, SongSort::Duration, true);
            indices
                .into_iter()
                .map(|i| tracks[i].path.clone())
                .collect()
        }
        AutoRule::LongTracks { min_secs } => {
            let min = Duration::from_secs(*min_secs);
            let mut indices: Vec<usize> = tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| t.duration.is_some_and(|d| d >= min))
                .map(|(i, _)| i)
                .collect();
            sort_track_indices(tracks, &mut indices, SongSort::Duration, false);
            indices
                .into_iter()
                .map(|i| tracks[i].path.clone())
                .collect()
        }
        AutoRule::Decade { start_year } => {
            let end_year = start_year.saturating_add(10);
            let mut indices: Vec<usize> = tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| t.year.is_some_and(|y| y >= *start_year && y < end_year))
                .map(|(i, _)| i)
                .collect();
            indices.sort_by(|&ia, &ib| {
                let (a, b) = (&tracks[ia], &tracks[ib]);
                a.year
                    .cmp(&b.year)
                    .then_with(|| natural_cmp(a.display_album(), b.display_album()))
                    .then_with(|| album_track_cmp(a, b))
            });
            indices
                .into_iter()
                .map(|i| tracks[i].path.clone())
                .collect()
        }
        AutoRule::Artist { artist } => {
            let needle = artist.to_lowercase();
            let mut indices: Vec<usize> = tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| {
                    t.artist
                        .as_deref()
                        .is_some_and(|a| a.to_lowercase() == needle)
                        || t.album_artist
                            .as_deref()
                            .is_some_and(|a| a.to_lowercase() == needle)
                })
                .map(|(i, _)| i)
                .collect();
            indices.sort_by(|&ia, &ib| {
                let (a, b) = (&tracks[ia], &tracks[ib]);
                a.year
                    .unwrap_or(u32::MAX)
                    .cmp(&b.year.unwrap_or(u32::MAX))
                    .then_with(|| natural_cmp(a.display_album(), b.display_album()))
                    .then_with(|| album_track_cmp(a, b))
            });
            indices
                .into_iter()
                .map(|i| tracks[i].path.clone())
                .collect()
        }
    }
}

/// Decades represented in the library, sorted newest-first as `(start_year, count)`.
pub fn available_decades(tracks: &[LibraryTrack]) -> Vec<(u32, usize)> {
    let mut counts: BTreeMap<u32, usize> = BTreeMap::new();
    for t in tracks {
        if let Some(year) = t.year {
            let decade = (year / 10) * 10;
            *counts.entry(decade).or_default() += 1;
        }
    }
    counts.into_iter().rev().collect()
}

fn shuffle_slice<T>(slice: &mut [T], seed: u64) {
    let mut rng = Rng::new(seed);
    for i in (1..slice.len()).rev() {
        let j = rng.below(i + 1);
        slice.swap(i, j);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_track(
        path: &str,
        title: &str,
        artist: &str,
        album: &str,
        disc: Option<u32>,
        track_no: Option<u32>,
        year: Option<u32>,
    ) -> LibraryTrack {
        let mut t = LibraryTrack::new(PathBuf::from(path), 0);
        t.apply_tags(BasicTags {
            title: Some(title.into()),
            artist: Some(artist.into()),
            album_artist: None,
            album: Some(album.into()),
            track_number: track_no,
            disc_number: disc,
            year,
            duration: Some(Duration::from_secs(180)),
            thumb: None,
        });
        t
    }

    #[test]
    fn groups_albums_and_orders_tracks_by_disc_and_track_number() {
        let tracks = vec![
            sample_track("c.flac", "Zeta", "Vesper", "Rubicon", Some(1), Some(3), Some(2023)),
            sample_track("a.flac", "Alpha", "Vesper", "Rubicon", Some(2), Some(1), Some(2023)),
            sample_track("b.flac", "Beta", "Vesper", "Rubicon", Some(1), Some(1), Some(2023)),
        ];
        let albums = group_albums(&tracks, "");
        assert_eq!(albums.len(), 1);
        assert_eq!(albums[0].title.as_ref(), "Rubicon");
        // Disc 1 Track 1 -> Disc 1 Track 3 -> Disc 2 Track 1
        assert_eq!(albums[0].track_indices, vec![2, 0, 1]);
        assert_eq!(albums[0].total_duration, Duration::from_secs(540));
    }

    #[test]
    fn multi_word_search_matches_across_fields() {
        let t = sample_track("a.flac", "Coral Riff", "Rusty", "Fires of Rubicon", Some(1), Some(2), Some(2023));
        assert!(matches_query(&t, "rusty coral"));
        assert!(matches_query(&t, "RUBICON 2023"));
        assert!(!matches_query(&t, "rusty missing"));
    }

    #[test]
    fn cached_tags_validate_stamp_and_round_trip() {
        let basic = BasicTags {
            title: Some("Song".into()),
            artist: Some("Artist".into()),
            album_artist: Some("Album Artist".into()),
            album: Some("Album".into()),
            track_number: Some(4),
            disc_number: Some(1),
            year: Some(2025),
            duration: Some(Duration::from_millis(123_456)),
            thumb: None,
        };
        let cached = CachedTags::from_basic(&basic, (1000, 4096));
        assert!(cached.matches_stamp((1000, 4096)));
        assert!(!cached.matches_stamp((1001, 4096)));
        let restored = cached.to_basic();
        assert_eq!(restored.title.as_deref(), Some("Song"));
        assert_eq!(restored.track_number, Some(4));
        assert_eq!(restored.year, Some(2025));
        assert_eq!(restored.duration, Some(Duration::from_millis(123_456)));
    }

    #[test]
    fn auto_playlists_resolve_from_tags_and_play_stats() {
        let mut t1 = sample_track("a.flac", "One", "Alpha", "Alb", Some(1), Some(1), Some(2023));
        t1.duration = Some(Duration::from_secs(140));
        let mut t2 = sample_track("b.flac", "Two", "Beta", "Alb2", Some(1), Some(1), Some(2015));
        t2.duration = Some(Duration::from_secs(360));
        let tracks = vec![t1, t2];

        let mut store = LibraryStore::default();
        store.play_counts.insert(PathBuf::from("b.flac"), 5);
        store.last_played.insert(PathBuf::from("b.flac"), 1_700_000_000);

        let pl = |rule| UserPlaylist {
            name: "Test".into(),
            icon: PlaylistIcon::Sparkles,
            auto_rule: Some(rule),
            tracks: Vec::new(),
        };

        assert_eq!(
            resolve_playlist_tracks(&pl(AutoRule::MostPlayed { limit: 10 }), &tracks, &store),
            vec![PathBuf::from("b.flac")]
        );
        assert_eq!(
            resolve_playlist_tracks(&pl(AutoRule::Unplayed { limit: 10, seed: 7 }), &tracks, &store),
            vec![PathBuf::from("a.flac")]
        );
        assert_eq!(
            resolve_playlist_tracks(&pl(AutoRule::ShortTracks { max_secs: 180 }), &tracks, &store),
            vec![PathBuf::from("a.flac")]
        );
        assert_eq!(
            resolve_playlist_tracks(&pl(AutoRule::LongTracks { min_secs: 300 }), &tracks, &store),
            vec![PathBuf::from("b.flac")]
        );
        assert_eq!(
            resolve_playlist_tracks(&pl(AutoRule::Decade { start_year: 2020 }), &tracks, &store),
            vec![PathBuf::from("a.flac")]
        );
        assert_eq!(available_decades(&tracks), vec![(2020, 1), (2010, 1)]);
    }

    #[test]
    fn concurrent_library_saves_remain_valid_json() {
        let dir = std::env::temp_dir().join(format!("viv_save_race_{}", std::process::id()));
        let path = dir.join("library.json");
        let _ = std::fs::remove_dir_all(&dir);

        let mut store = LibraryStore::default();
        store.favorites.insert(PathBuf::from("a.flac"));
        store.tag_cache.insert(
            PathBuf::from("a.flac"),
            CachedTags {
                mtime_secs: 100,
                file_size: 200,
                no_art: true,
                added_at: 50,
                ..Default::default()
            },
        );

        let handles: Vec<_> = (0..6)
            .map(|_| {
                let s = store.clone();
                let p = path.clone();
                std::thread::spawn(move || s.save_to(&p).unwrap())
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }

        let raw = std::fs::read_to_string(&path).unwrap();
        let loaded: LibraryStore = serde_json::from_str(&raw).unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(loaded, store);
        assert!(loaded.tag_cache[&PathBuf::from("a.flac")].no_art);
        assert_eq!(
            loaded.tag_cache[&PathBuf::from("a.flac")].added_timestamp(),
            50
        );
    }
}
