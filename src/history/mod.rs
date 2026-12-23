//! What has been played, kept in `history.db` in the app-data folder.
//!
//! It's apart from the library and settings, so that nothing wrong with it can
//! harm those. The database is only open while something is read or written.

mod dates;
pub mod stats;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, bail};
use gpui::SharedString;
use rusqlite::{Connection, ErrorCode, OptionalExtension as _, params};

use crate::{library::LibraryTrack, storage::app_data_dir};

const FILE: &str = "history.db";
/// Raised when the tables change.
const VERSION: i64 = 1;
/// The most memory for parts of the file while it's open, in KiB.
const CACHE_KIB: i64 = 1024;
/// How far apart two lengths of the same song can be: converting a file
/// changes it a little.
const LENGTH_SLACK: Duration = Duration::from_secs(2);

/// Hearing this much of a song counts as a play, or half of it if that's less.
const COUNTS_AFTER: Duration = Duration::from_secs(4 * 60);

/// A song as its tags describe it, and where it is or was last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Song {
    pub path: PathBuf,
    pub title: SharedString,
    pub artist: Option<SharedString>,
    pub album_artist: Option<SharedString>,
    pub album: Option<SharedString>,
    pub length: Option<Duration>,
}

impl Song {
    pub fn of(track: &LibraryTrack) -> Self {
        Self {
            path: track.path.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album_artist: track.album_artist.clone(),
            album: track.album.clone(),
            length: track.duration,
        }
    }

    /// Whether `other`, found where this was, is still it: its tags may have
    /// been corrected, but not all of them and its length too.
    fn still_is(&self, other: &Self) -> bool {
        same_text(&self.title, &other.title) || self.about_as_long_as(other)
    }

    fn about_as_long_as(&self, other: &Self) -> bool {
        match (self.length, other.length) {
            (Some(a), Some(b)) => a.abs_diff(b) <= LENGTH_SLACK,
            _ => false,
        }
    }

    /// What it goes by when it isn't where it was. Without an artist, the title
    /// can be as little as "Track 1".
    fn name(&self) -> Option<Name> {
        let artist = self.artist.as_ref()?.to_lowercase();
        let album = self.album.as_ref().map(|a| a.to_lowercase());
        Some((self.title.to_lowercase(), artist, album))
    }
}

type Name = (String, String, Option<String>);

fn same_text(a: &str, b: &str) -> bool {
    a == b || a.to_lowercase() == b.to_lowercase()
}

/// One time a song was played.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Play {
    pub song: Song,
    /// In milliseconds since 1970. No two plays start at the same time, so this
    /// also tells them apart.
    pub started: i64,
    pub heard: Duration,
    /// Enough of it was heard: see [`counts`].
    pub counted: bool,
}

/// How often a song was played, and when last.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Plays {
    pub count: u32,
    /// In milliseconds since 1970; 0 is never.
    pub last: i64,
}

/// Whether hearing this much of a song is a play of it.
pub fn counts(heard: Duration, length: Option<Duration>) -> bool {
    let enough = length
        .filter(|length| !length.is_zero())
        .map_or(COUNTS_AFTER, |length| COUNTS_AFTER.min(length / 2));
    heard >= enough
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Save plays. One that was saved before gets the time heard since.
pub fn save(plays: &[Play]) -> Result<()> {
    match app_data_dir() {
        Some(dir) => save_in(&dir, plays),
        None => Ok(()),
    }
}

/// What's known about songs in the library.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub songs: Vec<(PathBuf, Plays)>,
    /// When the first play was.
    pub began: Option<i64>,
}

pub fn count_plays(library: &[Song]) -> Result<Counts> {
    match app_data_dir() {
        Some(dir) => count_plays_in(&dir, library),
        None => Ok(Counts::default()),
    }
}

/// How many plays are saved.
pub fn total() -> Result<usize> {
    let Some(dir) = app_data_dir() else {
        return Ok(0);
    };
    let count = read(&dir, |db| {
        let count = db.query_row("SELECT count(*) FROM plays WHERE counted", [], |r| r.get(0));
        Ok(count?)
    })?;
    Ok(count.unwrap_or(0_i64) as usize)
}

/// Delete all of it, with any damaged copies.
pub fn clear() -> Result<()> {
    match app_data_dir() {
        Some(dir) => clear_in(&dir),
        None => Ok(()),
    }
}

