//! Reading and writing the JSON files in the user's app-data folder
//! (`%APPDATA%\V.IV Player` on Windows).
//!
//! A file is replaced in one step, so a crash leaves the old or the new one.
//! When one can't be read in full, what can be is kept. If that's nothing,
//! its backup is used.

use std::{
    io::{Error, ErrorKind, Result, Write as _},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

/// The user's choices.
pub static SETTINGS: JsonFile = JsonFile::new("settings").pretty().backed_up();
/// Folders, playlists, favorites and what's known about each song.
pub static LIBRARY: JsonFile = JsonFile::new("library").backed_up();
/// The songs up next.
pub static QUEUE: JsonFile = JsonFile::new("queue");
/// The selected song and the place in it. Written every second of playback,
/// so it doesn't wait for the disk each time.
pub static POSITION: JsonFile = JsonFile::new("position").unsynced();

pub fn app_data_dir() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        gpui_mobile::packages::path_provider::support_directory().ok()
    }
    #[cfg(not(target_os = "android"))]
    {
        let base = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("XDG_CONFIG_HOME"))
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".config")))?;
        Some(base.join("V.IV Player"))
    }
}

pub struct JsonFile {
    name: &'static str,
    pretty: bool,
    sync: bool,
    /// Keep a second copy, and never throw away a damaged file.
    backup: bool,
    /// The turn of the last save.
    last_saved: Mutex<u64>,
}

/// How reading a file went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Good,
    /// There was no such file.
    Missing,
    /// Parts that made no sense were left out.
    Repaired,
    /// It couldn't be used, but its backup could.
    Restored,
    /// Neither it nor a backup could be used.
    Lost,
}

#[derive(Debug)]
pub struct Loaded<T> {
    pub value: T,
    pub health: Health,
}

impl JsonFile {
    const fn new(name: &'static str) -> Self {
        Self {
            name,
            pretty: false,
            sync: true,
            backup: false,
            last_saved: Mutex::new(0),
        }
    }

    const fn pretty(mut self) -> Self {
        self.pretty = true;
        self
    }

    const fn unsynced(mut self) -> Self {
        self.sync = false;
        self
    }

    const fn backed_up(mut self) -> Self {
        self.backup = true;
        self
    }

    /// Read the file, setting a damaged one aside.
    pub fn load<T: Default + DeserializeOwned>(&self) -> Loaded<T> {
        self.load_from(app_data_dir().as_deref(), true)
    }

    /// Read the file without touching anything.
    pub fn peek<T: Default + DeserializeOwned>(&self) -> T {
        self.load_from(app_data_dir().as_deref(), false).value
    }

