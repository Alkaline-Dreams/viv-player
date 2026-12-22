//! Lyrics from LRCLIB (<https://lrclib.net>), a free database of them.
//!
//! What's used is kept in the app's own folder, never next to the music.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::Deserialize;

use super::{LoadedLyrics, Lyrics, parse};
use crate::{
    storage::app_data_dir,
    tags::metadata::{hash_bytes, read_tags_only},
    web,
};

/// Where found lyrics are said to be from.
pub const SOURCE: &str = "LRCLIB";

const HOST: &str = "lrclib.net";
/// Who is asking. LRCLIB requires a name, a version and a link.
const CLIENT: &str = concat!(
    "V.IV Player v",
    env!("CARGO_PKG_VERSION"),
    " (",
    env!("CARGO_PKG_REPOSITORY"),
    ")"
);

/// How far apart, in seconds, the lengths of the same recording can be. Also
/// what LRCLIB allows, plus rounding.
const LENGTH_TOLERANCE: f64 = 2.5;
/// How many matches to choose from.
const MAX_MATCHES: usize = 5;
/// Longest song LRCLIB takes, in seconds.
const LONGEST: f64 = 3600.;
/// How long to leave the server alone if it's busy and doesn't say.
const BACK_OFF: Duration = Duration::from_secs(60);
/// LRCLIB asks for this much between questions.
const PAUSE: Duration = Duration::from_millis(300);

/// Why there's no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The song has no title or artist to look for.
    Unnamed,
    Unreachable,
}

/// What a song is looked up by.
#[derive(Clone, Debug, PartialEq)]
struct Song {
    title: String,
    artist: String,
    album: Option<String>,
    secs: f64,
}

impl Song {
    /// Blocking: read from the file's tags.
    fn read(path: &Path) -> Option<Self> {
        let tags = read_tags_only(path);
        Some(Self {
            title: tags.title?,
            artist: tags.artist?,
            album: tags.album,
            secs: tags.duration?.as_secs_f64(),
        })
    }

    /// The name of its file, without a folder.
    fn file_name(&self) -> String {
        let album = self.album.as_deref().unwrap_or_default();
        let secs = self.secs.round();
        let id = format!("{}\n{}\n{album}\n{secs}", self.artist, self.title).to_lowercase();
        format!("{:016x}.lrc", hash_bytes(id.as_bytes()))
    }
}

/// One entry in the database.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Record {
    track_name: String,
    artist_name: String,
    album_name: String,
    duration: f64,
    instrumental: bool,
    plain_lyrics: Option<String>,
    synced_lyrics: Option<String>,
}

impl Record {
    /// Its lyrics, synced if possible, and their text.
    fn lyrics(&self) -> Option<(Lyrics, &str)> {
        if self.instrumental {
            return None;
        }
        [&self.synced_lyrics, &self.plain_lyrics]
            .into_iter()
            .flatten()
            .find_map(|text| Some((parse(text)?, text.as_str())))
    }

    fn is_of(&self, song: &Song) -> bool {
        let artist = (plain_name(&self.artist_name), plain_name(&song.artist));
        // One of them may list guests too.
        let same_artist = artist.0 == artist.1
            || (artist.0.len().min(artist.1.len()) > 2
                && (artist.0.contains(&artist.1) || artist.1.contains(&artist.0)));
        same_artist
            && plain_name(without_notes(&self.track_name).as_str())
                == plain_name(without_notes(&song.title).as_str())
            && (self.duration - song.secs).abs() <= LENGTH_TOLERANCE
    }
}

/// Lyrics to choose from.
pub struct Match {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub length: Duration,
    /// Seconds, compared to the song. Negative if shorter.
    pub longer_by: f64,
    /// It's as long as the song.
    pub fits: bool,
    pub lyrics: Lyrics,
    /// What [`Self::lyrics`] were read from.
    text: String,
}

/// Letters and digits only, in lowercase, to compare names by.
fn plain_name(name: &str) -> String {
    let lower = name.to_lowercase();
    let plain: String = lower.chars().filter(|c| c.is_alphanumeric()).collect();
    if plain.is_empty() { lower } else { plain }
}

/// A title without the notes some releases add to it, like "(feat. Someone)"
/// or " - 2011 Remaster". Those that name another recording, like "(Live)",
/// stay.
fn without_notes(title: &str) -> String {
    let is_note = |text: &str| {
        text.split(|c: char| !c.is_alphanumeric()).any(|word| {
            ["feat", "ft", "featuring", "remaster", "remastered"]
                .iter()
                .any(|note| word.eq_ignore_ascii_case(note))
        })
    };
    let mut out = title.to_string();
    let mut from = 0;
    while let Some(start) = out[from..].find(['(', '[']).map(|i| from + i) {
        let Some(end) = out[start..].find([')', ']']).map(|i| start + i + 1) else {
            break;
        };
        if is_note(&out[start..end]) {
            out.replace_range(start..end, "");
            from = start;
        } else {
            from = end;
        }
    }
    if let Some(dash) = out.rfind(" - ")
        && is_note(&out[dash..])
    {
        out.truncate(dash);
    }
    let out = out.trim();
    if out.is_empty() { title } else { out }.to_string()
}

