//! Track tags and album art.
//!
//! Art comes from the file's embedded picture (ID3 APIC, FLAC/Vorbis
//! PICTURE, MP4 covr, ...) and falls back to a cover image in the same
//! folder (cover.jpg, folder.png, ...).

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicU64, Ordering as AtomicOrdering},
    },
    time::Duration,
};

use gpui::{Image, ImageFormat};
use image::{
    AnimationDecoder as _, DynamicImage, ImageDecoder as _, ImageEncoder as _, ImageReader,
    RgbaImage,
    codecs::{
        gif::{GifDecoder, GifEncoder, Repeat},
        jpeg::JpegEncoder,
        png::PngEncoder,
    },
    imageops::FilterType,
    metadata::Orientation,
};
use lofty::{
    config::ParseOptions,
    file::FileType,
    mp4::{Mp4Codec, Mp4File},
    picture::PictureType,
    prelude::*,
    probe::Probe,
    tag::ItemKey,
};

use crate::{
    library::{CropSquare, CustomCover, ImageFilter},
    lyrics::{self, LoadedLyrics, backdrop::LyricsBackdrop},
    tags::scale,
};

/// Playlist/library thumbnails are this many pixels square: as large as album
/// cards get on an ultrawide screen. Decoded copies take memory with the square
/// of this, so don't go higher without need.
pub const THUMB_PX: u32 = 320;
/// Bump when thumbnail size or encoding changes so stale disk thumbnails are
/// regenerated instead of reused (the disk cache is keyed by source hash only).
const THUMB_CACHE_DIR: &str = "thumbs-320";
/// How the names of those with see-through parts end. Change it when only they
/// have to be made again: plain `png` ones have outlines.
const PNG_THUMB: &str = "clear.png";
/// Earlier thumbnail cache folders, deleted on the next prune.
const LEGACY_THUMB_DIRS: &[&str] = &["thumbs", "thumbs-192"];
/// Now Playing / Track Info cover art is capped to this square size (3x display
/// size) so multi-megapixel embedded covers don't consume 30–60 MB of RAM each.
const COVER_PX: u32 = 256;
/// A playlist's own image, which its page shows larger than that.
const CUSTOM_COVER_PX: u32 = 512;
/// The cover beside or in place of lyrics is up to this many pixels square.
pub const LARGE_COVER_PX: u32 = 1000;

/// Text tags, length and a small cover thumbnail, read for every library
/// or queue entry.
#[derive(Clone, Default)]
pub struct BasicTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub track_number: Option<u32>,
    pub disc_number: Option<u32>,
    pub year: Option<u32>,
    pub duration: Option<Duration>,
    pub thumb: Option<Arc<Image>>,
}

/// Fast text-tag + duration read that skips reading or decoding embedded
/// cover art bytes from disk. Used to populate the library table immediately
/// before thumbnails are loaded.
pub fn read_tags_only(path: &Path) -> BasicTags {
    let file = Probe::open(path)
        .ok()
        .map(|p| p.options(ParseOptions::new().read_cover_art(false)))
        .and_then(|p| p.read().ok());
    let Some(file) = file else {
        return BasicTags::default();
    };
    extract_text_tags(&file)
}

/// Blocking: read text tags, duration and thumbnail on a background thread.
pub fn read_basic(path: &Path) -> BasicTags {
    let file = Probe::open(path).ok().and_then(|p| p.read().ok());
    let Some(file) = file else {
        return BasicTags {
            thumb: folder_thumb(path),
            ..Default::default()
        };
    };

    let mut tags = extract_text_tags(&file);
    tags.thumb = best_picture(&file)
        .and_then(|pic| thumbnail(pic.data()))
        .or_else(|| folder_thumb(path));
    tags
}

fn extract_text_tags(file: &lofty::file::TaggedFile) -> BasicTags {
    let mut tags = BasicTags {
        duration: Some(file.properties().duration()).filter(|d| !d.is_zero()),
        ..Default::default()
    };
    // Prefer the format's main tag, then any other tag the file carries.
    if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
        let album_artist = non_empty(tag.get_string(ItemKey::AlbumArtist).map(Into::into));
        tags.title = non_empty(tag.title());
        tags.artist = non_empty(tag.artist()).or_else(|| album_artist.clone());
        tags.album_artist = album_artist;
        tags.album = non_empty(tag.album());
        tags.track_number = tag.track().filter(|&n| n > 0);
        tags.disc_number = tag.disk().filter(|&n| n > 0);
        tags.year = tag
            .get_string(ItemKey::Year)
            .or_else(|| tag.get_string(ItemKey::RecordingDate))
            .and_then(parse_year);
    }
    tags
}

/// Fast thumbnail-only read for tracks whose text tags were already cached
/// in `library.json` (skips decoding audio stream properties). Returns both
/// the content hash (for persistent disk caching) and the image.
pub fn read_thumb_with_key(path: &Path) -> Option<(u64, Arc<Image>)> {
    let file = Probe::open(path)
        .ok()
        .map(|p| p.options(ParseOptions::new().read_properties(false)))
        .and_then(|p| p.read().ok());
    if let Some(pic) = file.as_ref().and_then(best_picture) {
        return thumbnail_with_key(pic.data());
    }
    folder_thumb_with_key(path)
}

