//! Playlists as M3U files, to bring them over from other players and back.

use std::{
    collections::{HashMap, HashSet},
    fmt::Write as _,
    path::{Component, Path, PathBuf, Prefix},
    time::Duration,
};

use crate::{files::is_audio_file, lyrics::decode_text};

/// What an M3U file says.
#[derive(Debug, Default, PartialEq)]
pub struct List {
    pub name: Option<String>,
    pub songs: Vec<Entry>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Entry {
    /// A path, from the file's folder if it isn't a full one, or an address.
    place: String,
    /// Usually "Artist - Title". Empty if the file doesn't say.
    name: String,
}

/// A song of the library, or of a playlist to write.
pub struct Song {
    pub path: PathBuf,
    pub artist: Option<String>,
    pub title: String,
    pub length: Option<Duration>,
}

impl Song {
    fn name(&self) -> String {
        match &self.artist {
            Some(artist) => format!("{artist} - {}", self.title),
            None => self.title.clone(),
        }
    }
}

/// The text of an M3U file. Older ones are in the code page of the computer
/// they're from, most likely the same as this one's.
pub fn decode(bytes: &[u8]) -> String {
    let marked = matches!(bytes, [0xFF, 0xFE, ..] | [0xFE, 0xFF, ..]);
    if !marked
        && std::str::from_utf8(bytes).is_err()
        && let Some(text) = from_code_page(bytes)
    {
        return text;
    }
    decode_text(bytes)
}

#[cfg(windows)]
fn from_code_page(bytes: &[u8]) -> Option<String> {
    use windows::Win32::Globalization::{
        CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar,
    };
    // No code page has characters that take more units than bytes.
    let mut units = vec![0; bytes.len()];
    // SAFETY: both slices are passed with their lengths.
    let len = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0),
            bytes,
            Some(&mut units),
        )
    };
    (len > 0).then(|| String::from_utf16_lossy(&units[..len as usize]))
}

#[cfg(not(windows))]
fn from_code_page(_bytes: &[u8]) -> Option<String> {
    None
}

pub fn parse(text: &str) -> List {
    let mut list = List::default();
    let mut name = String::new();
    for line in text.lines().map(str::trim) {
        if let Some(info) = line.strip_prefix("#EXTINF:") {
            // The length comes first.
            name = info
                .split_once(',')
                .map_or_else(String::new, |(_, name)| name.trim().to_string());
        } else if let Some(title) = line.strip_prefix("#PLAYLIST:") {
            let title = title.trim();
            list.name = (!title.is_empty()).then(|| title.to_string());
        } else if !line.is_empty() && !line.starts_with('#') {
            list.songs.push(Entry {
                place: line.to_string(),
                name: std::mem::take(&mut name),
            });
        }
    }
    list
}

/// An M3U file to be saved in `folder`. Songs in there get a path from it, so
/// that they can be moved together.
pub fn write(name: &str, songs: &[Song], folder: &Path) -> String {
    let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut text = format!("#EXTM3U\n#PLAYLIST:{}\n", one_line(name));
    for song in songs {
        let length = song.length.map_or(-1, |l| l.as_secs_f64().round() as i64);
        let place = match song.path.strip_prefix(folder) {
            Ok(rest) => {
                // Forward slashes work everywhere.
                let rest = rest.display().to_string().replace('\\', "/");
                // It would be a comment, or lose its first space.
                if rest.starts_with(|c: char| c == '#' || c.is_whitespace()) {
                    format!("./{rest}")
                } else {
                    rest
                }
            }
            Err(_) => song.path.display().to_string(),
        };
        let _ = writeln!(text, "#EXTINF:{length},{}\n{place}", one_line(&song.name()));
    }
    text
}

/// The songs of the library, to find those of a list among.
pub struct Library {
    by_path: HashMap<String, usize>,
    by_stem: HashMap<String, Vec<usize>>,
    songs: Vec<Song>,
    /// Computers that the library has folders on, in lowercase.
    servers: HashSet<String>,
}

impl Library {
    pub fn new(songs: Vec<Song>, folders: &[PathBuf]) -> Self {
        let mut by_path = HashMap::with_capacity(songs.len());
        let mut by_stem: HashMap<_, Vec<_>> = HashMap::new();
        for (ix, song) in songs.iter().enumerate() {
            by_path.insert(key(&song.path), ix);
            by_stem.entry(stem(&song.path)).or_default().push(ix);
        }
        Self {
            by_path,
            by_stem,
            songs,
            servers: folders.iter().filter_map(|f| server(f)).collect(),
        }
    }

    /// Blocking: the file of a song from a list in `folder`. If it isn't where
    /// the list says, the library may have it somewhere else.
    pub fn find(&self, entry: &Entry, folder: &Path) -> Option<PathBuf> {
        let places = places(&entry.place, folder);
        let known = places.iter().find_map(|p| self.by_path.get(&key(p)));
        if let Some(&ix) = known {
            return Some(self.songs[ix].path.clone());
        }
        let there = |p: &&PathBuf| is_audio_file(p) && self.may_open(p, folder) && p.is_file();
        if let Some(path) = places.iter().find(there) {
            return Some(path.clone());
        }
        places.iter().find_map(|p| self.moved(p, &entry.name))
    }