/// Those with lyrics that fit `song` best, first: the same song before others,
/// then synced lyrics, then the closest length. Lyrics that many albums have are
/// in there once.
fn ranked(records: Vec<Record>, song: &Song) -> Vec<Record> {
    let mut ranked: Vec<_> = records
        .into_iter()
        .filter_map(|r| {
            let synced = r.lyrics()?.0.is_synced();
            let off = (r.duration - song.secs).abs();
            Some(((!r.is_of(song), !synced, off), r))
        })
        .collect();
    ranked.sort_by(
        |((other_a, plain_a, off_a), _), ((other_b, plain_b, off_b), _)| {
            (other_a, plain_a)
                .cmp(&(other_b, plain_b))
                .then(off_a.total_cmp(off_b))
        },
    );
    let mut seen = HashSet::new();
    ranked.retain(|(_, r)| {
        r.lyrics()
            .is_some_and(|(_, text)| seen.insert(hash_bytes(text.trim().as_bytes())))
    });
    ranked.into_iter().map(|(_, r)| r).collect()
}

/// When the server can be asked again.
struct Turn {
    /// It said to wait until then.
    quiet_until: Option<Instant>,
    /// When it last answered.
    last: Option<Instant>,
}

/// Blocking: ask the server for `path`. `None` if it has nothing there.
fn ask(path: &str) -> Result<Option<Vec<u8>>, Trouble> {
    // Held throughout, so there's one question at a time.
    static TURN: Mutex<Turn> = Mutex::new(Turn {
        quiet_until: None,
        last: None,
    });
    let mut turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    if turn.quiet_until.is_some_and(|until| Instant::now() < until) {
        return Err(Trouble::Unreachable);
    }
    if let Some(last) = turn.last {
        std::thread::sleep(PAUSE.saturating_sub(last.elapsed()));
    }
    let reply = web::get(HOST, path, CLIENT);
    turn.last = Some(Instant::now());
    let reply = reply.map_err(|_| Trouble::Unreachable)?;
    match reply.status {
        200 => Ok(Some(reply.body)),
        404 => Ok(None),
        429 | 503 => {
            let wait = reply.retry_after.unwrap_or(BACK_OFF);
            // Up to 30% more, so not everyone it sent away is back at once.
            let extra = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |now| now.subsec_micros() % 300);
            let wait = wait.saturating_add(wait / 1000 * extra);
            turn.quiet_until = Instant::now().checked_add(wait);
            Err(Trouble::Unreachable)
        }
        _ => Err(Trouble::Unreachable),
    }
}

/// Blocking: records by the song's exact names, and then by a search if `enough`
/// says those won't do, since albums and titles are often written differently.
fn fetch(song: &Song, enough: impl Fn(&[Record]) -> bool) -> Result<Vec<Record>, Trouble> {
    let mut exact = format!(
        "/api/get?track_name={}&artist_name={}&duration={:.0}",
        web::escape(&song.title),
        web::escape(&song.artist),
        song.secs,
    );
    if let Some(album) = &song.album {
        exact.push_str("&album_name=");
        exact.push_str(&web::escape(album));
    }
    let mut records: Vec<Record> = Vec::new();
    if let Some(body) = ask(&exact)? {
        records.push(serde_json::from_slice(&body).map_err(|_| Trouble::Unreachable)?);
    }
    if !enough(&records) {
        records.extend(search(&format!(
            "track_name={}&artist_name={}",
            web::escape(&without_notes(&song.title)),
            web::escape(&song.artist),
        ))?);
    }
    Ok(records)
}

fn search(query: &str) -> Result<Vec<Record>, Trouble> {
    match ask(&format!("/api/search?{query}"))? {
        Some(body) => serde_json::from_slice(&body).map_err(|_| Trouble::Unreachable),
        None => Ok(Vec::new()),
    }
}

/// Blocking: records for `song`, best first. No more than one if that surely is
/// the song and synced.
fn fetch_best(song: &Song) -> Result<Vec<Record>, Trouble> {
    let synced = |r: &Record| r.lyrics().is_some_and(|(lyrics, _)| lyrics.is_synced());
    let records = fetch(song, |found| {
        found.iter().any(|r| r.is_of(song) && synced(r))
    })?;
    Ok(ranked(records, song))
}