pub(crate) fn parse_year(raw: &str) -> Option<u32> {
    let bytes = raw.as_bytes();
    for window in bytes.windows(4) {
        if window.iter().all(u8::is_ascii_digit)
            && let Ok(s) = std::str::from_utf8(window)
            && let Ok(y) = s.parse::<u32>()
            && (1000..=2999).contains(&y)
        {
            return Some(y);
        }
    }
    None
}

/// Full metadata + technical audio properties shown in the Track Info modal.
#[derive(Clone, Default)]
pub struct TrackInfo {
    pub path: PathBuf,
    pub title: String,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub year: Option<u32>,
    pub track_number: Option<u32>,
    pub track_total: Option<u32>,
    pub disc_number: Option<u32>,
    pub disc_total: Option<u32>,
    pub duration: Option<Duration>,
    pub codec: String,
    pub audio_bitrate_kbps: Option<u32>,
    pub overall_bitrate_kbps: Option<u32>,
    pub sample_rate_hz: Option<u32>,
    pub bit_depth: Option<u8>,
    pub channels: Option<u8>,
    pub file_size_bytes: Option<u64>,
    pub lyrics_source: Option<String>,
    pub art: Option<Arc<Image>>,
}

/// Blocking: read comprehensive tags, codec/bitrate properties, file size,
/// lyrics source, and cover art for the Track Info dialog.
pub fn read_info(path: &Path) -> TrackInfo {
    let fallback_title = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let file_size_bytes = std::fs::metadata(path).ok().map(|m| m.len());

    let tagged = Probe::open(path).ok().and_then(|p| p.read().ok());
    let mut info = TrackInfo {
        path: path.to_path_buf(),
        title: fallback_title,
        codec: path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_uppercase)
            .unwrap_or_else(|| "Unknown".into()),
        file_size_bytes,
        ..Default::default()
    };

    if let Some(file) = &tagged {
        info.codec = codec_label(file.file_type(), path);
        let props = file.properties();
        info.duration = Some(props.duration()).filter(|d| !d.is_zero());
        info.audio_bitrate_kbps = props.audio_bitrate().filter(|&b| b > 0);
        info.overall_bitrate_kbps = props.overall_bitrate().filter(|&b| b > 0);
        info.sample_rate_hz = props.sample_rate().filter(|&r| r > 0);
        info.bit_depth = props.bit_depth().filter(|&d| d > 0);
        info.channels = props.channels().filter(|&c| c > 0);

        if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
            let album_artist = non_empty(tag.get_string(ItemKey::AlbumArtist).map(Into::into));
            if let Some(title) = non_empty(tag.title()) {
                info.title = title;
            }
            info.artist = non_empty(tag.artist()).or_else(|| album_artist.clone());
            info.album_artist = album_artist;
            info.album = non_empty(tag.album());
            info.genre = non_empty(tag.genre());
            info.track_number = tag.track().filter(|&n| n > 0);
            info.track_total = tag.track_total().filter(|&n| n > 0);
            info.disc_number = tag.disk().filter(|&n| n > 0);
            info.disc_total = tag.disk_total().filter(|&n| n > 0);
            info.year = tag
                .get_string(ItemKey::Year)
                .or_else(|| tag.get_string(ItemKey::RecordingDate))
                .and_then(parse_year);
        }

        info.art = best_picture(file).and_then(|p| cover_art(p.data()));
    }

    if info.art.is_none() {
        info.art = folder_cover_path(path)
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|bytes| cover_art(&bytes));
    }

    info.lyrics_source = lyrics::load(path, tagged.as_ref()).map(|l| l.describe());

    info
}

/// Blocking: the cover shown for a song: its own, or the one in its folder.
pub fn current_cover(path: &Path) -> Option<Arc<Image>> {
    let file = Probe::open(path)
        .ok()
        .map(|p| p.options(ParseOptions::new().read_properties(false)))
        .and_then(|p| p.read().ok());
    file.as_ref()
        .and_then(best_picture)
        .and_then(|p| cover_art(p.data()))
        .or_else(|| cover_art(&std::fs::read(folder_cover_path(path)?).ok()?))
}

/// Blocking: MP4 files can have different kinds of audio in them.
fn mp4_codec_label(path: &Path) -> &'static str {
    let options = ParseOptions::new().read_cover_art(false);
    let codec = std::fs::File::open(path)
        .ok()
        .and_then(|mut file| Mp4File::read_from(&mut file, options).ok())
        .and_then(|file| file.properties().codec());
    match codec {
        Some(Mp4Codec::ALAC) => "ALAC (Lossless)",
        Some(Mp4Codec::AAC) => "AAC",
        _ => "MP4 Audio",
    }
}

fn codec_label(ft: FileType, path: &Path) -> String {
    match ft {
        FileType::Flac => "FLAC (Lossless)".into(),
        FileType::Mpeg => "MP3 (MPEG Audio)".into(),
        FileType::Mp4 => mp4_codec_label(path).into(),
        FileType::Aac => "AAC (ADTS)".into(),
        FileType::Vorbis => "Ogg Vorbis".into(),
        FileType::Opus => "Opus".into(),
        FileType::Wav => "WAV (PCM)".into(),
        FileType::Aiff => "AIFF (PCM)".into(),
        FileType::WavPack => "WavPack".into(),
        FileType::Ape => "Monkey's Audio (APE)".into(),
        FileType::Mpc => "Musepack".into(),
        FileType::Speex => "Speex".into(),
        _ => path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_uppercase)
            .unwrap_or_else(|| format!("{ft:?}")),
    }
}