    /// Looking for a file on another computer signs in to it. A list from
    /// somewhere else shouldn't be able to choose which one.
    fn may_open(&self, path: &Path, folder: &Path) -> bool {
        match path.components().next() {
            Some(Component::Prefix(prefix)) => match prefix.kind() {
                Prefix::Disk(_) => true,
                Prefix::UNC(..) => server(path)
                    .is_some_and(|s| self.servers.contains(&s) || server(folder) == Some(s)),
                _ => false,
            },
            _ => true,
        }
    }

    /// The song that used to be at `path`, maybe on another computer or in
    /// another format. Many albums have an "01 Intro", so the file's name alone
    /// isn't enough.
    fn moved(&self, path: &Path, name: &str) -> Option<PathBuf> {
        let name = name.to_lowercase();
        let folders = |path: &Path| -> Vec<String> {
            let parts = path.parent().into_iter().flat_map(Path::components);
            parts
                .filter(|c| matches!(c, Component::Normal(_)))
                .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
                .collect()
        };
        let wanted = folders(path);
        let mut best: Option<((bool, usize, bool), &Song)> = None;
        let mut tied = false;
        for &ix in self.by_stem.get(&stem(path))? {
            let song = &self.songs[ix];
            let same_folders = folders(&song.path)
                .iter()
                .rev()
                .zip(wanted.iter().rev())
                .take_while(|(a, b)| a == b)
                .count();
            let same_name = song.name().to_lowercase() == name;
            let has_title = !song.title.is_empty() && name.contains(&song.title.to_lowercase());
            if !(same_name || same_folders >= 2 || (same_folders == 1 && has_title)) {
                continue;
            }
            let same_format = song.path.extension() == path.extension();
            let score = (same_name, same_folders, same_format);
            match &best {
                Some((top, _)) if score < *top => {}
                Some((top, other)) if score == *top => {
                    // Two copies of a song are as good as each other.
                    tied |= other.name() != song.name();
                }
                _ => {
                    best = Some((score, song));
                    tied = false;
                }
            }
        }
        best.filter(|_| !tied).map(|(_, song)| song.path.clone())
    }
}

