//! Finding audio files on disk.

use std::path::{Path, PathBuf};

use crate::library::natural_cmp;

const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "wav", "ogg", "oga", "m4a", "m4b", "mp4", "aac",
];

/// What the user has to do before the player can change files, if anything.
pub(crate) fn needed_to_save() -> Option<&'static str> {
    #[cfg(target_os = "android")]
    {
        use crate::android::files::Access;
        if Access::now() != Access::All {
            return Some("Allow access to all files in Settings first.");
        }
    }
    None
}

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

pub(crate) fn is_playlist_file(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("m3u") || e.eq_ignore_ascii_case("m3u8"))
}

/// `name` as the name of a file, without what Windows doesn't allow in one.
pub(crate) fn valid_file_name(name: &str) -> Option<String> {
    let allowed = |c: char| {
        if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
            '_'
        } else {
            c
        }
    };
    let name: String = name.chars().map(allowed).collect();
    let name = name.trim().trim_end_matches(['.', ' ']);
    (!name.is_empty()).then(|| name.to_string())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_ones_windows_takes() {
        assert_eq!(valid_file_name("Road trip").as_deref(), Some("Road trip"));
        assert_eq!(
            valid_file_name("AC/DC: live?").as_deref(),
            Some("AC_DC_ live_")
        );
        assert_eq!(valid_file_name("Etc...  ").as_deref(), Some("Etc"));
        assert_eq!(valid_file_name(" . "), None);
    }
}