/// Cover art, lyrics, and lyrics background for the playing track.
#[derive(Default)]
pub struct TrackMeta {
    pub art: Option<Arc<Image>>,
    /// A sharper cover, for where it is shown large.
    pub large_art: Option<Arc<Image>>,
    pub lyrics: Option<LoadedLyrics>,
    pub backdrop: Option<LyricsBackdrop>,
}

impl TrackMeta {
    fn find_cover(&mut self, path: &Path, tagged: Option<&lofty::file::TaggedFile>) {
        if let Some(pic) = tagged.and_then(best_picture) {
            self.use_cover(pic.data());
        }
        if self.art.is_none()
            && let Some(bytes) = folder_cover_path(path).and_then(|p| std::fs::read(p).ok())
        {
            self.use_cover(&bytes);
        }
    }

    fn use_cover(&mut self, bytes: &[u8]) {
        let hash = hash_bytes(bytes);
        let key = ThumbKey::Picture(hash);

        let cached_art = COVERS.lock().unwrap().get(&key).flatten().map(|(_, i)| i);
        let cached_large = LARGE_COVERS
            .lock()
            .unwrap()
            .get(&key)
            .flatten()
            .map(|(_, i)| i);
        let cached_bg = BACKDROPS.lock().unwrap().get(hash);

        if let (Some(art), Some(large), Some(bg)) =
            (cached_art.clone(), cached_large.clone(), cached_bg.clone())
        {
            self.art = Some(art);
            self.large_art = Some(large);
            self.backdrop = Some(bg);
            return;
        }

        if is_small_animated_gif(bytes) {
            let gif = cached_art.unwrap_or_else(|| {
                let img = Arc::new(Image::from_bytes(ImageFormat::Gif, bytes.to_vec()));
                COVERS
                    .lock()
                    .unwrap()
                    .insert(key.clone(), Some((hash, img.clone())), MAX_COVERS);
                img
            });
            if cached_large.is_none() {
                LARGE_COVERS.lock().unwrap().insert(
                    key,
                    Some((hash, gif.clone())),
                    MAX_LARGE_COVERS,
                );
            }
            self.backdrop = cached_bg.or_else(|| lyrics_backdrop_for(hash, &gif));
            self.large_art = Some(gif.clone());
            self.art = Some(gif);
            return;
        }

        // Decode the source cover at most once and derive large_art, art, and
        // backdrop from the same decoded pixels (avoiding a 2× 36-60 MB spike).
        let Some(cropped) = decode_square_crop(bytes) else {
            return;
        };

        let large = cached_large.or_else(|| {
            let img = encode_square_resized(&cropped, LARGE_COVER_PX, 92)?;
            LARGE_COVERS.lock().unwrap().insert(
                key.clone(),
                Some((hash, img.clone())),
                MAX_LARGE_COVERS,
            );
            Some(img)
        });
        let art = cached_art.or_else(|| {
            let img = encode_square_resized(&cropped, COVER_PX, 92)?;
            COVERS
                .lock()
                .unwrap()
                .insert(key, Some((hash, img.clone())), MAX_COVERS);
            Some(img)
        });
        let backdrop = cached_bg.unwrap_or_else(|| {
            let bg = LyricsBackdrop::from_image(&cropped, hash);
            BACKDROPS
                .lock()
                .unwrap()
                .insert(hash, bg.clone(), MAX_COVERS);
            bg
        });

        self.large_art = large;
        self.art = art;
        self.backdrop = Some(backdrop);
    }
}

/// Blocking: read this on a background thread.
pub fn read(path: &Path) -> TrackMeta {
    let mut meta = TrackMeta::default();
    let tagged = read_tags(path);
    meta.lyrics = lyrics::load(path, tagged.as_ref());
    meta.find_cover(path, tagged.as_ref());
    meta
}

/// Blocking: only the sharper cover, which [`read`] then has ready as well.
pub fn read_large_cover(path: &Path) -> Option<Arc<Image>> {
    let mut meta = TrackMeta::default();
    meta.find_cover(path, read_tags(path).as_ref());
    meta.large_art
}

fn read_tags(path: &Path) -> Option<lofty::file::TaggedFile> {
    let probe = Probe::open(path).ok()?;
    let options = ParseOptions::new().read_properties(false);
    probe.options(options).read().ok()
}

/// The front cover if the file has one, else its first picture.
fn best_picture(file: &lofty::file::TaggedFile) -> Option<&lofty::picture::Picture> {
    let pictures = || file.tags().iter().flat_map(lofty::tag::Tag::pictures);
    pictures()
        .find(|p| p.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures().next())
}

/// Thumbnails already made, so an album's tracks share one image (and one
/// folder scan). Keyed by a hash of the picture data, or by folder for
/// cover files. Bounded so long sessions don't retain images forever.
#[derive(Clone, PartialEq, Eq, Hash)]
enum ThumbKey {
    Picture(u64),
    Folder(PathBuf),
}

