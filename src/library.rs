//! Persistent music library: watched folders, tag cache, albums, artists,
//! favorites, user playlists, sorting and multi-word search.
//!
//! Stored as `library.json` in the app-data folder.
//! Caching parsed text tags + file timestamps lets multi-thousand-track
//! libraries open instantaneously on subsequent launches while only re-reading
//! new or modified files.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};

use gpui::{Image, SharedString};
use serde::{Deserialize, Deserializer, Serialize};

use crate::{
    audio::loudness::Loudness,
    history::Plays,
    lyrics::sync::LyricsSync,
    tags::metadata::BasicTags,
    ui::color_picker::{hsv_to_rgb, rgb_to_hsv},
    ui::icons::Icon,
};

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

/// The picture on a playlist that has no cover of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaylistIcon {
    /// Also stands in for icons that are no longer there.
    #[default]
    #[serde(alias = "ListMusic", alias = "Sparkles")]
    Cassette,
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
    Piano,
    Planet,
    Rocket,
    Mountain,
    /// Took the place of the waves.
    #[serde(alias = "Waves")]
    Bee,
    Rain,
    Snowflake,
    Leaf,
    Flower,
    Coffee,
    Car,
    Gamepad,
    Dumbbell,
    Crown,
    Gem,
    Ghost,
    Skull,
}

impl PlaylistIcon {
    pub const ALL: [PlaylistIcon; 28] = [
        PlaylistIcon::Cassette,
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
        PlaylistIcon::Piano,
        PlaylistIcon::Planet,
        PlaylistIcon::Rocket,
        PlaylistIcon::Mountain,
        PlaylistIcon::Bee,
        PlaylistIcon::Rain,
        PlaylistIcon::Snowflake,
        PlaylistIcon::Leaf,
        PlaylistIcon::Flower,
        PlaylistIcon::Coffee,
        PlaylistIcon::Car,
        PlaylistIcon::Gamepad,
        PlaylistIcon::Dumbbell,
        PlaylistIcon::Crown,
        PlaylistIcon::Gem,
        PlaylistIcon::Ghost,
        PlaylistIcon::Skull,
    ];

    pub fn icon(self) -> Icon {
        match self {
            PlaylistIcon::Cassette => Icon::Cassette,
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
            PlaylistIcon::Piano => Icon::Piano,
            PlaylistIcon::Planet => Icon::Planet,
            PlaylistIcon::Rocket => Icon::Rocket,
            PlaylistIcon::Mountain => Icon::Mountain,
            PlaylistIcon::Bee => Icon::Bee,
            PlaylistIcon::Rain => Icon::Rain,
            PlaylistIcon::Snowflake => Icon::Snowflake,
            PlaylistIcon::Leaf => Icon::Leaf,
            PlaylistIcon::Flower => Icon::Flower,
            PlaylistIcon::Coffee => Icon::Coffee,
            PlaylistIcon::Car => Icon::Car,
            PlaylistIcon::Gamepad => Icon::Gamepad,
            PlaylistIcon::Dumbbell => Icon::Dumbbell,
            PlaylistIcon::Crown => Icon::Crown,
            PlaylistIcon::Gem => Icon::Gem,
            PlaylistIcon::Ghost => Icon::Ghost,
            PlaylistIcon::Skull => Icon::Skull,
        }
    }
}

/// Colour of a playlist's icon tile. The names are what saved files use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaylistGradient {
    /// Follows the accent chosen in Settings.
    #[default]
    Accent,
    Ocean,
    Sunset,
    Aurora,
    Ember,
    Berry,
    Midnight,
    Gold,
    Forest,
    /// User-picked 2-stop diagonal gradient (`0xRRGGBB` each).
    Custom {
        start: u32,
        end: u32,
    },
}

impl PlaylistGradient {
    pub const ALL: [PlaylistGradient; 9] = [
        PlaylistGradient::Accent,
        PlaylistGradient::Ocean,
        PlaylistGradient::Sunset,
        PlaylistGradient::Aurora,
        PlaylistGradient::Ember,
        PlaylistGradient::Berry,
        PlaylistGradient::Midnight,
        PlaylistGradient::Gold,
        PlaylistGradient::Forest,
    ];