/// Whether a damaged file was set aside since the last call.
pub fn take_damaged() -> bool {
    DAMAGED.swap(false, Ordering::Relaxed)
}

static DAMAGED: AtomicBool = AtomicBool::new(false);

/// One thing at a time.
fn lock() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

fn open(dir: &Path) -> Result<Connection> {
    std::fs::create_dir_all(dir)?;
    let mut db = Connection::open(dir.join(FILE))?;
    // Another copy of the player may be saving.
    db.busy_timeout(Duration::from_secs(3))?;
    db.pragma_update(None, "cache_size", -CACHE_KIB)?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version > VERSION {
        bail!("a newer version of the player made it");
    }
    if version < VERSION {
        let tx = db.transaction()?;
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS songs (
                id INTEGER PRIMARY KEY,
                path TEXT NOT NULL,
                title TEXT NOT NULL COLLATE NOCASE,
                artist TEXT,
                album_artist TEXT,
                album TEXT,
                length_ms INTEGER
            );
            CREATE INDEX IF NOT EXISTS songs_by_path ON songs (path);
            CREATE INDEX IF NOT EXISTS songs_by_title ON songs (title);
            -- `utc_offset` is how many minutes the clock was ahead of UTC, for
            -- the day and hour it was where it was played.
            CREATE TABLE IF NOT EXISTS plays (
                started_ms INTEGER PRIMARY KEY,
                song INTEGER NOT NULL REFERENCES songs (id),
                utc_offset INTEGER NOT NULL,
                heard_ms INTEGER NOT NULL,
                counted INTEGER NOT NULL
            );",
        )?;
        tx.pragma_update(None, "user_version", VERSION)?;
        tx.commit()?;
    }
    Ok(db)
}