const MAX_THUMBS: usize = 512;
const MAX_COVERS: usize = 16;
const MAX_LARGE_COVERS: usize = 4;

#[derive(Default)]
struct ThumbCache {
    map: HashMap<ThumbKey, Option<(u64, Arc<Image>)>>,
    order: VecDeque<ThumbKey>,
}

impl ThumbCache {
    fn get(&self, key: &ThumbKey) -> Option<Option<(u64, Arc<Image>)>> {
        self.map.get(key).cloned()
    }

    fn insert(&mut self, key: ThumbKey, value: Option<(u64, Arc<Image>)>, max: usize) {
        if let Some(slot) = self.map.get_mut(&key) {
            *slot = value;
            return;
        }
        while self.map.len() >= max {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.map.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.map.insert(key, value);
    }

    fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }
}

#[derive(Default)]
struct BackdropCache {
    map: HashMap<u64, LyricsBackdrop>,
    order: VecDeque<u64>,
}

impl BackdropCache {
    fn get(&self, key: u64) -> Option<LyricsBackdrop> {
        self.map.get(&key).cloned()
    }

    fn insert(&mut self, key: u64, value: LyricsBackdrop, max: usize) {
        if let Some(slot) = self.map.get_mut(&key) {
            *slot = value;
            return;
        }
        while self.map.len() >= max {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.map.remove(&oldest);
        }
        self.order.push_back(key);
        self.map.insert(key, value);
    }

    fn clear(&mut self) {
        self.map.clear();
        self.order.clear();
    }
}

static THUMBS: LazyLock<Mutex<ThumbCache>> = LazyLock::new(Default::default);
static COVERS: LazyLock<Mutex<ThumbCache>> = LazyLock::new(Default::default);
static LARGE_COVERS: LazyLock<Mutex<ThumbCache>> = LazyLock::new(Default::default);
static BACKDROPS: LazyLock<Mutex<BackdropCache>> = LazyLock::new(Default::default);

/// Drop cached thumbnails (e.g. on manual rescan) so memory is reclaimed
/// and newly added folder covers are picked up.
pub fn clear_thumb_cache() {
    THUMBS.lock().unwrap().clear();
    COVERS.lock().unwrap().clear();
    LARGE_COVERS.lock().unwrap().clear();
    BACKDROPS.lock().unwrap().clear();
}

fn cached(
    key: ThumbKey,
    make: impl FnOnce() -> Option<(u64, Arc<Image>)>,
) -> Option<(u64, Arc<Image>)> {
    if let Some(hit) = THUMBS.lock().unwrap().get(&key) {
        return hit;
    }
    let thumb = make();
    let mut thumbs = THUMBS.lock().unwrap();
    // Another thread may have made the same one meanwhile: share that.
    if let Some(hit) = thumbs.get(&key).filter(Option::is_some) {
        return hit;
    }
    thumbs.insert(key, thumb.clone(), MAX_THUMBS);
    thumb
}

/// Directory holding persisted thumbnails (`%APPDATA%\V.IV Player\thumbs-320\`).
fn thumbs_dir() -> Option<PathBuf> {
    Some(crate::storage::app_data_dir()?.join(THUMB_CACHE_DIR))
}

fn disk_thumb_path(hash: u64, ext: &str) -> Option<PathBuf> {
    Some(thumbs_dir()?.join(format!("{hash:016x}.{ext}")))
}

fn read_disk_thumb(hash: u64) -> Option<Arc<Image>> {
    if let Some(path) = disk_thumb_path(hash, "jpg")
        && let Ok(bytes) = std::fs::read(path)
    {
        return Some(Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes)));
    }
    if let Some(path) = disk_thumb_path(hash, PNG_THUMB)
        && let Ok(bytes) = std::fs::read(path)
    {
        return Some(Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
    }
    None
}

/// Load a previously saved thumbnail straight from the disk cache without
/// touching the original audio file or decoding/resizing pixels.
pub fn load_disk_thumb(hash: u64) -> Option<Arc<Image>> {
    let key = ThumbKey::Picture(hash);
    let made = THUMBS.lock().unwrap().get(&key).flatten();
    if let Some((_, img)) = made {
        return Some(img);
    }
    // One that's missing isn't remembered as such: it can still be made from
    // the song's own picture.
    let img = read_disk_thumb(hash)?;
    cached(key, || Some((hash, img))).map(|(_, img)| img)
}

