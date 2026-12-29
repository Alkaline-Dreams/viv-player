//! Importing playlists from M3U files, and exporting them.

use std::{
    io::Read,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result, ensure};
use gpui::{App, Context, PathPromptOptions, Task};

use crate::{
    app::{MusicPlayer, state::NavView},
    files::{file_title, is_playlist_file, valid_file_name},
    format::format_count,
    m3u::{self, Library, Song},
};

/// No playlist is this large, so it's something else.
const MAX_FILE_SIZE: u64 = 16 * 1024 * 1024;

/// A playlist read from a file.
struct Imported {
    name: String,
    songs: Vec<PathBuf>,
    missing: usize,
}

/// Blocking: read a playlist and look for its songs.
fn import(file: &Path, library: &Library) -> Result<Imported> {
    let mut bytes = Vec::new();
    std::fs::File::open(file)?
        .take(MAX_FILE_SIZE + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_FILE_SIZE, "it's too large");
    let list = m3u::parse(&m3u::decode(&bytes));
    let folder = file.parent().context("it isn't in a folder")?;
    let songs: Vec<PathBuf> = list
        .songs
        .iter()
        .filter_map(|entry| library.find(entry, folder))
        .collect();
    Ok(Imported {
        name: list.name.unwrap_or_else(|| file_title(file)),
        missing: list.songs.len() - songs.len(),
        songs,
    })
}

/// What to tell the user about a playlist that isn't all there.
fn trouble(name: &str, found: usize, missing: usize) -> Option<String> {
    match (found, missing) {
        (0, 0) => Some(format!("{name} has no songs in it.")),
        (_, 0) => None,
        (0, _) => Some(format!("None of the songs in {name} were found.")),
        _ => Some(format!(
            "{missing} of {} in {name} weren't found.",
            format_count(found + missing, "song")
        )),
    }
}