    /// The colors of the tile's top left and bottom right corners.
    pub fn stops(self, accent: u32) -> (u32, u32) {
        match self {
            PlaylistGradient::Accent => (accent & 0x00ff_ffff, shade(accent, 40., 0.42)),
            PlaylistGradient::Ocean => (0x2fb4c8, 0x1a2f78),
            PlaylistGradient::Sunset => (0xffa04f, 0x6a2a86),
            PlaylistGradient::Aurora => (0x45d6a0, 0x46309a),
            PlaylistGradient::Ember => (0xff8340, 0x6e1030),
            PlaylistGradient::Berry => (0xe85d92, 0x3f2580),
            PlaylistGradient::Midnight => (0x62759f, 0x10122a),
            PlaylistGradient::Gold => (0xffd766, 0xa4481c),
            PlaylistGradient::Forest => (0x8cc665, 0x0d4046),
            PlaylistGradient::Custom { start, end } => (start & 0x00ff_ffff, end & 0x00ff_ffff),
        }
    }

    /// The color that lights the top right corner. `Custom` has only the two
    /// that were picked.
    pub fn glow(self, accent: u32) -> Option<u32> {
        Some(match self {
            PlaylistGradient::Accent => shade(accent, 22., 0.86),
            PlaylistGradient::Ocean => 0x2f7fd6,
            PlaylistGradient::Sunset => 0xf0506a,
            PlaylistGradient::Aurora => 0x2f86c9,
            PlaylistGradient::Ember => 0xdb2f3c,
            PlaylistGradient::Berry => 0xa03fc4,
            PlaylistGradient::Midnight => 0x46408a,
            PlaylistGradient::Gold => 0xf2973a,
            PlaylistGradient::Forest => 0x2f9d78,
            PlaylistGradient::Custom { .. } => return None,
        })
    }
}

/// `color` at `value` times its brightness, with its hue turned by `degrees`
/// toward blue-violet, the way shadows do.
fn shade(color: u32, degrees: f32, value: f32) -> u32 {
    const SHADOW_HUE: f32 = 260.;
    let (h, s, v) = rgb_to_hsv(color & 0x00ff_ffff);
    let turn = (SHADOW_HUE - h + 180.).rem_euclid(360.) - 180.;
    hsv_to_rgb(h + turn.clamp(-degrees, degrees), s, v * value)
}

/// How a playlist's cover tile is rendered in the sidebar and header.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaylistCoverMode {
    /// The chosen icon on the chosen colour.
    #[default]
    Icon,
    /// 2x2 collage of up to four distinct album covers from the playlist's tracks.
    Grid,
    /// User-selected image file from disk.
    Image(PathBuf),
}

/// A square part of an image, in its pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct CropSquare {
    pub x: u32,
    pub y: u32,
    pub side: u32,
}

impl CropSquare {
    /// The largest one in the middle.
    pub fn centered(width: u32, height: u32) -> Self {
        let side = width.min(height);
        Self {
            x: (width - side) / 2,
            y: (height - side) / 2,
            side,
        }
    }

    /// Moved and shrunk as needed to fit an image this large. The file may
    /// have been replaced by a smaller one.
    pub fn within(self, width: u32, height: u32) -> Self {
        let side = self.side.max(1).min(width).min(height);
        Self {
            x: self.x.min(width - side),
            y: self.y.min(height - side),
            side,
        }
    }
}

/// How an image is made larger or smaller.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ImageFilter {
    /// Lanczos, both ways.
    #[default]
    Smooth,
    /// Keeps the hard edges of pixel art.
    Nearest,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserPlaylist {
    pub name: String,
    pub icon: PlaylistIcon,
    pub gradient: PlaylistGradient,
    pub cover_mode: PlaylistCoverMode,
    /// The part of a [`PlaylistCoverMode::Image`] to show, if not its middle.
    pub image_crop: Option<CropSquare>,
    pub image_filter: ImageFilter,
    /// In the order the user put them.
    pub tracks: Vec<PathBuf>,
    /// The column to show and play them by, instead of in their own order.
    #[serde(deserialize_with = "playlist_sort")]
    pub sort: Option<SongSort>,
    pub sort_descending: bool,
}

/// Playlists could be sorted by when their songs were last played once. Those
/// are in their own order now.
fn playlist_sort<'de, D: Deserializer<'de>>(from: D) -> Result<Option<SongSort>, D::Error> {
    let sort = Option::<SongSort>::deserialize(from)?;
    Ok(sort.filter(|sort| *sort != SongSort::LastPlayed))
}