fn save_disk_thumb(hash: u64, img: &Image) {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let ext = match img.format {
        ImageFormat::Png => PNG_THUMB,
        _ => "jpg",
    };
    let Some(path) = disk_thumb_path(hash, ext) else {
        return;
    };
    if path.exists() {
        return;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let seq = TMP_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
    let pid = std::process::id();
    let tmp = path.with_file_name(format!("{hash:016x}.{pid}.{seq}.tmp"));
    if std::fs::write(&tmp, &img.bytes).is_ok() && std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Remove orphaned thumbnail files on disk that no library track references.
pub fn prune_disk_thumbs(live_keys: &HashSet<u64>) {
    if let Some(base) = crate::storage::app_data_dir() {
        for legacy in LEGACY_THUMB_DIRS {
            let _ = std::fs::remove_dir_all(base.join(legacy));
        }
    }
    let Some(dir) = thumbs_dir() else { return };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("jpg" | "png")
        ) {
            continue;
        }
        let name = path.file_name().and_then(|s| s.to_str());
        let keep = name
            .and_then(|name| name.split_once('.'))
            .filter(|(_, ext)| ["jpg", PNG_THUMB].contains(ext))
            .and_then(|(hash, _)| u64::from_str_radix(hash, 16).ok())
            .is_some_and(|h| live_keys.contains(&h));
        if !keep {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Deterministic 64-bit FNV-1a hash so disk thumbnail filenames stay stable
/// across Rust compiler upgrades.
pub(crate) fn hash_bytes(bytes: &[u8]) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut h = OFFSET;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(PRIME);
    }
    h
}

/// A small square thumbnail of encoded image bytes (cropped to fill),
/// persisted to the disk cache by content hash.
fn thumbnail_with_key(bytes: &[u8]) -> Option<(u64, Arc<Image>)> {
    let hash = hash_bytes(bytes);
    cached(ThumbKey::Picture(hash), || {
        if let Some(img) = read_disk_thumb(hash) {
            return Some((hash, img));
        }
        let img = make_thumbnail(bytes)?;
        save_disk_thumb(hash, &img);
        Some((hash, img))
    })
}

fn thumbnail(bytes: &[u8]) -> Option<Arc<Image>> {
    thumbnail_with_key(bytes).map(|(_, img)| img)
}

/// Downscaled Now Playing / Track Info cover art (256x256), shared by content
/// hash so switching between songs of an album reuses one GPU texture instead
/// of decoding a 30–60 MB full-res image every time.
fn cover_art_with_key(bytes: &[u8]) -> Option<(u64, Arc<Image>)> {
    let hash = hash_bytes(bytes);
    let key = ThumbKey::Picture(hash);
    if let Some(hit) = COVERS.lock().unwrap().get(&key) {
        return hit;
    }
    let img = if is_small_animated_gif(bytes) {
        Arc::new(Image::from_bytes(ImageFormat::Gif, bytes.to_vec()))
    } else {
        make_square_image(bytes, COVER_PX, 92)?
    };
    COVERS
        .lock()
        .unwrap()
        .insert(key, Some((hash, img.clone())), MAX_COVERS);
    Some((hash, img))
}

pub(crate) fn cover_art(bytes: &[u8]) -> Option<Arc<Image>> {
    cover_art_with_key(bytes).map(|(_, img)| img)
}

/// Pick the Lyrics background colors from a cover, or reuse them. Cached by
/// content hash so consecutive tracks from the same album share one backdrop
/// without triggering a crossfade.
fn lyrics_backdrop_for(hash: u64, cover: &Image) -> Option<LyricsBackdrop> {
    if let Some(hit) = BACKDROPS.lock().unwrap().get(hash) {
        return Some(hit);
    }
    let decoded = image::load_from_memory(&cover.bytes).ok()?;
    let backdrop = LyricsBackdrop::from_image(&decoded, hash);
    BACKDROPS
        .lock()
        .unwrap()
        .insert(hash, backdrop.clone(), MAX_COVERS);
    Some(backdrop)
}

/// Blocking: load the chosen part of an image file for a playlist's cover.
/// GIFs keep moving.
pub fn load_custom_cover(cover: &CustomCover) -> Option<Arc<Image>> {
    let bytes = std::fs::read(&cover.path).ok()?;
    if is_small_animated_gif(&bytes) {
        return if cover.crop.is_none() && cover.filter == ImageFilter::Smooth {
            Some(Arc::new(Image::from_bytes(ImageFormat::Gif, bytes)))
        } else {
            crop_gif(&bytes, cover)
        };
    }
    let cropped = crop_square(&decode_upright(&bytes)?, cover.crop)?;
    let scaled = scale_cover(&cropped, CUSTOM_COVER_PX, cover.filter);
    match cover.filter {
        ImageFilter::Smooth => encode_image(&scaled, 92),
        // JPEG would smear the pixels' edges.
        ImageFilter::Nearest => encode_png(&scaled.into_rgba8()),
    }
}

/// Scale a square to `px`, or with hard pixels, to a whole multiple of its
/// size that's at least that.
fn scale_cover(square: &DynamicImage, px: u32, filter: ImageFilter) -> DynamicImage {
    let side = square.width();
    match filter {
        ImageFilter::Smooth => scale::smooth(square, px, px),
        ImageFilter::Nearest => {
            let px = (side * px.div_ceil(side)).min(px * 2);
            square.resize_exact(px, px, FilterType::Nearest)
        }
    }
}

/// An image to crop.
pub struct CropSource {
    pub size: (u32, u32),
    pub full: RgbaImage,
    /// Smooth copies to show, with the length of their longer side. Largest first,
    /// each half the one before.
    pub previews: Vec<(u32, Arc<Image>)>,
}

/// Blocking: load an image file for the crop window.
pub fn load_crop_source(path: &Path) -> Option<CropSource> {
    let image = decode_upright(&std::fs::read(path).ok()?)?;
    let size = (image.width(), image.height());
    let full = image.to_rgba8();
    Some(CropSource {
        size,
        full,
        previews: previews_of(image)?,
    })
}

/// Where to find all of a cover.
pub enum CoverSource {
    /// In a song, or in its folder.
    Song(PathBuf),
    Chosen(CustomCover),
    /// The covers of four songs: the top left and right, then the bottom ones.
    Collage(Vec<PathBuf>),
}

/// A cover as sharp as it comes.
pub struct WholeCover {
    pub size: (u32, u32),
    /// See [`CropSource::previews`].
    pub previews: Vec<(u32, Arc<Image>)>,
}

/// Blocking: load a cover to look at closely.
pub fn load_whole_cover(source: &CoverSource) -> Option<WholeCover> {
    let image = match source {
        CoverSource::Song(path) => cover_of_song(path)?,
        CoverSource::Chosen(cover) => {
            let image = decode_upright(&std::fs::read(&cover.path).ok()?)?;
            let square = crop_square(&image, cover.crop)?;
            if cover.filter == ImageFilter::Nearest {
                let pixels = scale_cover(&square, LARGE_COVER_PX, cover.filter);
                let size = (pixels.width(), pixels.height());
                let previews = vec![(size.0, encode_png(&pixels.into_rgba8())?)];
                return Some(WholeCover { size, previews });
            }
            square
        }
        CoverSource::Collage(songs) => {
            const SIDE: u32 = 1024;
            let mut collage = RgbaImage::new(SIDE * 2, SIDE * 2);
            for (at, song) in (0..4).zip(songs) {
                let square = crop_square(&cover_of_song(song)?, None)?;
                let square = scale::smooth(&square, SIDE, SIDE).into_rgba8();
                let (x, y) = (at % 2 * SIDE, at / 2 * SIDE);
                image::imageops::replace(&mut collage, &square, x.into(), y.into());
            }
            collage.into()
        }
    };
    Some(WholeCover {
        size: (image.width(), image.height()),
        previews: previews_of(image)?,
    })
}

fn cover_of_song(path: &Path) -> Option<DynamicImage> {
    let tagged = read_tags(path);
    let own = tagged.as_ref().and_then(best_picture);
    own.and_then(|picture| decode_upright(picture.data()))
        .or_else(|| decode_upright(&std::fs::read(folder_cover_path(path)?).ok()?))
}

fn previews_of(mut image: DynamicImage) -> Option<Vec<(u32, Arc<Image>)>> {
    const LARGEST: u32 = 2048;
    const SMALLEST: u32 = 512;
    const ENLARGED: u32 = 1024;
    let mut longest = image.width().max(image.height());
    if image.width().min(image.height()) == 0 {
        return None;
    }
    let mut previews = Vec::new();
    if longest > LARGEST {
        longest = LARGEST;
        image = scale::smooth_within(&image, longest);
    } else if longest < ENLARGED {
        longest = ENLARGED;
        image = scale::smooth_within(&image, longest);
    }
    loop {
        previews.push((longest, encode_image(&image, 92)?));
        longest /= 2;
        if longest < SMALLEST {
            return Some(previews);
        }
        image = scale::smooth_within(&image, longest);
    }
}

/// Decode an image the way up its camera held it.
fn decode_upright(bytes: &[u8]) -> Option<DynamicImage> {
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format();
    let mut decoder = reader.ok()?.into_decoder().ok()?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    Some(image)
}

fn crop_square(full: &DynamicImage, crop: Option<CropSquare>) -> Option<DynamicImage> {
    let (w, h) = (full.width(), full.height());
    if w == 0 || h == 0 {
        return None;
    }
    let CropSquare { x, y, side } =
        crop.map_or_else(|| CropSquare::centered(w, h), |crop| crop.within(w, h));
    Some(full.crop_imm(x, y, side, side))
}

fn crop_gif(bytes: &[u8], cover: &CustomCover) -> Option<Arc<Image>> {
    let mut gif = Vec::new();
    let mut encoder = GifEncoder::new_with_speed(&mut gif, 10);
    encoder.set_repeat(Repeat::Infinite).ok()?;
    for frame in GifDecoder::new(Cursor::new(bytes)).ok()?.into_frames() {
        let frame = frame.ok()?;
        let delay = frame.delay();
        let part = crop_square(&frame.into_buffer().into(), cover.crop)?;
        let part = scale_cover(&part, COVER_PX, cover.filter);
        let part = image::Frame::from_parts(part.into_rgba8(), 0, 0, delay);
        encoder.encode_frame(part).ok()?;
    }
    drop(encoder);
    Some(Arc::new(Image::from_bytes(ImageFormat::Gif, gif)))
}

fn is_small_animated_gif(bytes: &[u8]) -> bool {
    const MAX_GIF_BYTES: usize = 4 * 1024 * 1024;
    if bytes.len() > MAX_GIF_BYTES || !bytes.starts_with(b"GIF8") {
        return false;
    }
    GifDecoder::new(Cursor::new(bytes))
        .ok()
        .is_some_and(|d| d.into_frames().take(2).count() > 1)
}

fn make_thumbnail(bytes: &[u8]) -> Option<Arc<Image>> {
    make_square_image(bytes, THUMB_PX, 90)
}

fn decode_square_crop(bytes: &[u8]) -> Option<image::DynamicImage> {
    let full = image::load_from_memory(bytes).ok()?;
    if full.width() == full.height() && full.width() > 0 {
        return Some(full);
    }
    crop_square(&full, None)
}

fn encode_square_resized(
    cropped: &image::DynamicImage,
    target_px: u32,
    jpeg_quality: u8,
) -> Option<Arc<Image>> {
    let side = cropped.width().min(cropped.height());
    let out_px = side.min(target_px);
    if side > out_px {
        encode_image(&scale::smooth(cropped, out_px, out_px), jpeg_quality)
    } else {
        encode_image(cropped, jpeg_quality)
    }
}

fn encode_png(rgba: &RgbaImage) -> Option<Arc<Image>> {
    let mut png = Vec::with_capacity(8192);
    PngEncoder::new(&mut png)
        .write_image(
            rgba.as_raw(),
            rgba.width(),
            rgba.height(),
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)))
}