    pub(crate) fn load_from<T: Default + DeserializeOwned>(
        &self,
        dir: Option<&Path>,
        tidy: bool,
    ) -> Loaded<T> {
        let loaded = |value, health| Loaded { value, health };
        let Some(dir) = dir else {
            return loaded(T::default(), Health::Missing);
        };
        let path = dir.join(format!("{}.json", self.name));
        let backup = dir.join(format!("{}.backup.json", self.name));

        let read = read_patiently(&path);
        let missing = matches!(&read, Err(err) if err.kind() == ErrorKind::NotFound);
        let parsed = read.ok().and_then(|bytes| parse(&bytes));
        if let Some((value, true)) = parsed {
            if tidy && self.backup && !backup.exists() {
                let _ = std::fs::copy(&path, &backup);
            }
            return loaded(value, Health::Good);
        }
        if tidy && self.backup && !missing {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs());
            let aside = dir.join(format!("{}.damaged-{secs}.json", self.name));
            if std::fs::copy(&path, &aside).is_err() {
                let _ = std::fs::rename(&path, &aside);
            }
        }
        if let Some((value, _)) = parsed {
            return loaded(value, Health::Repaired);
        }
        let restored = self.backup.then(|| read_patiently(&backup).ok()).flatten();
        match restored.and_then(|bytes| parse(&bytes)) {
            Some((value, _)) => loaded(value, Health::Restored),
            None if missing => loaded(T::default(), Health::Missing),
            None => loaded(T::default(), Health::Lost),
        }
    }

    /// A place in line for [`Self::save_in_turn`]. Take it along with what is
    /// to be saved, before handing that to another thread.
    pub fn next_turn() -> u64 {
        static TURN: AtomicU64 = AtomicU64::new(1);
        TURN.fetch_add(1, Ordering::Relaxed)
    }

    pub fn save(&self, value: &impl Serialize) -> Result<()> {
        self.save_in_turn(value, Self::next_turn())
    }

    /// Save, unless something with a later turn has been saved already.
    pub fn save_in_turn(&self, value: &impl Serialize, turn: u64) -> Result<()> {
        match app_data_dir() {
            Some(dir) => self.save_to(&dir, value, turn),
            None => Ok(()),
        }
    }

    pub(crate) fn save_to(&self, dir: &Path, value: &impl Serialize, turn: u64) -> Result<()> {
        let mut last_saved = self
            .last_saved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if turn < *last_saved {
            return Ok(());
        }
        let json = if self.pretty {
            serde_json::to_vec_pretty(value)
        } else {
            serde_json::to_vec(value)
        }
        .map_err(Error::other)?;
        std::fs::create_dir_all(dir)?;
        self.replace(&dir.join(format!("{}.json", self.name)), &json)?;
        *last_saved = turn;
        if self.backup {
            // Only once the file itself is safe. Not worth an error.
            let _ = self.replace(&dir.join(format!("{}.backup.json", self.name)), &json);
        }
        Ok(())
    }

    /// Write to a temporary file, then swap it in.
    fn replace(&self, path: &Path, json: &[u8]) -> Result<()> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_extension(format!("{}.{seq}.tmp", std::process::id()));
        let write = || {
            let mut file = std::fs::File::create(&tmp)?;
            file.write_all(json)?;
            if self.sync {
                file.sync_all()?;
            }
            drop(file);
            std::fs::rename(&tmp, path)
        };
        write().inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }
}

/// Read a file, trying again for a moment if something else has it open.
fn read_patiently(path: &Path) -> Result<Vec<u8>> {
    let mut tries = 0;
    loop {
        match std::fs::read(path) {
            Err(err) if err.kind() != ErrorKind::NotFound && tries < 5 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(40));
            }
            result => return result,
        }
    }
}

/// The value, and whether all of it could be used.
fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Option<(T, bool)> {
    // Some editors add a byte order mark.
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if let Ok(value) = serde_json::from_slice(bytes) {
        return Some((value, true));
    }
    let mut value: Value = serde_json::from_slice(bytes).ok()?;
    prune(&mut value, &|v| serde_json::from_value::<T>(v).is_ok());
    let anything_left = value.as_object().is_some_and(|fields| !fields.is_empty());
    let value = serde_json::from_value(value).ok()?;
    anything_left.then_some((value, false))
}