/// An image file, and how to show it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CustomCover {
    pub path: PathBuf,
    /// The part to show, if not its middle.
    #[serde(default)]
    pub crop: Option<CropSquare>,
    #[serde(default)]
    pub filter: ImageFilter,
}

impl UserPlaylist {
    pub fn custom_cover(&self) -> Option<CustomCover> {
        match &self.cover_mode {
            PlaylistCoverMode::Image(path) => Some(CustomCover {
                path: path.clone(),
                crop: self.image_crop,
                filter: self.image_filter,
            }),
            _ => None,
        }
    }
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
    /// User-created playlists.
    pub playlists: Vec<UserPlaylist>,
    /// Cached tags keyed by file path so restarts don't re-parse unchanged files.
    pub tag_cache: BTreeMap<PathBuf, CachedTags>,
    /// Songs whose lyrics need their own timing.
    pub lyrics_sync: BTreeMap<PathBuf, LyricsSync>,
    /// Songs that keep their own lyrics, or none, rather than any from online.
    pub no_lyrics_lookup: BTreeSet<PathBuf>,
    /// Songs given a cover of their own, so they don't share their album's.
    pub own_art: BTreeSet<PathBuf>,
    /// Pictures chosen for artists, by [`artist_key_for`].
    pub artist_pictures: BTreeMap<String, CustomCover>,
    /// How loud each song is, for playing them all at the same level.
    pub loudness: BTreeMap<PathBuf, Loudness>,
}

/// The user's OS `Music` directory (`%USERPROFILE%\Music` on Windows,
/// `/storage/emulated/0/Music` on Android), if present.
pub fn default_music_folder() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        let dir = PathBuf::from("/storage/emulated/0/Music");
        dir.is_dir().then_some(dir)
    }
    #[cfg(not(target_os = "android"))]
    {
        let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
        let dir = Path::new(&home).join("Music");
        dir.is_dir().then_some(dir)
    }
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
    /// The cover is this song's alone and doesn't stand for the album.
    pub own_art: bool,
    pub tags_loaded: bool,
    pub plays: Plays,
}

impl LibraryTrack {
    pub fn new(path: PathBuf) -> Self {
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
            own_art: false,
            tags_loaded: false,
            plays: Plays::default(),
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
    // `Added` was a column once, and may still be in someone's settings.
    #[default]
    #[serde(alias = "Added")]
    Title,
    Artist,
    Album,
    Duration,
    Plays,
    LastPlayed,
}

impl SongSort {
    /// Which way round it goes first: the most and the latest plays are what
    /// anyone would look for.
    pub fn starts_ascending(self) -> bool {
        !matches!(self, SongSort::Plays | SongSort::LastPlayed)
    }
}

/// Zero-allocation case-insensitive natural sort ("2 - Track" before "10 - Track").
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut ra, mut rb) = (a.as_bytes(), b.as_bytes());
    while let (Some(&ab), Some(&bb)) = (ra.first(), rb.first()) {
        if ab.is_ascii_digit() && bb.is_ascii_digit() {
            let na = ra
                .iter()
                .position(|b| !b.is_ascii_digit())
                .unwrap_or(ra.len());
            let nb = rb
                .iter()
                .position(|b| !b.is_ascii_digit())
                .unwrap_or(rb.len());
            let (da, db) = (&ra[..na], &rb[..nb]);
            let ta = &da[da.iter().position(|&b| b != b'0').unwrap_or(da.len())..];
            let tb = &db[db.iter().position(|&b| b != b'0').unwrap_or(db.len())..];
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
        } else if ab < 0x80 && bb < 0x80 {
            let ord = ab.to_ascii_lowercase().cmp(&bb.to_ascii_lowercase());
            if ord != Ordering::Equal {
                return ord;
            }
            ra = &ra[1..];
            rb = &rb[1..];
        } else {
            // Both are always at the start of a character here.
            let (sa, sb) = (&a[a.len() - ra.len()..], &b[b.len() - rb.len()..]);
            let (Some(ac), Some(bc)) = (sa.chars().next(), sb.chars().next()) else {
                break;
            };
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
    indices.sort_by(|&a, &b| compare_tracks(&tracks[a], &tracks[b], sort, ascending));
}

/// The order to show a playlist's rows in. `rows` are its songs as indices
/// into `tracks`; songs missing from the library go last.
pub fn sorted_rows(
    tracks: &[LibraryTrack],
    rows: &[Option<usize>],
    sort: SongSort,
    ascending: bool,
) -> Vec<usize> {
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|&a, &b| match (rows[a], rows[b]) {
        (Some(a), Some(b)) => compare_tracks(&tracks[a], &tracks[b], sort, ascending),
        (a, b) => b.is_some().cmp(&a.is_some()),
    });
    order
}