fn encode_image(image: &DynamicImage, jpeg_quality: u8) -> Option<Arc<Image>> {
    let (width, height) = (image.width(), image.height());
    // Preserve transparency as PNG when the image actually uses alpha; otherwise
    // encode opaque covers as compact JPEG.
    if scale::is_see_through(image) {
        let mut rgba = image.to_rgba8();
        scale::color_around_edges(&mut rgba);
        return encode_png(&rgba);
    }

    let rgb = image.to_rgb8();
    let mut jpg = Vec::with_capacity(4096);
    JpegEncoder::new_with_quality(&mut jpg, jpeg_quality)
        .write_image(rgb.as_raw(), width, height, image::ExtendedColorType::Rgb8)
        .ok()?;
    Some(Arc::new(Image::from_bytes(ImageFormat::Jpeg, jpg)))
}

fn make_square_image(bytes: &[u8], target_px: u32, jpeg_quality: u8) -> Option<Arc<Image>> {
    let cropped = decode_square_crop(bytes)?;
    encode_square_resized(&cropped, target_px, jpeg_quality)
}

/// Thumbnail of the cover image in the track's folder, if any.
fn folder_thumb(track: &Path) -> Option<Arc<Image>> {
    folder_thumb_with_key(track).map(|(_, img)| img)
}