/// Windows doesn't care about case, nor which way slashes lean.
fn key(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// The computer that a network path is on.
fn server(path: &Path) -> Option<String> {
    let Component::Prefix(prefix) = path.components().next()? else {
        return None;
    };
    match prefix.kind() {
        Prefix::UNC(server, _) | Prefix::VerbatimUNC(server, _) => {
            Some(server.to_string_lossy().to_lowercase())
        }
        _ => None,
    }
}

/// The full paths that `place` in a list in `folder` can mean. None for
/// addresses on the internet.
fn places(place: &str, folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    if let Some(rest) = place.strip_prefix("file://") {
        let rest = percent_decoded(rest);
        let rest = rest.strip_prefix("localhost/").unwrap_or(&rest);
        found.push(match rest.strip_prefix('/') {
            // file:///C:/Music
            Some(path) if path.as_bytes().get(1) == Some(&b':') => path.to_string(),
            Some(_) => rest.to_string(),
            None if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
            // file://server/Music
            None => format!("//{rest}"),
        });
    } else if !place.contains("://") {
        found.push(place.to_string());
        // Some players write these as they would be in an address.
        let decoded = percent_decoded(place);
        if decoded != place {
            found.push(decoded);
        }
    }
    found
        .into_iter()
        .filter_map(|p| std::path::absolute(folder.join(p)).ok())
        .collect()
}

/// `text` with every %20 and the like replaced by what it stands for.
fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut ix = 0;
    while ix < bytes.len() {
        let digit = |at: usize| bytes.get(at).and_then(|&b| (b as char).to_digit(16));
        if bytes[ix] == b'%'
            && let (Some(high), Some(low)) = (digit(ix + 1), digit(ix + 2))
        {
            out.push((high * 16 + low) as u8);
            ix += 3;
        } else {
            out.push(bytes[ix]);
            ix += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn song(path: &str, artist: &str, title: &str) -> Song {
        Song {
            path: path.into(),
            artist: Some(artist.into()),
            title: title.into(),
            length: Some(Duration::from_millis(61_600)),
        }
    }

    fn entry(place: &str, name: &str) -> Entry {
        Entry {
            place: place.into(),
            name: name.into(),
        }
    }

    #[test]
    fn reads_names_and_skips_comments() {
        let list = parse(
            "#EXTM3U\r\n#PLAYLIST: Road trip \r\n#EXTINF:61,A - B, C\r\nx\\1.mp3\r\n\r\n#EXTALB:Z\r\n2.mp3\r\n",
        );
        assert_eq!(list.name.as_deref(), Some("Road trip"));
        assert_eq!(
            list.songs,
            [entry("x\\1.mp3", "A - B, C"), entry("2.mp3", "")]
        );
        assert_eq!(parse(""), List::default());
    }

    #[test]
    fn reads_older_files() {
        // "Café" as Windows used to write it, which isn't UTF-8.
        assert!(decode(b"Caf\xE9.mp3").starts_with("Caf"));
        assert!(decode(b"Caf\xE9.mp3").ends_with(".mp3"));
        assert_eq!(decode("\u{feff}Café".as_bytes()), "Café");
        assert_eq!(decode("Café".as_bytes()), "Café");
    }

    #[test]
    fn comes_back_the_way_it_was_written() {
        let folder = Path::new(r"D:\Music");
        let songs = [
            song(r"D:\Music\Al\01 One.flac", "Al", "One"),
            song(r"D:\Music\#1 Hit.mp3", "Al", "Two\nlines"),
            song(r"E:\Other\100%25.mp3", "Bo", "Three"),
        ];
        let text = write("My\nlist", &songs, folder);
        assert_eq!(
            text,
            "#EXTM3U\n#PLAYLIST:My list\n\
             #EXTINF:62,Al - One\nAl/01 One.flac\n\
             #EXTINF:62,Al - Two lines\n./#1 Hit.mp3\n\
             #EXTINF:62,Bo - Three\nE:\\Other\\100%25.mp3\n"
        );
        let list = parse(&text);
        assert_eq!(list.name.as_deref(), Some("My list"));
        let paths: Vec<_> = songs.iter().map(|s| s.path.clone()).collect();
        let library = Library::new(songs.into(), &[]);
        let found: Vec<_> = list
            .songs
            .iter()
            .filter_map(|e| library.find(e, folder))
            .collect();
        assert_eq!(found, paths);
    }

    #[test]
    fn understands_the_ways_to_write_a_path() {
        let folder = Path::new(r"D:\Lists");
        let first = |place| places(place, folder).into_iter().next();
        let path = |p: &str| Some(PathBuf::from(p));
        assert_eq!(first(r"..\Music/a.mp3"), path(r"D:\Music\a.mp3"));
        assert_eq!(first(r"\Music\a.mp3"), path(r"D:\Music\a.mp3"));
        assert_eq!(
            first("file:///C:/My%20Music/a.mp3"),
            path(r"C:\My Music\a.mp3")
        );
        assert_eq!(first("file://nas/Music/a.mp3"), path(r"\\nas\Music\a.mp3"));
        assert_eq!(first("https://example.com/a.mp3"), None);
        // As it is first, in case that's its real name.
        assert_eq!(
            places("a%20b.mp3", folder),
            [
                PathBuf::from(r"D:\Lists\a%20b.mp3"),
                PathBuf::from(r"D:\Lists\a b.mp3")
            ]
        );
    }

    #[test]
    fn finds_songs_that_moved() {
        let library = Library::new(
            vec![
                song(r"Z:\M\Al\First\01 Intro.opus", "Al", "Intro"),
                song(r"Z:\M\Bo\Second\01 Intro.mp3", "Bo", "Intro"),
                song(r"Z:\M\Bo\Second\02 Song.mp3", "Bo", "Song"),
            ],
            &[],
        );
        let find = |place: &str, name: &str| {
            let found = library.find(&entry(place, name), Path::new(r"Q:\none"));
            found.map(|p| p.display().to_string())
        };
        let al = Some(r"Z:\M\Al\First\01 Intro.opus".to_string());
        let bo = Some(r"Z:\M\Bo\Second\01 Intro.mp3".to_string());
        // The same path in other letters.
        assert_eq!(find("z:/m/BO/second/01 intro.MP3", ""), bo);
        // From another computer, and since converted.
        assert_eq!(find("/home/me/Al/First/01 Intro.flac", ""), al);
        assert_eq!(find("01 Intro.mp3", "bo - intro"), bo);
        assert_eq!(find("Second/01 Intro.mp3", "Intro by Bo"), bo);
        // It could be anyone's.
        assert_eq!(find("01 Intro.mp3", ""), None);
        assert_eq!(find("CD1/02 Song.mp3", "Cy - Song"), None);
        assert_eq!(find("Second/02 Song.mp3", "Something else"), None);
    }

    #[test]
    fn doesnt_ask_strangers_computers() {
        let library = Library::new(Vec::new(), &[PathBuf::from(r"\\NAS\Music")]);
        let may = |path: &str, folder: &str| library.may_open(Path::new(path), Path::new(folder));
        assert!(may(r"C:\a.mp3", r"D:\"));
        assert!(may(r"\\nas\Other\a.mp3", r"D:\"));
        assert!(may(r"\\pc\Music\a.mp3", r"\\PC\Lists"));
        assert!(!may(r"\\example.com\x\a.mp3", r"D:\"));
        assert!(!may(r"\\.\UNC\example.com\x\a.mp3", r"D:\"));
        assert!(!may(r"\\?\UNC\example.com\x\a.mp3", r"D:\"));
    }
}