fn is_damaged(err: &anyhow::Error) -> bool {
    let code = err
        .downcast_ref::<rusqlite::Error>()
        .and_then(rusqlite::Error::sqlite_error_code);
    matches!(
        code,
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

/// Keep a damaged file under another name, out of the way of a new one.
fn set_aside(dir: &Path) -> Result<()> {
    let aside = dir.join(format!("history.damaged-{}.db", now_ms() / 1000));
    std::fs::rename(dir.join(FILE), aside)?;
    let _ = std::fs::remove_file(dir.join(format!("{FILE}-journal")));
    DAMAGED.store(true, Ordering::Relaxed);
    Ok(())
}

/// Read from the database, if there is one.
fn read<T>(dir: &Path, run: impl FnOnce(&Connection) -> Result<T>) -> Result<Option<T>> {
    let _lock = lock();
    if !dir.join(FILE).exists() {
        return Ok(None);
    }
    match open(dir).and_then(|db| run(&db)) {
        Ok(value) => Ok(Some(value)),
        Err(err) if is_damaged(&err) => {
            set_aside(dir)?;
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

fn save_in(dir: &Path, plays: &[Play]) -> Result<()> {
    let _lock = lock();
    let write = || -> Result<()> {
        let mut db = open(dir)?;
        let tx = db.transaction()?;
        for play in plays {
            write_play(&tx, play)?;
        }
        tx.commit()?;
        Ok(())
    };
    match write() {
        Err(err) if is_damaged(&err) => {
            set_aside(dir)?;
            write()
        }
        result => result,
    }
}

fn write_play(db: &Connection, play: &Play) -> Result<()> {
    let song = song_id(db, &play.song)?;
    db.prepare(
        "INSERT INTO plays (started_ms, song, utc_offset, heard_ms, counted)
        VALUES (
            ?1, ?2,
            (unixepoch(?1 / 1000, 'unixepoch', 'localtime') - ?1 / 1000) / 60,
            ?3, ?4
        )
        ON CONFLICT (started_ms) DO UPDATE SET
            heard_ms = max(heard_ms, excluded.heard_ms),
            counted = max(counted, excluded.counted)",
    )?
    .execute(params![
        play.started,
        song,
        play.heard.as_millis() as i64,
        play.counted
    ])?;
    Ok(())
}

const SONG_COLUMNS: &str = "id, path, title, artist, album_artist, album, length_ms";

/// A row of [`SONG_COLUMNS`].
fn song_from(row: &rusqlite::Row) -> rusqlite::Result<(i64, Song)> {
    let text = |ix| -> rusqlite::Result<Option<SharedString>> {
        Ok(row.get::<_, Option<String>>(ix)?.map(Into::into))
    };
    let song = Song {
        path: row.get::<_, String>(1)?.into(),
        title: row.get::<_, String>(2)?.into(),
        artist: text(3)?,
        album_artist: text(4)?,
        album: text(5)?,
        length: row
            .get::<_, Option<i64>>(6)?
            .map(|ms| Duration::from_millis(ms.max(0) as u64)),
    };
    Ok((row.get(0)?, song))
}

/// The song's id, after adding it or bringing what's known of it up to date.
fn song_id(db: &Connection, song: &Song) -> Result<i64> {
    let path = song.path.to_string_lossy();
    let here = db
        .prepare(&format!(
            "SELECT {SONG_COLUMNS} FROM songs WHERE path = ?1 ORDER BY id DESC LIMIT 1"
        ))?
        .query_row([&path], song_from)
        .optional()?
        .filter(|(_, known)| known.still_is(song));
    let known = match here {
        Some(known) => Some(known),
        None => moved_from(db, song)?,
    };
    let length = song.length.map(|d| d.as_millis() as i64);
    let (title, artist) = (song.title.as_ref(), song.artist.as_deref());
    let (album_artist, album) = (song.album_artist.as_deref(), song.album.as_deref());
    let Some((id, known)) = known else {
        db.prepare(
            "INSERT INTO songs (path, title, artist, album_artist, album, length_ms)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![path, title, artist, album_artist, album, length])?;
        return Ok(db.last_insert_rowid());
    };
    if known != *song {
        db.prepare(
            "UPDATE songs SET path = ?1, title = ?2, artist = ?3, album_artist = ?4,
            album = ?5, length_ms = ?6 WHERE id = ?7",
        )?
        .execute(params![
            path,
            title,
            artist,
            album_artist,
            album,
            length,
            id
        ])?;
    }
    Ok(id)
}

/// The song under another path: it was moved, or converted to another format.
fn moved_from(db: &Connection, song: &Song) -> Result<Option<(i64, Song)>> {
    let Some(name) = song.name() else {
        return Ok(None);
    };
    let mut statement = db.prepare(&format!(
        "SELECT {SONG_COLUMNS} FROM songs WHERE title = ?1 ORDER BY id DESC"
    ))?;
    let found = statement.query_map([song.title.as_ref()], song_from)?;
    for known in found {
        let known = known?;
        if known.1.about_as_long_as(song) && known.1.name().as_ref() == Some(&name) {
            return Ok(Some(known));
        }
    }
    Ok(None)
}

/// The plays of one song added up.
#[derive(Clone, Copy, Default)]
struct Tally {
    plays: Plays,
    heard: Duration,
}

const DAY: i64 = 24 * 60 * 60;
/// Before any play: the start of 1970, whatever the clock.
const EVER: i64 = -DAY;

/// Add up the plays since `from` by song. That and what `each` gets, the time
/// every one started, are in seconds since 1970 on the clock where it was
/// played. `each` also gets how long it was heard.
fn tally(
    db: &Connection,
    from: i64,
    mut each: impl FnMut(i64, Duration),
) -> Result<HashMap<i64, Tally>> {
    let mut songs: HashMap<i64, Tally> = HashMap::new();
    // Clocks are never a day apart, so the first part is quick and the second
    // is right.
    let mut statement = db.prepare(
        "SELECT started_ms, song, utc_offset, heard_ms, counted FROM plays
        WHERE started_ms >= ?1 AND started_ms / 1000 + utc_offset * 60 >= ?2",
    )?;
    let mut rows = statement.query([(from - DAY) * 1000, from])?;
    while let Some(row) = rows.next()? {
        let started: i64 = row.get(0)?;
        let offset: i64 = row.get(2)?;
        let heard = Duration::from_millis(row.get::<_, i64>(3)?.max(0) as u64);
        each(started.div_euclid(1000) + offset * 60, heard);
        let song = songs.entry(row.get(1)?).or_default();
        song.heard += heard;
        if row.get(4)? {
            song.plays.count += 1;
            song.plays.last = song.plays.last.max(started);
        }
    }
    Ok(songs)
}

/// The songs that `wanted` has, with their ids, oldest first.
fn songs(db: &Connection, wanted: &HashMap<i64, Tally>) -> Result<Vec<(i64, Song)>> {
    let mut statement = db.prepare(&format!("SELECT {SONG_COLUMNS} FROM songs ORDER BY id"))?;
    let mut rows = statement.query([])?;
    let mut found = Vec::with_capacity(wanted.len());
    while let Some(row) = rows.next()? {
        if wanted.contains_key(&row.get(0)?) {
            found.push(song_from(row)?);
        }
    }
    Ok(found)
}

/// Which of the songs in the history each one in the library is: the place in
/// `library`, then the one in `played`.
fn in_library(played: &[(i64, Song)], library: &[Song]) -> Vec<(usize, usize)> {
    let mut by_path = HashMap::new();
    let mut by_name: HashMap<Name, Vec<usize>> = HashMap::new();
    for (ix, (_, song)) in played.iter().enumerate() {
        by_path.insert(song.path.to_string_lossy(), ix);
        if let Some(name) = song.name() {
            by_name.entry(name).or_default().push(ix);
        }
    }
    let find = |song: &Song| {
        let here = by_path.get(&song.path.to_string_lossy()).copied();
        here.filter(|&ix| played[ix].1.still_is(song)).or_else(|| {
            let same_name = by_name.get(&song.name()?)?;
            let mut newest_first = same_name.iter().rev().copied();
            newest_first.find(|&ix| played[ix].1.about_as_long_as(song))
        })
    };
    let songs = library.iter().enumerate();
    songs
        .filter_map(|(ix, song)| Some((ix, find(song)?)))
        .collect()
}

fn count_plays_in(dir: &Path, library: &[Song]) -> Result<Counts> {
    let counts = read(dir, |db| {
        let tallies = tally(db, EVER, |_, _| {})?;
        let played = songs(db, &tallies)?;
        let songs = in_library(&played, library)
            .into_iter()
            .map(|(song, row)| (library[song].path.clone(), tallies[&played[row].0].plays))
            .filter(|(_, plays)| plays.count > 0)
            .collect();
        let began = db.query_row("SELECT min(started_ms) FROM plays", [], |r| r.get(0))?;
        Ok(Counts { songs, began })
    });
    Ok(counts?.unwrap_or_default())
}

fn clear_in(dir: &Path) -> Result<()> {
    let _lock = lock();
    let Ok(files) = std::fs::read_dir(dir) else {
        return Ok(());
    };
    for file in files.flatten() {
        let name = file.file_name();
        let name = name.to_string_lossy();
        let ours = name == FILE
            || name == format!("{FILE}-journal").as_str()
            || (name.starts_with("history.damaged-") && name.ends_with(".db"));
        if ours {
            std::fs::remove_file(file.path())
                .with_context(|| format!("{name} couldn't be deleted"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for one test, removed afterwards.
    pub(super) struct Dir(pub(super) PathBuf);

    impl Dir {
        pub(super) fn new(test: &str) -> Self {
            let name = format!("viv-history-{test}-{}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(super) fn song(path: &str, title: &str, secs: u64) -> Song {
        Song {
            path: path.into(),
            title: title.to_string().into(),
            artist: Some("Red Vox".into()),
            album_artist: None,
            album: Some("Kerosene".into()),
            length: Some(Duration::from_secs(secs)),
        }
    }

    pub(super) fn play(song: &Song, started: i64, secs: u64) -> Play {
        let heard = Duration::from_secs(secs);
        Play {
            song: song.clone(),
            started,
            heard,
            counted: counts(heard, song.length),
        }
    }

    fn plays_of(dir: &Dir, song: &Song) -> Option<Plays> {
        let counts = count_plays_in(&dir.0, std::slice::from_ref(song)).unwrap();
        counts.songs.first().map(|(_, plays)| *plays)
    }

    #[test]
    fn half_a_song_or_four_minutes_counts() {
        let secs = Duration::from_secs;
        assert!(!counts(secs(89), Some(secs(180))));
        assert!(counts(secs(90), Some(secs(180))));
        assert!(!counts(secs(239), Some(secs(1200))));
        assert!(counts(secs(240), Some(secs(1200))));
        // Without a length, half of it isn't known.
        for length in [None, Some(Duration::ZERO)] {
            assert!(!counts(secs(200), length));
            assert!(counts(secs(240), length));
        }
    }

    #[test]
    fn saving_a_play_again_only_adds_to_it() {
        let (dir, song) = (Dir::new("again"), song("a.flac", "Ghost Page", 200));
        save_in(&dir.0, &[play(&song, 1000, 100)]).unwrap();
        save_in(&dir.0, &[play(&song, 1000, 200), play(&song, 5000, 20)]).unwrap();
        // One that's late doesn't undo that.
        save_in(&dir.0, &[play(&song, 1000, 100)]).unwrap();
        let counts = count_plays_in(&dir.0, std::slice::from_ref(&song)).unwrap();
        assert_eq!(counts.began, Some(1000));
        let once = Plays {
            count: 1,
            last: 1000,
        };
        assert_eq!(counts.songs, [(song.path.clone(), once)]);
        let heard = read(&dir.0, |db| tally(db, EVER, |_, _| {}))
            .unwrap()
            .unwrap();
        assert_eq!(heard[&1].heard, Duration::from_secs(220));
    }

    #[test]
    fn a_song_keeps_its_plays_when_its_file_changes() {
        let dir = Dir::new("moved");
        let flac = song("a.flac", "Ghost Page", 200);
        save_in(&dir.0, &[play(&flac, 1000, 200)]).unwrap();

        // Converted: another name, a slightly different length.
        let opus = song("music/a.opus", "ghost page", 201);
        assert_eq!(plays_of(&dir, &opus).unwrap().count, 1);
        save_in(&dir.0, &[play(&opus, 2000, 200)]).unwrap();
        assert_eq!(plays_of(&dir, &opus).unwrap().count, 2);

        // Its tags were corrected.
        let renamed = song("music/a.opus", "Ghost Page (Live)", 201);
        assert_eq!(plays_of(&dir, &renamed).unwrap().count, 2);
        save_in(&dir.0, &[play(&renamed, 3000, 200)]).unwrap();
        assert_eq!(plays_of(&dir, &renamed).unwrap().count, 3);

        // Another song in the same place, and one that only shares the title.
        let other = song("music/a.opus", "Stranded", 90);
        assert_eq!(plays_of(&dir, &other), None);
        save_in(&dir.0, &[play(&other, 4000, 90)]).unwrap();
        assert_eq!(plays_of(&dir, &other).unwrap().count, 1);
        assert_eq!(plays_of(&dir, &song("b.flac", "Stranded", 300)), None);
    }

    #[test]
    fn songs_without_an_artist_go_by_their_path_only() {
        let dir = Dir::new("untagged");
        let untagged = |path| Song {
            artist: None,
            album: None,
            ..song(path, "Track 1", 200)
        };
        save_in(&dir.0, &[play(&untagged("a/1.mp3"), 1000, 200)]).unwrap();
        assert_eq!(plays_of(&dir, &untagged("a/1.mp3")).unwrap().count, 1);
        assert_eq!(plays_of(&dir, &untagged("b/1.mp3")), None);
    }

    #[test]
    fn a_damaged_file_is_kept_and_a_new_one_started() {
        let (dir, song) = (Dir::new("damaged"), song("a.flac", "Ghost Page", 200));
        let junk = "not a database, but long enough to look at ".repeat(40);
        std::fs::write(dir.0.join(FILE), &junk).unwrap();
        save_in(&dir.0, &[play(&song, 1000, 200)]).unwrap();
        assert_eq!(plays_of(&dir, &song).unwrap().count, 1);
        let files = || std::fs::read_dir(&dir.0).unwrap().flatten();
        let aside = files()
            .find(|f| f.file_name().to_string_lossy().contains("damaged"))
            .unwrap();
        assert_eq!(std::fs::read_to_string(aside.path()).unwrap(), junk);

        std::fs::write(dir.0.join("library.json"), "{}").unwrap();
        clear_in(&dir.0).unwrap();
        let left: Vec<_> = files().map(|f| f.file_name()).collect();
        assert_eq!(left, ["library.json"]);
    }

    #[test]
    fn a_newer_file_is_left_alone() {
        let (dir, song) = (Dir::new("newer"), song("a.flac", "Ghost Page", 200));
        save_in(&dir.0, &[play(&song, 1000, 200)]).unwrap();
        let db = Connection::open(dir.0.join(FILE)).unwrap();
        db.pragma_update(None, "user_version", VERSION + 1).unwrap();
        drop(db);
        let before = std::fs::read(dir.0.join(FILE)).unwrap();
        assert!(save_in(&dir.0, &[play(&song, 2000, 200)]).is_err());
        assert!(count_plays_in(&dir.0, &[song]).is_err());
        assert_eq!(std::fs::read(dir.0.join(FILE)).unwrap(), before);
    }

    #[test]
    fn nothing_is_made_just_by_looking() {
        let dir = Dir::new("looking");
        assert_eq!(count_plays_in(&dir.0, &[]).unwrap(), Counts::default());
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
    }
}