impl MusicPlayer {
    pub(crate) fn prompt_import_playlists(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = match receiver.await {
                Ok(Ok(Some(files))) => Ok(files),
                Ok(Err(err)) => Err(err),
                Ok(Ok(None)) | Err(_) => return,
            };
            this.update(cx, |this, cx| {
                match picked {
                    Ok(files) if files.iter().all(|f| is_playlist_file(f)) => {
                        this.import_playlists(files, cx);
                    }
                    Ok(_) => this.notices.problem("Only M3U playlists can be imported."),
                    Err(err) => this
                        .notices
                        .problem(format!("Couldn't pick a playlist: {err:#}")),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Make a playlist of each of these M3U files. Songs that the library
    /// doesn't have are added to it.
    pub(crate) fn import_playlists(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        let songs = (0..self.library_tracks.len())
            .map(|ix| self.m3u_song(&self.library_tracks[ix].path))
            .collect();
        let folders = self.library_store.folders.clone();
        let reading = cx.background_executor().spawn(async move {
            let library = Library::new(songs, &folders);
            files
                .into_iter()
                .map(|file| (file_title(&file), import(&file, &library)))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let imported = reading.await;
            this.update(cx, |this, cx| this.add_imported(imported, cx))
                .ok();
        })
        .detach();
    }

    fn add_imported(&mut self, imported: Vec<(String, Result<Imported>)>, cx: &mut Context<Self>) {
        let mut library_changed = false;
        let mut last = None;
        for (file, result) in imported {
            let list = match result {
                Ok(list) => list,
                Err(err) => {
                    self.notices
                        .problem(format!("Couldn't read {file}: {err:#}."));
                    continue;
                }
            };
            if let Some(trouble) = trouble(&list.name, list.songs.len(), list.missing) {
                self.notices.problem(trouble);
            }
            if list.songs.is_empty() {
                continue;
            }
            let store = &mut self.library_store;
            for path in &list.songs {
                if !self.library_by_path.contains_key(path)
                    && !store.folders.iter().any(|dir| path.starts_with(dir))
                    && !store.standalone_files.contains(path)
                {
                    store.standalone_files.push(path.clone());
                    library_changed = true;
                }
            }
            last = Some(self.add_playlist(list.name, list.songs));
        }
        if let Some(ix) = last {
            self.navigate(NavView::Playlist(ix), cx);
        }
        if library_changed {
            self.rescan_library(cx);
        }
        cx.notify();
    }

    /// Ask where to save a playlist as an M3U file, in the order it's shown.
    pub(crate) fn export_playlist(&mut self, pl_ix: usize, cx: &mut Context<Self>) {
        let Some(playlist) = self.library_store.playlists.get(pl_ix) else {
            return;
        };
        let name = playlist.name.clone();
        let songs: Vec<Song> = self
            .playlist_songs(pl_ix)
            .iter()
            .map(|path| self.m3u_song(path))
            .collect();
        let suggested = format!(
            "{}.m3u8",
            valid_file_name(&name).unwrap_or("Playlist".into())
        );
        let saving = save_as(suggested, name, songs, cx);
        cx.spawn(async move |this, cx| {
            if let Err(err) = saving.await {
                this.update(cx, |this, cx| {
                    this.notices
                        .problem(format!("Couldn't export the playlist: {err:#}"));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
    }

    fn m3u_song(&self, path: &Path) -> Song {
        let known = self.library_by_path.get(path);
        let known = known.map(|&ix| &self.library_tracks[ix]);
        Song {
            path: path.to_path_buf(),
            artist: known.and_then(|t| t.artist.as_ref().map(ToString::to_string)),
            title: known.map_or_else(|| file_title(path), |t| t.title.to_string()),
            length: known.and_then(|t| t.duration),
        }
    }
}

/// Ask where to save a playlist, and do it unless the user changes their mind.
#[cfg(not(target_os = "android"))]
fn save_as(suggested: String, name: String, songs: Vec<Song>, cx: &App) -> Task<Result<()>> {
    // With no folder given, Windows starts in the last one used. GPUI also
    // can't open the dialog in a folder on a network drive.
    let picked = cx.prompt_for_new_path(Path::new(""), Some(&suggested));
    cx.background_executor().spawn(async move {
        match picked.await {
            Ok(Ok(Some(file))) => export(file, &name, &songs),
            Ok(Err(err)) => Err(err),
            Ok(Ok(None)) | Err(_) => Ok(()),
        }
    })
}

/// GPUI can't ask that on Android.
#[cfg(target_os = "android")]
fn save_as(suggested: String, name: String, songs: Vec<Song>, cx: &App) -> Task<Result<()>> {
    let (tell, saved) = futures_channel::oneshot::channel();
    // The page to pick a place is open for as long as the user likes.
    std::thread::spawn(move || {
        let contents = |folder: &Path| m3u::write(&name, &songs, folder);
        tell.send(crate::android::files::save_as(&suggested, contents))
            .ok();
    });
    cx.background_executor().spawn(async move {
        let saved = saved.await.unwrap_or(Ok(()));
        saved.map_err(anyhow::Error::msg)
    })
}

/// Blocking: save a playlist where the user picked.
#[cfg(any(not(target_os = "android"), test))]
fn export(mut file: PathBuf, name: &str, songs: &[Song]) -> Result<()> {
    if !is_playlist_file(&file) {
        file.as_mut_os_string().push(".m3u8");
        // Only the name without that was asked about.
        ensure!(!file.exists(), "{} already exists", file.display());
    }
    let folder = file.parent().context("it needs a folder")?;
    std::fs::write(&file, m3u::write(name, songs, folder))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_and_imports_again() {
        let dir = std::env::temp_dir().join(format!("viv-m3u-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Al")).unwrap();
        let there = dir.join("Al").join("One.mp3");
        std::fs::write(&there, "").unwrap();
        let song = |path: PathBuf| Song {
            title: file_title(&path),
            path,
            artist: None,
            length: None,
        };
        let songs = [song(there.clone()), song(dir.join("Gone.mp3"))];

        // Its extension was left out.
        export(dir.join("vol. 1"), "Vol. 1", &songs).unwrap();
        let file = dir.join("vol. 1.m3u8");
        let nothing_known = Library::new(Vec::new(), &[]);
        let list = import(&file, &nothing_known).unwrap();
        assert_eq!(list.name, "Vol. 1");
        assert_eq!((list.songs, list.missing), (vec![there], 1));

        // That one wasn't asked about, but this one was.
        assert!(export(dir.join("vol. 1"), "Other", &songs).is_err());
        export(file, "Other", &songs).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn says_what_is_missing() {
        assert_eq!(trouble("Mix", 3, 0), None);
        assert_eq!(
            trouble("Mix", 40, 3).unwrap(),
            "3 of 43 songs in Mix weren't found."
        );
        assert_eq!(
            trouble("Mix", 0, 3).unwrap(),
            "None of the songs in Mix were found."
        );
        assert_eq!(trouble("Mix", 0, 0).unwrap(), "Mix has no songs in it.");
    }
}