fn compare_tracks(a: &LibraryTrack, b: &LibraryTrack, sort: SongSort, ascending: bool) -> Ordering {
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
        SongSort::Plays => (a.plays.count, a.plays.last)
            .cmp(&(b.plays.count, b.plays.last))
            .then_with(|| natural_cmp(&b.title, &a.title)),
        SongSort::LastPlayed => {
            (a.plays.last.cmp(&b.plays.last)).then_with(|| natural_cmp(&b.title, &a.title))
        }
    };
    if ascending { ord } else { ord.reverse() }
}

fn year_contains(year: Option<u32>, token: &str) -> bool {
    let Some(mut n) = year else {
        return false;
    };
    let tb = token.as_bytes();
    if tb.is_empty() || tb.len() > 10 || !tb.iter().all(u8::is_ascii_digit) {
        return false;
    }
    let mut buf = [0u8; 10];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    buf[i..].windows(tb.len()).any(|w| w == tb)
}

/// Case-insensitive multi-word search across title, artist, album artist,
/// album, and year.
pub fn matches_query(track: &LibraryTrack, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    query.split_whitespace().all(|token| {
        contains_ignore_case(&track.title, token)
            || track
                .artist
                .as_deref()
                .is_some_and(|s| contains_ignore_case(s, token))
            || track
                .album_artist
                .as_deref()
                .is_some_and(|s| contains_ignore_case(s, token))
            || track
                .album
                .as_deref()
                .is_some_and(|s| contains_ignore_case(s, token))
            || year_contains(track.year, token)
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
    pub track_indices: Arc<[usize]>,
    pub total_duration: Duration,
    pub thumb: Option<Arc<Image>>,
}

#[derive(Clone)]
pub struct ArtistSummary {
    pub key: String,
    pub name: SharedString,
    pub album_count: usize,
    /// Indices into `LibraryTrack` slice, ordered chronologically by album & track.
    pub track_indices: Arc<[usize]>,
    pub total_duration: Duration,
    pub thumb: Option<Arc<Image>>,
}

/// Group library tracks into albums, sorted by album title (and filtered by `query`).
pub fn group_albums(tracks: &[LibraryTrack], query: &str) -> Vec<AlbumSummary> {
    struct Builder {
        key: AlbumKey,
        title: SharedString,
        artist: SharedString,
        year: Option<u32>,
        track_indices: Vec<usize>,
        total_duration: Duration,
        thumb: Option<Arc<Image>>,
    }

    let mut map: HashMap<AlbumKey, Builder> = HashMap::new();
    for (ix, track) in tracks.iter().enumerate() {
        if !matches_query(track, query) {
            continue;
        }
        let key = album_key_for(track);
        let entry = map.entry(key.clone()).or_insert_with(|| Builder {
            key,
            title: track.display_album().to_string().into(),
            artist: track.group_artist().to_string().into(),
            year: track.year,
            track_indices: Vec::new(),
            total_duration: Duration::ZERO,
            thumb: None,
        });
        entry.track_indices.push(ix);
        if let Some(d) = track.duration {
            entry.total_duration += d;
        }
        if entry.year.is_none() && track.year.is_some() {
            entry.year = track.year;
        }
        if entry.thumb.is_none() && !track.own_art {
            entry.thumb = track.thumb.clone();
        }
    }

    let mut albums: Vec<AlbumSummary> = map
        .into_values()
        .map(|mut b| {
            if b.thumb.is_none() {
                b.thumb = b
                    .track_indices
                    .iter()
                    .find_map(|&ix| tracks[ix].thumb.clone());
            }
            b.track_indices
                .sort_by(|&a, &b| album_track_cmp(&tracks[a], &tracks[b]));
            AlbumSummary {
                key: b.key,
                title: b.title,
                artist: b.artist,
                year: b.year,
                track_indices: Arc::from(b.track_indices),
                total_duration: b.total_duration,
                thumb: b.thumb,
            }
        })
        .collect();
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
        key: String,
        name: SharedString,
        track_indices: Vec<usize>,
        total_duration: Duration,
        thumb: Option<Arc<Image>>,
        albums: HashSet<String>,
    }

    let mut map: HashMap<String, Builder> = HashMap::new();
    for (ix, track) in tracks.iter().enumerate() {
        if !matches_query(track, query) {
            continue;
        }
        let key = artist_key_for(track);
        let entry = map.entry(key.clone()).or_insert_with(|| Builder {
            key,
            name: track.display_artist().to_string().into(),
            track_indices: Vec::new(),
            total_duration: Duration::ZERO,
            thumb: track.thumb.clone(),
            albums: HashSet::new(),
        });
        entry.track_indices.push(ix);
        entry.albums.insert(track.display_album().to_lowercase());
        if let Some(d) = track.duration {
            entry.total_duration += d;
        }
        if entry.thumb.is_none() && track.thumb.is_some() {
            entry.thumb = track.thumb.clone();
        }
    }

    let mut artists: Vec<ArtistSummary> = map
        .into_values()
        .map(|mut b| {
            b.track_indices.sort_by(|&ia, &ib| {
                let (ta, tb) = (&tracks[ia], &tracks[ib]);
                ta.year
                    .unwrap_or(u32::MAX)
                    .cmp(&tb.year.unwrap_or(u32::MAX))
                    .then_with(|| natural_cmp(ta.display_album(), tb.display_album()))
                    .then_with(|| album_track_cmp(ta, tb))
            });
            ArtistSummary {
                key: b.key,
                name: b.name,
                album_count: b.albums.len(),
                track_indices: Arc::from(b.track_indices),
                total_duration: b.total_duration,
                thumb: b.thumb,
            }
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

/// Collect up to 4 distinct album-art thumbnails from a playlist's tracks
/// for its 2x2 collage cover.
pub fn collect_playlist_grid_thumbs(
    track_paths: &[PathBuf],
    library_by_path: &HashMap<PathBuf, usize>,
    library_tracks: &[LibraryTrack],
) -> Vec<Arc<Image>> {
    let mut out: Vec<Arc<Image>> = Vec::with_capacity(4);
    let mut seen_keys: Vec<u64> = Vec::with_capacity(4);
    for path in track_paths {
        let Some(&ix) = library_by_path.get(path) else {
            continue;
        };
        let track = &library_tracks[ix];
        let Some(thumb) = &track.thumb else {
            continue;
        };
        let dup = match track.thumb_key {
            Some(k) => seen_keys.contains(&k),
            None => out.iter().any(|existing| Arc::ptr_eq(existing, thumb)),
        };
        if dup {
            continue;
        }
        if let Some(k) = track.thumb_key {
            seen_keys.push(k);
        }
        out.push(thumb.clone());
        if out.len() == 4 {
            break;
        }
    }
    out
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
        let mut t = LibraryTrack::new(PathBuf::from(path));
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
            sample_track(
                "c.flac",
                "Zeta",
                "Vesper",
                "Rubicon",
                Some(1),
                Some(3),
                Some(2023),
            ),
            sample_track(
                "a.flac",
                "Alpha",
                "Vesper",
                "Rubicon",
                Some(2),
                Some(1),
                Some(2023),
            ),
            sample_track(
                "b.flac",
                "Beta",
                "Vesper",
                "Rubicon",
                Some(1),
                Some(1),
                Some(2023),
            ),
        ];
        let albums = group_albums(&tracks, "");
        assert_eq!(albums.len(), 1);
        assert_eq!(albums[0].title.as_ref(), "Rubicon");
        // Disc 1 Track 1 -> Disc 1 Track 3 -> Disc 2 Track 1
        assert_eq!(&*albums[0].track_indices, &[2, 0, 1]);
        assert_eq!(albums[0].total_duration, Duration::from_secs(540));
    }

    #[test]
    fn multi_word_search_matches_across_fields() {
        let t = sample_track(
            "a.flac",
            "Coral Riff",
            "Rusty",
            "Fires of Rubicon",
            Some(1),
            Some(2),
            Some(2023),
        );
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
    fn playlist_cover_modes_and_grid_dedup_work() {
        let img1 = Arc::new(Image::from_bytes(gpui::ImageFormat::Png, vec![1]));
        let img2 = Arc::new(Image::from_bytes(gpui::ImageFormat::Png, vec![2]));
        let mut t1 = sample_track("a.flac", "One", "A", "Alb1", Some(1), Some(1), None);
        t1.thumb = Some(img1.clone());
        t1.thumb_key = Some(11);
        let mut t2 = sample_track("b.flac", "Two", "A", "Alb1", Some(1), Some(2), None);
        t2.thumb = Some(img1.clone());
        t2.thumb_key = Some(11);
        let mut t3 = sample_track("c.flac", "Three", "B", "Alb2", Some(1), Some(1), None);
        t3.thumb = Some(img2.clone());
        t3.thumb_key = Some(22);

        let tracks = vec![t1, t2, t3];
        let by_path: HashMap<PathBuf, usize> = tracks
            .iter()
            .enumerate()
            .map(|(i, t)| (t.path.clone(), i))
            .collect();
        let paths = vec![
            PathBuf::from("a.flac"),
            PathBuf::from("b.flac"),
            PathBuf::from("c.flac"),
        ];
        let grid = collect_playlist_grid_thumbs(&paths, &by_path, &tracks);
        assert_eq!(grid.len(), 2);
        assert!(Arc::ptr_eq(&grid[0], &img1));
        assert!(Arc::ptr_eq(&grid[1], &img2));

        let pl = UserPlaylist {
            name: "Vibes".into(),
            icon: PlaylistIcon::Flame,
            gradient: PlaylistGradient::Sunset,
            cover_mode: PlaylistCoverMode::Grid,
            image_crop: Some(CropSquare {
                x: 1,
                y: 2,
                side: 3,
            }),
            image_filter: ImageFilter::Nearest,
            tracks: paths,
            sort: Some(SongSort::Artist),
            sort_descending: true,
        };
        let json = serde_json::to_string(&pl).unwrap();
        let restored: UserPlaylist = serde_json::from_str(&json).unwrap();
        assert_eq!(restored, pl);
    }

    #[test]
    fn sorting_by_the_old_added_column_becomes_title() {
        let sort: SongSort = serde_json::from_str(r#""Added""#).unwrap();
        assert_eq!(sort, SongSort::Title);
    }

    #[test]
    fn a_playlist_by_last_played_goes_back_to_its_own_order() {
        let read = |json| serde_json::from_str::<UserPlaylist>(json).unwrap().sort;
        assert_eq!(read(r#"{"sort": "LastPlayed"}"#), None);
        assert_eq!(read(r#"{"sort": "Plays"}"#), Some(SongSort::Plays));
        assert_eq!(read(r#"{"sort": null}"#), None);
        assert_eq!(read("{}"), None);
    }

    #[test]
    fn playlist_rows_sort_with_repeats_and_missing_songs() {
        let mut tracks = Vec::new();
        for (ix, title) in ["Beta", "Alpha", "Gamma"].into_iter().enumerate() {
            let mut t = LibraryTrack::new(PathBuf::from(format!("{ix}.flac")));
            t.title = title.into();
            tracks.push(t);
        }
        // Gamma, a missing song, Alpha, Beta, Alpha again.
        let rows = [Some(2), None, Some(1), Some(0), Some(1)];
        let up = sorted_rows(&tracks, &rows, SongSort::Title, true);
        assert_eq!(up, [2, 4, 3, 0, 1]);
        let down = sorted_rows(&tracks, &rows, SongSort::Title, false);
        assert_eq!(down, [0, 3, 2, 4, 1]);
    }

    #[test]
    fn natural_sort_orders_track_numbers_and_case() {
        let mut names = vec![
            "10 - Ten.mp3",
            "2 - Two.mp3",
            "1 - One.mp3",
            "zebra.mp3",
            "Alpha.mp3",
        ];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            names,
            [
                "1 - One.mp3",
                "2 - Two.mp3",
                "10 - Ten.mp3",
                "Alpha.mp3",
                "zebra.mp3"
            ]
        );
    }

    #[test]
    fn playlists_with_a_removed_icon_get_the_default() {
        for old in [r#""ListMusic""#, r#""Sparkles""#] {
            let icon: PlaylistIcon = serde_json::from_str(old).unwrap();
            assert_eq!(icon, PlaylistIcon::default());
        }
        assert_eq!(PlaylistIcon::ALL[0], PlaylistIcon::default());
        let waves: PlaylistIcon = serde_json::from_str(r#""Waves""#).unwrap();
        assert_eq!(waves, PlaylistIcon::Bee);
    }
}