/// Blocking: the first few lyrics there are for the song at `path`, best first.
pub fn matches(path: &Path) -> Result<Vec<Match>, Trouble> {
    let song = Song::read(path).ok_or(Trouble::Unnamed)?;
    if !(1. ..=LONGEST).contains(&song.secs) {
        return Ok(Vec::new());
    }
    let found = ranked(fetch(&song, |_| false)?, &song);
    let mut choices = choices(found, &song)?;
    choices.truncate(MAX_MATCHES);
    Ok(choices)
}

/// Blocking: what to choose from, given what was `found` by the song's names.
fn choices(mut found: Vec<Record>, song: &Song) -> Result<Vec<Match>, Trouble> {
    if found.len() < MAX_MATCHES {
        // Look for the words anywhere.
        let words = format!("{} {}", without_notes(&song.title), song.artist);
        found.extend(search(&format!("q={}", web::escape(&words)))?);
        found = ranked(found, song);
    }
    Ok(found.iter().filter_map(|r| Match::of(r, song)).collect())
}

fn folder() -> Option<PathBuf> {
    Some(app_data_dir()?.join("lyrics"))
}

impl Match {
    fn of(record: &Record, song: &Song) -> Option<Self> {
        let (lyrics, text) = record.lyrics()?;
        let longer_by = record.duration - song.secs;
        Some(Self {
            title: record.track_name.clone(),
            artist: record.artist_name.clone(),
            album: record.album_name.clone(),
            length: Duration::try_from_secs_f64(record.duration).unwrap_or_default(),
            longer_by,
            fits: longer_by.abs() <= LENGTH_TOLERANCE,
            text: text.to_string(),
            lyrics,
        })
    }

    /// The lyrics, and the text to [`keep`] them as.
    pub fn take(self) -> (LoadedLyrics, String) {
        (loaded(self.lyrics), self.text)
    }
}

fn loaded(lyrics: Lyrics) -> LoadedLyrics {
    LoadedLyrics {
        lyrics,
        source: SOURCE.into(),
    }
}

/// Blocking: what was found for the song at `path` before.
pub fn saved(path: &Path) -> Option<LoadedLyrics> {
    let folder = folder().filter(|dir| dir.is_dir())?;
    let text = std::fs::read_to_string(folder.join(Song::read(path)?.file_name())).ok()?;
    parse(&text).map(loaded)
}

/// Blocking: show these lyrics for the song at `path` from now on.
pub fn keep(path: &Path, text: &str) -> std::io::Result<()> {
    match (folder(), Song::read(path)) {
        (Some(folder), Some(song)) => write(&folder, &song, text),
        _ => Ok(()),
    }
}

/// Blocking: forget what was kept for the song at `path`.
pub fn remove(path: &Path) -> std::io::Result<()> {
    let (Some(folder), Some(song)) = (folder(), Song::read(path)) else {
        return Ok(());
    };
    match std::fs::remove_file(folder.join(song.file_name())) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

fn write(folder: &Path, song: &Song, text: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let path = folder.join(song.file_name());
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, &path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
}

/// Which lyrics to use without asking.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Wanted {
    /// If there are none that surely are the song's, take the first there are.
    pub any: bool,
    /// Only synced ones, as the song has others already.
    pub synced: bool,
}