fn folder_thumb_with_key(track: &Path) -> Option<(u64, Arc<Image>)> {
    let dir = track.parent()?.to_path_buf();
    cached(ThumbKey::Folder(dir), || {
        let cover = folder_cover_path(track)?;
        let bytes = std::fs::read(cover).ok()?;
        thumbnail_with_key(&bytes)
    })
}

fn non_empty(value: Option<std::borrow::Cow<'_, str>>) -> Option<String> {
    value
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Look for a conventional cover image next to the track.
fn folder_cover_path(track: &Path) -> Option<PathBuf> {
    const NAMES: &[&str] = &["cover", "folder", "front", "album", "albumart"];
    const EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp", "tif", "tiff"];

    let dir = track.parent()?;
    let mut candidates: Vec<_> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let stem = p
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase);
            let ext = p
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase);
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
    candidates.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lofty::{
        config::WriteOptions,
        tag::{Tag, TagType},
    };

    #[test]
    fn names_the_codec_in_an_mp4() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/audio/testdata/alac.m4a");
        assert_eq!(mp4_codec_label(Path::new(path)), "ALAC (Lossless)");
    }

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
    fn thumbnails_are_small_squares_shared_between_tracks() {
        // A wide 900x600 picture, as a cover file would hold it.
        let mut bytes = Vec::new();
        image::RgbImage::from_pixel(900, 600, image::Rgb([200, 40, 40]))
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();

        // Looking for a saved one first doesn't keep it from being made.
        load_disk_thumb(hash_bytes(&bytes));
        let thumb = thumbnail(&bytes).expect("thumbnail");
        let decoded = image::load_from_memory(&thumb.bytes).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (THUMB_PX, THUMB_PX));
        // Same picture again (another track of the album): the same image.
        assert!(Arc::ptr_eq(&thumb, &thumbnail(&bytes).unwrap()));
        assert!(thumbnail(b"not an image").is_none());
    }

    #[test]
    fn untagged_or_missing_files_are_empty() {
        let tags = read_basic(Path::new("definitely/not/here.mp3"));
        assert!(tags.title.is_none() && tags.artist.is_none() && tags.duration.is_none());
        assert!(tags.thumb.is_none());
    }

    #[test]
    fn thumb_cache_evicts_oldest_entries_when_full() {
        let mut cache = ThumbCache::default();
        cache.insert(ThumbKey::Picture(1), None, 2);
        cache.insert(ThumbKey::Picture(2), None, 2);
        cache.insert(ThumbKey::Picture(3), None, 2);
        assert!(cache.get(&ThumbKey::Picture(1)).is_none());
        assert!(cache.get(&ThumbKey::Picture(2)).is_some());
        assert!(cache.get(&ThumbKey::Picture(3)).is_some());
    }

    #[test]
    fn custom_covers_show_the_chosen_part() {
        let dir = std::env::temp_dir().join(format!("viv-crop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Red on the left, blue on the right.
        let half = |x: u32| {
            if x < 60 {
                image::Rgba([255, 0, 0, 255])
            } else {
                image::Rgba([0, 0, 255, 255])
            }
        };
        let picture = image::RgbaImage::from_fn(120, 40, |x, _| half(x));
        let right = CropSquare {
            x: 70,
            y: 5,
            side: 30,
        };
        let is_blue = |cover: &Image, px: u32| {
            let image = image::load_from_memory(&cover.bytes).unwrap().to_rgb8();
            assert_eq!(image.dimensions(), (px, px));
            image.pixels().all(|p| p.0[2] > 230 && p.0[0] < 25)
        };
        let load = |path: &Path, crop, filter| {
            let path = path.to_path_buf();
            load_custom_cover(&CustomCover { path, crop, filter }).unwrap()
        };
        let (smooth, nearest) = (ImageFilter::Smooth, ImageFilter::Nearest);

        let png = dir.join("a.png");
        picture.save(&png).unwrap();
        assert!(is_blue(&load(&png, Some(right), smooth), 512));
        // Every pixel becomes 18 by 18.
        assert!(is_blue(&load(&png, Some(right), nearest), 540));
        // The middle has both colors, and nothing in between.
        let middle = image::load_from_memory(&load(&png, None, nearest).bytes).unwrap();
        for px in middle.to_rgba8().pixels() {
            assert!([half(0), half(119)].contains(px));
        }
        let source = load_crop_source(&png).unwrap();
        assert_eq!((source.size, source.previews.len()), ((120, 40), 2));

        let gif = dir.join("b.gif");
        let mut bytes = Vec::new();
        let mut encoder = GifEncoder::new(&mut bytes);
        for _ in 0..3 {
            encoder
                .encode_frame(image::Frame::new(picture.clone()))
                .unwrap();
        }
        drop(encoder);
        std::fs::write(&gif, &bytes).unwrap();
        let cropped = load(&gif, Some(right), smooth);
        let pixels = load(&gif, Some(right), nearest);
        let whole = load(&gif, None, smooth);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(is_blue(&cropped, 256) && is_small_animated_gif(&cropped.bytes));
        assert!(is_blue(&pixels, 270) && is_small_animated_gif(&pixels.bytes));
        assert_eq!(whole.bytes, bytes);
    }

    #[test]
    fn whole_covers_are_found_wherever_they_are() {
        let dir = std::env::temp_dir().join(format!("viv_whole_test_{}", std::process::id()));
        let song = |name: &str, color: [u8; 4], width: u32| {
            let folder = dir.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            let cover = RgbaImage::from_pixel(width, 60, image::Rgba(color));
            cover.save(folder.join("cover.png")).unwrap();
            let path = folder.join("song.wav");
            std::fs::write(&path, silent_wav()).unwrap();
            path
        };
        let red = song("a", [255, 0, 0, 255], 60);
        let blue = song("b", [0, 0, 255, 255], 90);
        let one = load_whole_cover(&CoverSource::Song(blue.clone())).unwrap();
        let songs = vec![red.clone(), blue.clone(), blue, red];
        let four = load_whole_cover(&CoverSource::Collage(songs)).unwrap();
        let pixels = load_whole_cover(&CoverSource::Chosen(CustomCover {
            path: dir.join("b").join("cover.png"),
            crop: None,
            filter: ImageFilter::Nearest,
        }));
        std::fs::remove_dir_all(&dir).ok();

        // All of it, not just a square.
        assert_eq!(one.size, (90, 60));
        assert_eq!(one.previews[0].0, 1024);
        assert_eq!(four.size, (2048, 2048));
        let drawn = image::load_from_memory(&four.previews[0].1.bytes).unwrap();
        let drawn = drawn.to_rgb8();
        let is_red = |x, y| drawn.get_pixel(x, y).0[0] > 200;
        assert!(is_red(500, 500) && is_red(1500, 1500));
        assert!(!is_red(1500, 500) && !is_red(500, 1500));
        assert_eq!(pixels.unwrap().size, (1020, 1020));
    }

    #[test]
    fn parses_four_digit_years_from_dates() {
        assert_eq!(parse_year("2024"), Some(2024));
        assert_eq!(parse_year("2019-11-08T00:00:00Z"), Some(2019));
        assert_eq!(parse_year("99"), None);
    }

    #[test]
    fn reads_full_track_info_properties() {
        let dir = std::env::temp_dir().join(format!("viv_info_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("info.wav");
        std::fs::write(&path, silent_wav()).unwrap();

        let info = read_info(&path);
        std::fs::remove_dir_all(&dir).ok();

        assert_eq!(info.codec, "WAV (PCM)");
        assert_eq!(info.sample_rate_hz, Some(8000));
        assert_eq!(info.channels, Some(1));
        assert_eq!(info.bit_depth, Some(16));
        assert!(info.file_size_bytes.is_some_and(|n| n > 16_000));
    }

    #[test]
    fn transparent_png_preserves_alpha_and_stable_hash() {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(64, 64, image::Rgba([40, 120, 220, 128]))
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();

        let img = make_square_image(&bytes, THUMB_PX, 85).expect("transparent thumb");
        assert_eq!(img.format, ImageFormat::Png);
        let decoded = image::load_from_memory(&img.bytes).unwrap().to_rgba8();
        assert_eq!(decoded.get_pixel(0, 0).0[3], 128);
        assert_eq!(hash_bytes(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(hash_bytes(b"foobar"), 0x8594_4171_f739_67e8);
    }
}
