//! Times the player on a made-up library of 20,000 songs. Left out of normal
//! test runs, because it writes thousands of files and is only worth timing in
//! the build that package.ps1 makes:
//!
//! ```powershell
//! cargo test --profile dist big_library -- --ignored --nocapture
//! ```
//!
//! To open the player itself with the same library, set `VIV_LIBRARY_OUT` to a
//! folder before running that, then start the player with `APPDATA` set to it.

use std::{
    collections::HashMap,
    hint::black_box,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::{
    app::{scan::find_songs, session::SavedQueue},
    audio::loudness::Loudness,
    library::{self, CachedTags, LibraryStore, LibraryTrack, SongSort},
    storage::{Health, JsonFile, LIBRARY, QUEUE},
};

/// About the size of a small library, to compare with.
const SMALL: usize = 267;
const BIG: usize = 20_000;
const SONGS_PER_ALBUM: usize = 12;
const ALBUMS_PER_ARTIST: usize = 4;
/// On a drive that isn't there, so the player takes its songs from the cache.
const AWAY: &str = r"Q:\Music\Big Library";

const WORDS: [&str; 24] = [
    "Paper",
    "Lantern",
    "Midnight",
    "Static",
    "Harbor",
    "Glass",
    "Orange",
    "Signal",
    "Winter",
    "Hollow",
    "Velvet",
    "Engine",
    "Distant",
    "Summer",
    "Broken",
    "Mirror",
    "Silver",
    "Garden",
    "Electric",
    "Ghost",
    "River",
    "Señorita",
    "Concrete",
    "Parade",
];

/// `count` words that are always the same for the same `seed`.
fn words(seed: usize, count: usize) -> String {
    let mut state = seed as u64 + 1;
    let mut picked = Vec::new();
    for _ in 0..count {
        // SplitMix64.
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        picked.push(WORDS[((z ^ (z >> 31)) % WORDS.len() as u64) as usize]);
    }
    picked.join(" ")
}

/// A library with everything known about each song, as after a full scan.
fn made_up(songs: usize, root: &Path) -> LibraryStore {
    let mut store = LibraryStore {
        folders: vec![root.to_path_buf()],
        ..Default::default()
    };
    for song in 0..songs {
        let album = song / SONGS_PER_ALBUM;
        let artist = album / ALBUMS_PER_ARTIST;
        let number = song % SONGS_PER_ALBUM + 1;
        let title = words(song, 3);
        let artist_name = format!("The {} {artist}", words(artist + 1_000_000, 2));
        let album_name = format!("{} {album}", words(album + 2_000_000, 2));
        let path = root
            .join(&artist_name)
            .join(&album_name)
            .join(format!("{number:02} - {title}.flac"));
        let stamp = (1_700_000_000 + song as u64, 25_000_000 + song as u64);
        let tags = CachedTags {
            mtime_secs: stamp.0,
            file_size: stamp.1,
            title: Some(title),
            artist: Some(artist_name.clone()),
            album_artist: Some(artist_name),
            album: Some(album_name),
            track_number: Some(number as u32),
            disc_number: Some(1),
            year: Some(1970 + (album % 56) as u32),
            duration_ms: Some(120_000 + (song as u64 * 7_919) % 240_000),
            thumb_key: Some((album as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)),
            no_art: false,
        };
        let loudness = Loudness {
            stamp,
            lufs_x100: Some(-900 - (song % 700) as i32),
            peak_db_x100: -((song % 100) as i32),
        };
        if song % 20 == 0 {
            store.favorites.insert(path.clone());
        }
        store.loudness.insert(path.clone(), loudness);
        store.tag_cache.insert(path, tags);
    }
    store
}

/// What `set_library_songs` makes of a saved library.
fn tracks_of(store: &LibraryStore) -> (Vec<LibraryTrack>, HashMap<PathBuf, usize>) {
    let mut tracks = Vec::new();
    let mut by_path = HashMap::new();
    for (ix, (path, cached)) in store.tag_cache.iter().enumerate() {
        let mut track = LibraryTrack::new(path.clone());
        track.apply_tags(cached.to_basic());
        track.thumb_key = cached.thumb_key;
        track.own_art = store.own_art.contains(path);
        tracks.push(track);
        by_path.insert(path.clone(), ix);
    }
    (tracks, by_path)
}

/// What `ensure_songs_cache` does after every letter typed into the search.
fn search(tracks: &[LibraryTrack], query: &str, sort: SongSort) -> Vec<usize> {
    let mut found: Vec<usize> = (0..tracks.len())
        .filter(|&ix| library::matches_query(&tracks[ix], query))
        .collect();
    library::sort_track_indices(tracks, &mut found, sort, true);
    found
}

/// Run `work` a few times and print the middle and the slowest time.
fn time<T>(what: &str, runs: usize, mut work: impl FnMut() -> T) -> T {
    let mut times: Vec<Duration> = Vec::new();
    let mut last = None;
    for _ in 0..runs {
        let start = Instant::now();
        let result = black_box(work());
        times.push(start.elapsed());
        last = Some(result);
    }
    times.sort();
    let ms = |time: Duration| time.as_secs_f64() * 1000.;
    let (middle, slowest) = (ms(times[runs / 2]), ms(times[runs - 1]));
    println!("  {what:<44} {middle:>9.2} ms   slowest {slowest:>9.2} ms");
    last.unwrap()
}

/// A folder that is removed afterwards.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("viv-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn measure(songs: usize) {
    println!("\n{songs} songs");
    let dir = Dir::new(&format!("big-{songs}"));
    let store = made_up(songs, Path::new(AWAY));
    assert_eq!(store.tag_cache.len(), songs);

    println!(" Saving and loading");
    time("copy for saving (on the UI thread)", 15, || store.clone());
    time("turn into JSON", 15, || serde_json::to_vec(&store).unwrap());
    time("save library.json and its backup", 15, || {
        LIBRARY
            .save_to(&dir.0, &store, JsonFile::next_turn())
            .unwrap();
    });
    let size = std::fs::metadata(dir.0.join("library.json")).unwrap().len();
    println!("  library.json is {:.2} MB", size as f64 / 1e6);
    let loaded = time("load library.json", 15, || {
        LIBRARY.load_from::<LibraryStore>(Some(&dir.0), true)
    });
    assert_eq!(loaded.health, Health::Good);
    assert!(loaded.value == store);

    println!(" Showing (on the UI thread)");
    let (tracks, by_path) = time("build the song list", 15, || tracks_of(&store));
    assert_eq!(by_path.len(), songs);
    for (what, sort) in [
        ("sort by title", SongSort::Title),
        ("sort by artist", SongSort::Artist),
        ("sort by album", SongSort::Album),
        ("sort by length", SongSort::Duration),
    ] {
        let all = time(what, 15, || search(&tracks, "", sort));
        assert_eq!(all.len(), songs);
    }
    for query in ["l", "lantern", "ghost river 1999", "nothing at all"] {
        let what = format!("search for \"{query}\"");
        let found = time(&what, 15, || search(&tracks, query, SongSort::Title));
        println!("    {} found", found.len());
    }
    let albums = time("group into albums", 15, || {
        library::group_albums(&tracks, "")
    });
    assert_eq!(albums.len(), songs.div_ceil(SONGS_PER_ALBUM));
    time("group into artists", 15, || {
        library::group_artists(&tracks, "")
    });

    println!(" Looking for changes on a local drive (in the background)");
    let files = Dir::new(&format!("files-{songs}"));
    let mut on_disk = made_up(songs, &files.0);
    for (path, tags) in &mut on_disk.tag_cache {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "").unwrap();
        (tags.mtime_secs, tags.file_size) = library::file_stamp(path).unwrap();
    }
    let saved_stamps: std::collections::HashMap<PathBuf, (u64, u64)> = on_disk
        .tag_cache
        .iter()
        .map(|(p, c)| (p.clone(), (c.mtime_secs, c.file_size)))
        .collect();
    let found = time("list every file and check its date", 5, || {
        find_songs(&on_disk.folders, &[], &saved_stamps)
    });
    assert_eq!((found.paths.len(), found.changed.len()), (songs, 0));
}

#[test]
#[ignore = "slow, and only useful in an optimized build"]
fn big_library_timings() {
    if cfg!(debug_assertions) {
        println!("This is a debug build: expect times many times longer than in the real player.");
    }
    measure(SMALL);
    measure(BIG);
    if let Some(out) = std::env::var_os("VIV_LIBRARY_OUT") {
        let dir = Path::new(&out).join("V.IV Player");
        let store = made_up(BIG, Path::new(AWAY));
        LIBRARY
            .save_to(&dir, &store, JsonFile::next_turn())
            .unwrap();
        // All of it lined up, as after pressing Play on the song list.
        let queue = SavedQueue {
            songs: store.tag_cache.keys().cloned().collect(),
            ..Default::default()
        };
        QUEUE.save_to(&dir, &queue, JsonFile::next_turn()).unwrap();
        println!("\nWrote the library to {}", dir.display());
    }
}