/// Blocking: the lyrics to use for the song at `path` without asking, unless
/// none were found since the app opened.
pub fn find(path: &Path, wanted: Wanted) -> Result<Option<Match>, Trouble> {
    static NOT_FOUND: Mutex<Option<HashSet<(String, Wanted)>>> = Mutex::new(None);
    let not_found = || NOT_FOUND.lock().unwrap_or_else(PoisonError::into_inner);

    let song = Song::read(path).ok_or(Trouble::Unnamed)?;
    let tried = (song.file_name(), wanted);
    if !(1. ..=LONGEST).contains(&song.secs)
        || not_found().as_ref().is_some_and(|set| set.contains(&tried))
    {
        return Ok(None);
    }
    let will_do = |found: &Match| !wanted.synced || found.lyrics.is_synced();
    let records = fetch_best(&song)?;
    let mut found = records
        .iter()
        .find(|r| r.is_of(&song))
        .and_then(|r| Match::of(r, &song))
        .filter(will_do);
    if found.is_none() && wanted.any {
        found = choices(records, &song)?.into_iter().find(will_do);
    }
    if found.is_none() {
        not_found().get_or_insert_default().insert(tried);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(title: &str, artist: &str, secs: f64) -> Song {
        Song {
            title: title.into(),
            artist: artist.into(),
            album: None,
            secs,
        }
    }

    fn record(title: &str, artist: &str, secs: f64, synced: bool) -> Record {
        Record {
            track_name: title.into(),
            artist_name: artist.into(),
            duration: secs,
            plain_lyrics: Some("Words".into()),
            synced_lyrics: synced.then(|| "[00:01.00]Words".into()),
            ..Default::default()
        }
    }

    #[test]
    fn drops_only_notes_about_the_same_recording() {
        assert_eq!(without_notes("Song (feat. Someone)"), "Song");
        assert_eq!(without_notes("Song [Live] (2011 Remaster)"), "Song [Live]");
        assert_eq!(without_notes("Song - Remastered 2009"), "Song");
        assert_eq!(without_notes("Song (Live)"), "Song (Live)");
        assert_eq!(without_notes("Song - Acoustic"), "Song - Acoustic");
        assert_eq!(without_notes("Left Behind"), "Left Behind");
        assert_eq!(without_notes("(ft. Me)"), "(ft. Me)");
        assert_eq!(without_notes("Broken (feat"), "Broken (feat");
    }

    #[test]
    fn matches_the_same_song_only() {
        let wanted = song("Don't Go (feat. B)", "Artist", 200.);
        assert!(record("Don’t go", "Artist feat. B", 201.6, true).is_of(&wanted));
        assert!(!record("Don't Go", "Artist", 204., true).is_of(&wanted));
        assert!(!record("Don't Go (Live)", "Artist", 200., true).is_of(&wanted));
        assert!(!record("Don't Go", "Somebody", 200., true).is_of(&wanted));
        // Names without any letters are compared as they are.
        assert!(!record("???", "Artist", 200., true).is_of(&song("!!!", "Artist", 200.)));
        assert!(record("夜", "歌手", 200., true).is_of(&song("夜", "歌手", 200.)));
    }

    #[test]
    fn ranks_the_same_song_then_synced_then_the_closest_length() {
        let wanted = song("A", "Artist", 200.);
        let with_text = |mut r: Record, text: &str| {
            match &mut r.synced_lyrics {
                Some(synced) => *synced = format!("[00:01.00]{text}"),
                None => r.plain_lyrics = Some(text.into()),
            }
            r
        };
        let order: Vec<_> = ranked(
            vec![
                with_text(record("B", "Artist", 200., true), "1"),
                with_text(record("A", "Artist", 200., false), "2"),
                with_text(record("A", "Artist", 202., true), "3"),
                with_text(record("A", "Artist", 201., true), "4"),
                // The same lyrics again.
                with_text(record("A", "Artist", 202.1, true), "4"),
            ],
            &wanted,
        )
        .iter()
        .map(|r| (r.track_name.clone(), r.duration))
        .collect();
        let expected = [("A", 201.), ("A", 202.), ("A", 200.), ("B", 200.)];
        assert_eq!(order, expected.map(|(name, secs)| (name.to_string(), secs)));

        let mut instrumental = record("A", "Artist", 200., true);
        instrumental.instrumental = true;
        assert!(ranked(vec![instrumental], &wanted).is_empty());
    }

    #[test]
    fn reads_a_reply() {
        let json = r#"{"id":1,"name":"A","trackName":"A","artistName":"Artist",
            "albumName":"X","duration":200.0,"instrumental":false,
            "plainLyrics":"Words","syncedLyrics":null}"#;
        let record: Record = serde_json::from_str(json).unwrap();
        let (lyrics, text) = record.lyrics().unwrap();
        assert!(!lyrics.is_synced());
        assert_eq!(text, "Words");
    }

    #[test]
    fn each_recording_has_its_own_file() {
        let name = |s: Song| s.file_name();
        assert_eq!(
            name(song("A", "Artist", 200.2)),
            name(song("a", "ARTIST", 200.))
        );
        assert_ne!(
            name(song("A", "Artist", 200.)),
            name(song("A", "Artist", 230.))
        );
        assert_ne!(name(song("A", "B", 200.)), name(song("B", "A", 200.)));
    }

    #[test]
    #[ignore = "asks the real server"]
    fn finds_a_well_known_song() {
        let wanted = song("Never Gonna Give You Up", "Rick Astley", 213.);
        let found = fetch_best(&wanted).unwrap();
        assert!(found[0].is_of(&wanted) && found[0].lyrics().unwrap().0.is_synced());
        let all = |song: &Song| choices(ranked(fetch(song, |_| false).unwrap(), song), song);
        let several = all(&wanted).unwrap();
        assert!(several.len() >= MAX_MATCHES);
        assert!(several[0].fits && several[0].lyrics.is_synced());
        let nonsense = song("Qzxv Wjkp Nothing", "Vvkq Xzjw", 213.);
        assert!(fetch_best(&nonsense).unwrap().is_empty());
        assert!(all(&nonsense).unwrap().is_empty());
    }
}