/// Take out the parts of `value` that `fits` refuses, as small as possible:
/// a playlist with an unknown icon only loses the icon. Returns whether what
/// remains fits. Relies on missing fields having defaults.
fn prune(value: &mut Value, fits: &dyn Fn(Value) -> bool) -> bool {
    if fits(value.clone()) {
        return true;
    }
    match value {
        Value::Array(items) => {
            items.retain_mut(|item| prune(item, &|v| fits(Value::Array(vec![v]))));
        }
        Value::Object(fields) => {
            fields.retain(|key, field| {
                prune(field, &|v| {
                    fits(Value::Object([(key.clone(), v)].into_iter().collect()))
                })
            });
        }
        _ => return false,
    }
    fits(value.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        library::{CachedTags, LibraryStore, PlaylistIcon, UserPlaylist},
        settings::Settings,
    };

    /// A folder of its own for one test, removed afterwards.
    struct Dir(PathBuf);

    impl Dir {
        fn new(test: &str) -> Self {
            let name = format!("viv-{test}-{}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn write(&self, name: &str, text: &str) {
            std::fs::write(self.0.join(name), text).unwrap();
        }

        fn damaged_copies(&self) -> Vec<String> {
            let files = std::fs::read_dir(&self.0).unwrap().flatten();
            files
                .filter(|f| f.file_name().to_string_lossy().contains("damaged"))
                .map(|f| std::fs::read_to_string(f.path()).unwrap())
                .collect()
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn library() -> JsonFile {
        JsonFile::new("library").backed_up()
    }

    fn store() -> LibraryStore {
        let mut store = LibraryStore {
            playlists: vec![UserPlaylist {
                name: "Drive".into(),
                icon: PlaylistIcon::Moon,
                tracks: vec!["a.flac".into()],
                ..Default::default()
            }],
            ..Default::default()
        };
        store.favorites.insert("a.flac".into());
        let tags = CachedTags {
            no_art: true,
            ..Default::default()
        };
        store.tag_cache.insert("a.flac".into(), tags);
        store
    }

    #[test]
    fn saves_from_several_threads_stay_readable() {
        let (dir, file, store) = (Dir::new("threads"), library(), store());
        std::thread::scope(|s| {
            for _ in 0..6 {
                s.spawn(|| file.save_to(&dir.0, &store, JsonFile::next_turn()).unwrap());
            }
        });
        let loaded = file.load_from::<LibraryStore>(Some(&dir.0), true);
        assert_eq!((loaded.value, loaded.health), (store, Health::Good));
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 2);
    }

    #[test]
    fn a_late_save_does_not_undo_a_newer_one() {
        let (dir, file) = (Dir::new("late"), JsonFile::new("n"));
        file.save_to(&dir.0, &[2], 2).unwrap();
        file.save_to(&dir.0, &[1], 1).unwrap();
        let loaded = file.load_from::<Vec<i32>>(Some(&dir.0), true);
        assert_eq!(loaded.value, [2]);
    }

    #[test]
    fn a_broken_library_comes_back_from_its_backup() {
        let (dir, file, store) = (Dir::new("backup"), library(), store());
        file.save_to(&dir.0, &store, 1).unwrap();
        let whole = std::fs::read_to_string(dir.0.join("library.json")).unwrap();
        for broken in [&whole[..whole.len() / 2], "", "\0\0\0\0", "{}x", "7"] {
            dir.write("library.json", broken);
            let loaded = file.load_from::<LibraryStore>(Some(&dir.0), false);
            assert_eq!(loaded.health, Health::Restored, "{broken:?}");
            assert_eq!(loaded.value, store);
        }
        std::fs::remove_file(dir.0.join("library.json")).unwrap();
        let loaded = file.load_from::<LibraryStore>(Some(&dir.0), true);
        assert_eq!((loaded.value, loaded.health), (store, Health::Restored));
    }

    #[test]
    fn a_damaged_file_is_kept_even_without_a_backup() {
        let (dir, file) = (Dir::new("lost"), library());
        let load = || file.load_from::<LibraryStore>(Some(&dir.0), true);
        assert_eq!(load().health, Health::Missing);
        dir.write("library.json", "{ \"playlists\": [{ \"na");
        assert_eq!(load().health, Health::Lost);
        assert_eq!(dir.damaged_copies(), ["{ \"playlists\": [{ \"na"]);
    }

    #[test]
    fn one_bad_part_costs_only_itself() {
        let (dir, file, mut store) = (Dir::new("repair"), library(), store());
        let mut json = serde_json::to_value(&store).unwrap();
        json["playlists"][0]["icon"] = "FromTheFuture".into();
        json["tag_cache"]["b.flac"] = 5.into();
        json["loudness"] = "quiet".into();
        dir.write("library.json", &json.to_string());
        let loaded = file.load_from::<LibraryStore>(Some(&dir.0), true);
        store.playlists[0].icon = PlaylistIcon::default();
        assert_eq!((loaded.value, loaded.health), (store, Health::Repaired));
        assert_eq!(dir.damaged_copies().len(), 1);

        let text = "\u{feff}{ \"shuffle\": true, \"accent\": \"Plaid\" }";
        let (settings, whole) = parse::<Settings>(text.as_bytes()).unwrap();
        assert!(settings.shuffle && !whole);
    }
}
