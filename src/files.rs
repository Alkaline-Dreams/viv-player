//! Finding audio files on disk.

use std::path::{Path, PathBuf};

use crate::library::natural_cmp;

const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "wav", "ogg", "oga", "m4a", "m4b", "mp4", "aac",
];

pub(crate) fn file_title(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

pub(crate) fn is_audio_file(path: &Path) -> bool {
    // A path that isn't valid text can't be saved, nor can a list with it.
    if path.to_str().is_none() {
        return false;
    }
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

pub(crate) fn collect_audio_paths(path: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if path.is_file() {
        if is_audio_file(path) {
            out.push(path.to_path_buf());
        }
        return;
    }
    if depth > 8 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    children.sort_by(|a, b| {
        let a_name = a
            .file_name()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        let b_name = b
            .file_name()
            .map(|s| s.to_string_lossy())
            .unwrap_or_default();
        natural_cmp(&a_name, &b_name)
    });
    for child in children {
        collect_audio_paths(&child, out, depth + 1);
    }
}
