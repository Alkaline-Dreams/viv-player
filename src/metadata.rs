//! Track tags and album art.
//!
//! Art comes from the file's embedded picture (ID3 APIC, FLAC/Vorbis
//! PICTURE, MP4 covr, ...) and falls back to a cover image in the same
//! folder (cover.jpg, folder.png, ...).

use std::{path::Path, sync::Arc, time::Duration};

use gpui::{Image, ImageFormat};
use lofty::{config::ParseOptions, picture::PictureType, prelude::*, probe::Probe, tag::ItemKey};

use crate::lyrics::{self, LoadedLyrics};

/// Text tags and length, read for every playlist entry.
#[derive(Clone, Debug, Default)]
pub struct BasicTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration: Option<Duration>,
}

/// Blocking. Skips cover art so whole folders can be scanned quickly.
pub fn read_basic(path: &Path) -> BasicTags {
    let file = Probe::open(path)
        .ok()
        .map(|p| p.options(ParseOptions::new().read_cover_art(false)))
        .and_then(|p| p.read().ok());
    let Some(file) = file else {
        return BasicTags::default();
    };

    let mut tags = BasicTags {
        duration: Some(file.properties().duration()).filter(|d| !d.is_zero()),
        ..Default::default()
    };
    // Prefer the format's main tag, then any other tag the file carries.
    if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
        tags.title = non_empty(tag.title());
        tags.artist = non_empty(tag.artist())
            .or_else(|| non_empty(tag.get_string(ItemKey::AlbumArtist).map(Into::into)));
        tags.album = non_empty(tag.album());
    }
    tags
}

/// Cover art and lyrics, loaded for the track that is playing.
#[derive(Default)]
pub struct TrackMeta {
    pub art: Option<Arc<Image>>,
    pub lyrics: Option<LoadedLyrics>,
}

/// Blocking: read this on a background thread.
pub fn read(path: &Path) -> TrackMeta {
    let mut meta = TrackMeta::default();
    let tagged = lofty::read_from_path(path).ok();
    meta.lyrics = lyrics::load(path, tagged.as_ref());

    if let Some(file) = tagged {
        // Look at every tag the file has for a picture.
        let pictures = file.tags().iter().flat_map(|t| t.pictures());
        let mut best: Option<&lofty::picture::Picture> = None;
        for pic in pictures {
            let is_front = pic.pic_type() == PictureType::CoverFront;
            if best.is_none() || is_front {
                best = Some(pic);
            }
            if is_front {
                break;
            }
        }
        meta.art = best.and_then(|p| image_from_bytes(p.data().to_vec()));
    }

    if meta.art.is_none() {
        meta.art = folder_cover(path);
    }
    meta
}

fn non_empty(value: Option<std::borrow::Cow<'_, str>>) -> Option<String> {
    value
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Look for a conventional cover image next to the track.
fn folder_cover(track: &Path) -> Option<Arc<Image>> {
    const NAMES: &[&str] = &["cover", "folder", "front", "album", "albumart"];
    const EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp"];

    let dir = track.parent()?;
    let mut candidates: Vec<_> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase());
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase());
            match (stem, ext) {
                (Some(stem), Some(ext)) => {
                    EXTS.contains(&ext.as_str())
                        && (NAMES.contains(&stem.as_str()) || stem.starts_with("albumart"))
                }
                _ => false,
            }
        })
        .collect();
    // Prefer the names in the order listed above.
    candidates.sort_by_key(|p| {
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        NAMES.iter().position(|n| *n == stem).unwrap_or(NAMES.len())
    });
    candidates
        .into_iter()
        .find_map(|p| std::fs::read(p).ok().and_then(image_from_bytes))
}

/// Wrap raw bytes in a GPUI image, sniffing the format from its magic bytes.
fn image_from_bytes(bytes: Vec<u8>) -> Option<Arc<Image>> {
    let format = match bytes.as_slice() {
        [0x89, b'P', b'N', b'G', ..] => ImageFormat::Png,
        [0xFF, 0xD8, ..] => ImageFormat::Jpeg,
        [b'G', b'I', b'F', b'8', ..] => ImageFormat::Gif,
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => ImageFormat::Webp,
        [b'B', b'M', ..] => ImageFormat::Bmp,
        [b'I', b'I', 0x2A, 0x00, ..] | [b'M', b'M', 0x00, 0x2A, ..] => ImageFormat::Tiff,
        _ => return None,
    };
    Some(Arc::new(Image::from_bytes(format, bytes)))
}


#[cfg(test)]
mod tests {
    use super::*;
    use lofty::{
        config::WriteOptions,
        tag::{Tag, TagType},
    };

    /// One second of 8kHz mono silence as a minimal WAV file.
    fn silent_wav() -> Vec<u8> {
        let (rate, samples) = (8000u32, 8000u32);
        let data_len = samples * 2;
        let mut b = Vec::new();
        b.extend(b"RIFF");
        b.extend((36 + data_len).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes()); // PCM
        b.extend(1u16.to_le_bytes()); // mono
        b.extend(rate.to_le_bytes());
        b.extend((rate * 2).to_le_bytes());
        b.extend(2u16.to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend(data_len.to_le_bytes());
        b.resize(b.len() + data_len as usize, 0);
        b
    }

    #[test]
    fn reads_title_artist_album_and_length() {
        let dir = std::env::temp_dir().join(format!("gpui_mp_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tagged.wav");
        std::fs::write(&path, silent_wav()).unwrap();

        let mut tag = Tag::new(TagType::RiffInfo);
        tag.set_title("Real Title".into());
        tag.set_artist("Some Artist".into());
        tag.set_album("An Album".into());
        tag.save_to_path(&path, WriteOptions::default()).unwrap();

        let tags = read_basic(&path);
        std::fs::remove_dir_all(&dir).ok();

        assert_eq!(tags.title.as_deref(), Some("Real Title"));
        assert_eq!(tags.artist.as_deref(), Some("Some Artist"));
        assert_eq!(tags.album.as_deref(), Some("An Album"));
        let secs = tags.duration.expect("duration").as_secs_f32();
        assert!((secs - 1.0).abs() < 0.05, "duration was {secs}");
    }

    #[test]
    fn untagged_or_missing_files_are_empty() {
        let tags = read_basic(Path::new("definitely/not/here.mp3"));
        assert!(tags.title.is_none() && tags.artist.is_none() && tags.duration.is_none());
    }
}