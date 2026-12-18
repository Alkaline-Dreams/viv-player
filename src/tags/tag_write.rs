//! Reading every editable tag of a song and writing changes back.
//!
//! A save never touches the original until it is known to be good: the edit
//! is made on a copy in the same folder, the copy is read back and compared
//! with what was asked for, and only then does it replace the original in a
//! single rename. If anything goes wrong the original is left as it was.
//!
//! FLAC files are edited through their own Vorbis comments rather than
//! lofty's format-neutral tags, which rename some keys (TOTALTRACKS,
//! ORGANIZATION, ALBUM ARTIST) and hide the ones they don't know.

use std::{
    fs::File,
    io::{BufReader, Cursor, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context as _, Result, anyhow, bail};
use lofty::{
    config::{ParseOptions, WriteOptions},
    file::{FileType, TaggedFile},
    flac::FlacFile,
    ogg::{OggPictureStorage as _, tag::VorbisComments},
    picture::{MimeType, Picture, PictureInformation, PictureType},
    prelude::*,
    probe::Probe,
    tag::{ItemKey, ItemValue, Tag, TagItem},
};

use crate::tags::metadata::parse_year;

/// The tags that always get a labelled box in the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Title,
    Artist,
    AlbumArtist,
    Album,
    Year,
    Genre,
    Track,
    TrackTotal,
    Disc,
    DiscTotal,
    Composer,
    Label,
    Bpm,
    Comment,
}

impl Field {
    pub const ALL: [Field; 14] = [
        Field::Title,
        Field::Artist,
        Field::AlbumArtist,
        Field::Album,
        Field::Year,
        Field::Genre,
        Field::Composer,
        Field::Track,
        Field::TrackTotal,
        Field::Disc,
        Field::DiscTotal,
        Field::Label,
        Field::Bpm,
        Field::Comment,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Field::Title => "Title",
            Field::Artist => "Artist",
            Field::AlbumArtist => "Album artist",
            Field::Album => "Album",
            Field::Year => "Year or date",
            Field::Genre => "Genre",
            Field::Track => "Track",
            Field::TrackTotal => "Tracks in total",
            Field::Disc => "Disc",
            Field::DiscTotal => "Discs in total",
            Field::Composer => "Composer",
            Field::Label => "Label",
            Field::Bpm => "BPM",
            Field::Comment => "Comment",
        }
    }

    /// Fields that only hold a whole number.
    pub fn is_count(self) -> bool {
        matches!(
            self,
            Field::Track | Field::TrackTotal | Field::Disc | Field::DiscTotal
        )
    }

    /// Vorbis comment names for this field. A new one is written under the first.
    fn vorbis_keys(self) -> &'static [&'static str] {
        match self {
            Field::Title => &["TITLE"],
            Field::Artist => &["ARTIST"],
            Field::AlbumArtist => &["ALBUMARTIST", "ALBUM ARTIST"],
            Field::Album => &["ALBUM"],
            Field::Year => &["DATE", "YEAR"],
            Field::Genre => &["GENRE"],
            Field::Track => &["TRACKNUMBER"],
            Field::TrackTotal => &["TRACKTOTAL", "TOTALTRACKS"],
            Field::Disc => &["DISCNUMBER"],
            Field::DiscTotal => &["DISCTOTAL", "TOTALDISCS"],
            Field::Composer => &["COMPOSER"],
            Field::Label => &["LABEL", "ORGANIZATION"],
            Field::Bpm => &["BPM"],
            Field::Comment => &["COMMENT"],
        }
    }

    fn item_keys(self) -> &'static [ItemKey] {
        match self {
            Field::Title => &[ItemKey::TrackTitle],
            Field::Artist => &[ItemKey::TrackArtist],
            Field::AlbumArtist => &[ItemKey::AlbumArtist],
            Field::Album => &[ItemKey::AlbumTitle],
            Field::Year => &[ItemKey::RecordingDate, ItemKey::Year],
            Field::Genre => &[ItemKey::Genre],
            Field::Track => &[ItemKey::TrackNumber],
            Field::TrackTotal => &[ItemKey::TrackTotal],
            Field::Disc => &[ItemKey::DiscNumber],
            Field::DiscTotal => &[ItemKey::DiscTotal],
            Field::Composer => &[ItemKey::Composer],
            Field::Label => &[ItemKey::Label, ItemKey::Publisher],
            Field::Bpm => &[ItemKey::IntegerBpm, ItemKey::Bpm],
            Field::Comment => &[ItemKey::Comment],
        }
    }
}

/// Identifies one editable tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TagKey {
    Field(Field),
    /// Any other Vorbis comment, by its name in the file.
    Vorbis(String),
    /// Any other tag in the remaining formats.
    Item(ItemKey),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagValue {
    pub key: TagKey,
    pub label: String,
    /// On one line; repeated tags are joined with "; ".
    pub value: String,
}

#[derive(Clone, Debug, Default)]
pub struct TagSheet {
    /// Every [`Field`] in order, then whatever else the file has.
    pub values: Vec<TagValue>,
    /// Tags that don't fit a one-line box (lyrics, fingerprints).
    pub hidden: usize,
    /// Common tags the file could hold but doesn't yet, with their labels.
    pub addable: Vec<(TagKey, &'static str)>,
}

/// Tags offered for adding: label, Vorbis comment name, and generic key.
const ADDABLE: [(&str, &str, ItemKey); 12] = [
    ("Lyricist", "LYRICIST", ItemKey::Lyricist),
    ("Conductor", "CONDUCTOR", ItemKey::Conductor),
    ("Remixer", "REMIXER", ItemKey::Remixer),
    ("Producer", "PRODUCER", ItemKey::Producer),
    ("Subtitle", "SUBTITLE", ItemKey::TrackSubtitle),
    ("Grouping", "GROUPING", ItemKey::ContentGroup),
    ("Mood", "MOOD", ItemKey::Mood),
    (
        "Original date",
        "ORIGINALDATE",
        ItemKey::OriginalReleaseDate,
    ),
    ("Copyright", "COPYRIGHT", ItemKey::CopyrightMessage),
    ("Catalog number", "CATALOGNUMBER", ItemKey::CatalogNumber),
    ("Barcode", "BARCODE", ItemKey::Barcode),
    ("ISRC", "ISRC", ItemKey::Isrc),
];

pub type Edit = (TagKey, String);

/// Longest value offered for editing.
pub const MAX_VALUE_CHARS: usize = 1000;
const SEPARATOR: &str = "; ";

#[derive(Clone)]
pub struct Cover {
    pub data: Arc<Vec<u8>>,
    mime: MimeType,
}

#[derive(Clone, Default)]
pub enum ArtEdit {
    #[default]
    Keep,
    Set(Cover),
    Remove,
}

/// Covers are embedded untouched up to these limits, and shrunk above them.
const MAX_COVER_BYTES: usize = 8 * 1024 * 1024;
const MAX_COVER_SIDE: u32 = 3000;
const SHRUNK_COVER_SIDE: u32 = 1600;

/// Load an image file to embed. JPEG and PNG go in as they are; anything
/// else, or anything huge, becomes a JPEG.
pub fn load_cover(path: &Path) -> Result<Cover> {
    const MAX_FILE: u64 = 100 * 1024 * 1024;
    if std::fs::metadata(path)?.len() > MAX_FILE {
        bail!("That image is too large.");
    }
    cover_from_bytes(std::fs::read(path)?)
}

fn cover_from_bytes(data: Vec<u8>) -> Result<Cover> {
    let not_image = || anyhow!("That file isn't an image the player can read.");
    let format = image::guess_format(&data).map_err(|_| not_image())?;
    let decoded = image::load_from_memory(&data).map_err(|_| not_image())?;
    let mime = match format {
        image::ImageFormat::Jpeg => Some(MimeType::Jpeg),
        image::ImageFormat::Png => Some(MimeType::Png),
        _ => None,
    };
    let side = decoded.width().max(decoded.height());
    if let Some(mime) = mime
        && data.len() <= MAX_COVER_BYTES
        && side <= MAX_COVER_SIDE
    {
        return Ok(Cover {
            data: Arc::new(data),
            mime,
        });
    }
    let sized = if side > SHRUNK_COVER_SIDE {
        decoded.resize(
            SHRUNK_COVER_SIDE,
            SHRUNK_COVER_SIDE,
            image::imageops::FilterType::Lanczos3,
        )
    } else {
        decoded
    };
    let mut jpg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut Cursor::new(&mut jpg), 92)
        .encode_image(&sized.to_rgb8())?;
    Ok(Cover {
        data: Arc::new(jpg),
        mime: MimeType::Jpeg,
    })
}

// ---------- reading ----------

fn file_type(path: &Path) -> Result<FileType> {
    FileType::from_path(path).context("This file type doesn't support tags.")
}

fn read_flac(path: &Path, covers: bool) -> Result<FlacFile> {
    let mut file = BufReader::new(File::open(path)?);
    // Without conversions "3/12" and unusual keys come through untouched.
    let options = ParseOptions::new()
        .implicit_conversions(false)
        .read_cover_art(covers);
    Ok(FlacFile::read_from(&mut file, options)?)
}

/// `kind` comes from the original's name, as `path` may be the working copy.
fn read_other(path: &Path, kind: FileType, covers: bool) -> Result<TaggedFile> {
    let file = BufReader::new(File::open(path)?);
    Ok(Probe::with_file_type(file, kind)
        .options(ParseOptions::new().read_cover_art(covers))
        .read()?)
}

/// Blocking: every tag of a song, ready for editing.
pub fn load(path: &Path) -> Result<TagSheet> {
    load_as(path, file_type(path)?)
}

fn load_as(path: &Path, kind: FileType) -> Result<TagSheet> {
    if kind == FileType::Flac {
        let flac = read_flac(path, false)?;
        return Ok(vorbis_sheet(flac.vorbis_comments()));
    }
    let file = read_other(path, kind, false)?;
    let mut sheet = tag_sheet(file.primary_tag().or_else(|| file.first_tag()));
    let holds = file.primary_tag_type();
    sheet.addable = ADDABLE
        .iter()
        .filter(|(_, _, key)| key.map_key(holds).is_some())
        .map(|&(label, _, key)| (TagKey::Item(key), label))
        .filter(|(key, _)| !sheet.values.iter().any(|v| v.key == *key))
        .collect();
    Ok(sheet)
}

fn one_line(value: &str) -> String {
    value
        .replace("\r\n", " ")
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .to_string()
}

/// True for values that belong in a one-line box.
fn fits(values: &[&str]) -> bool {
    values.iter().all(|v| !v.trim().contains(['\n', '\r']))
        && values.iter().map(|v| v.chars().count()).sum::<usize>() <= MAX_VALUE_CHARS
}

fn add_extra(sheet: &mut TagSheet, key: TagKey, label: String, values: &[&str]) {
    if fits(values) {
        sheet.values.push(TagValue {
            key,
            label,
            value: one_line(&values.join(SEPARATOR)),
        });
    } else {
        sheet.hidden += 1;
    }
}

fn field_value(field: Field, value: String) -> TagValue {
    TagValue {
        key: TagKey::Field(field),
        label: field.label().to_string(),
        value,
    }
}

fn vorbis_sheet(tag: Option<&VorbisComments>) -> TagSheet {
    let mut sheet = TagSheet::default();
    let items: Vec<(&str, &str)> = tag.map(|t| t.items().collect()).unwrap_or_default();
    let values_of = |key: &str| -> Vec<&str> {
        items
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| *v)
            .collect()
    };
    let first = |keys: &[&str]| {
        keys.iter()
            .map(|k| values_of(k).join(SEPARATOR))
            .find(|v| !v.trim().is_empty())
            .unwrap_or_default()
    };
    for field in Field::ALL {
        let own = first(field.vorbis_keys());
        // "3/12" holds a number and a total in one tag.
        let value = match field {
            Field::Track | Field::Disc => own.split('/').next().unwrap_or_default().to_string(),
            Field::TrackTotal | Field::DiscTotal if own.is_empty() => {
                let number = if field == Field::TrackTotal {
                    Field::Track
                } else {
                    Field::Disc
                };
                first(number.vorbis_keys())
                    .split_once('/')
                    .map(|(_, total)| total.to_string())
                    .unwrap_or_default()
            }
            _ => own,
        };
        sheet.values.push(field_value(field, one_line(&value)));
    }

    let mut seen: Vec<String> = Vec::new();
    for (key, _) in &items {
        let upper = key.to_ascii_uppercase();
        let is_field = Field::ALL
            .iter()
            .any(|f| f.vorbis_keys().contains(&upper.as_str()));
        if is_field || seen.contains(&upper) {
            continue;
        }
        if matches!(upper.as_str(), "LYRICS" | "UNSYNCEDLYRICS") {
            sheet.hidden += 1;
        } else {
            add_extra(
                &mut sheet,
                TagKey::Vorbis(key.to_string()),
                readable(key),
                &values_of(key),
            );
        }
        seen.push(upper);
    }
    sheet.addable = ADDABLE
        .iter()
        .filter(|(_, name, _)| !seen.iter().any(|s| s == name))
        .map(|&(label, name, _)| (TagKey::Vorbis(name.to_string()), label))
        .collect();
    sheet
}

/// Text held under `key`, skipping entries another program labelled for its
/// own use (such as iTunes' volume data, which is stored as comments).
fn texts(tag: &Tag, key: ItemKey) -> Vec<&str> {
    tag.items()
        .filter(|i| i.key() == key && i.description().is_empty())
        .filter_map(|i| i.value().text())
        .collect()
}

fn tag_sheet(tag: Option<&Tag>) -> TagSheet {
    let mut sheet = TagSheet::default();
    for field in Field::ALL {
        let value = tag
            .and_then(|tag| {
                field
                    .item_keys()
                    .iter()
                    .map(|&k| texts(tag, k).join(SEPARATOR))
                    .find(|v| !v.trim().is_empty())
            })
            .unwrap_or_default();
        sheet.values.push(field_value(field, one_line(&value)));
    }
    let mut seen: Vec<ItemKey> = Vec::new();
    for item in tag.into_iter().flat_map(lofty::tag::Tag::items) {
        let key = item.key();
        let is_field = Field::ALL.iter().any(|f| f.item_keys().contains(&key));
        if is_field || seen.contains(&key) {
            continue;
        }
        seen.push(key);
        let values = texts(tag.unwrap(), key);
        if values.is_empty() {
            continue;
        }
        if matches!(
            key,
            ItemKey::Lyrics | ItemKey::UnsyncLyrics | ItemKey::Popularimeter
        ) {
            sheet.hidden += 1;
        } else {
            add_extra(
                &mut sheet,
                TagKey::Item(key),
                spaced(&format!("{key:?}")),
                &values,
            );
        }
    }
    sheet
}

/// "ENCODER" -> "Encoder", "TRACK_MOOD" -> "Track mood". Short ones like
/// "BPM" and "ISRC" are left alone, as are names with their own capitals.
fn readable(key: &str) -> String {
    if key.len() < 5 || key.chars().any(char::is_lowercase) {
        return key.to_string();
    }
    let words = key.replace('_', " ").to_lowercase();
    let mut chars = words.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// "ReplayGainTrackGain" -> "Replay Gain Track Gain".
fn spaced(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 6);
    let mut prev_lower = false;
    for c in name.chars() {
        if c.is_uppercase() && prev_lower {
            out.push(' ');
        }
        prev_lower = c.is_lowercase();
        out.push(c);
    }
    out
}

// ---------- editing ----------

/// A repeated tag stays repeated: "Rock; Jazz" goes back into two.
fn split_values(value: &str, was: usize) -> Vec<String> {
    if was > 1 {
        value
            .split(';')
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .collect()
    } else {
        vec![value.to_string()]
    }
}

/// Set `key` in place, keeping its spelling and position. Returns false if
/// the file has no such comment.
fn vorbis_replace(items: &mut Vec<(String, String)>, key: &str, value: &str) -> bool {
    let is_key = |k: &str| k.eq_ignore_ascii_case(key);
    let was = items.iter().filter(|(k, _)| is_key(k)).count();
    if was == 0 {
        return false;
    }
    let mut values = if value.is_empty() {
        Vec::new()
    } else {
        split_values(value, was)
    };
    let mut out = Vec::with_capacity(items.len());
    for (k, v) in items.drain(..) {
        if is_key(&k) {
            out.extend(values.drain(..).map(|v| (k.clone(), v)));
        } else {
            out.push((k, v));
        }
    }
    *items = out;
    true
}

fn vorbis_apply(items: &mut Vec<(String, String)>, edit: &Edit) {
    let (key, value) = (&edit.0, edit.1.trim());
    let field = match key {
        TagKey::Field(field) => *field,
        TagKey::Vorbis(key) => {
            if !vorbis_replace(items, key, value) && !value.is_empty() {
                items.push((key.clone(), value.to_string()));
            }
            return;
        }
        TagKey::Item(_) => return,
    };
    let combined = |items: &[(String, String)], number: Field| -> Option<(String, String)> {
        items
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(number.vorbis_keys()[0]))
            .and_then(|(_, v)| v.split_once('/'))
            .map(|(n, t)| (n.to_string(), t.to_string()))
    };
    let mut value = value.to_string();
    match field {
        Field::Track | Field::Disc => {
            if !value.is_empty()
                && let Some((_, total)) = combined(items, field)
            {
                value = format!("{value}/{total}");
            }
        }
        Field::TrackTotal | Field::DiscTotal => {
            let number = if field == Field::TrackTotal {
                Field::Track
            } else {
                Field::Disc
            };
            if let Some((n, _)) = combined(items, number) {
                vorbis_replace(items, number.vorbis_keys()[0], &n);
            }
        }
        _ => {}
    }
    let mut found = false;
    for key in field.vorbis_keys() {
        // A YEAR comment beside a full DATE only takes the year.
        let value = match parse_year(&value) {
            Some(year) if *key == "YEAR" => year.to_string(),
            _ => value.clone(),
        };
        found |= vorbis_replace(items, key, &value);
    }
    if !found && !value.is_empty() {
        items.push((field.vorbis_keys()[0].to_string(), value));
    }
}

/// Returns false if this kind of tag has nowhere to put the value.
fn tag_replace(tag: &mut Tag, key: ItemKey, value: &str) -> bool {
    let was = texts(tag, key).len();
    tag.retain(|i| i.key() != key || !i.description().is_empty());
    value.is_empty()
        || split_values(value, was)
            .into_iter()
            .all(|v| tag.push(TagItem::new(key, ItemValue::Text(v))))
}

fn tag_apply(tag: &mut Tag, edit: &Edit) {
    let value = edit.1.trim();
    let keys: &[ItemKey] = match &edit.0 {
        TagKey::Field(field) => field.item_keys(),
        TagKey::Item(key) => std::slice::from_ref(key),
        TagKey::Vorbis(_) => return,
    };
    let present: Vec<ItemKey> = keys
        .iter()
        .copied()
        .filter(|&k| !texts(tag, k).is_empty())
        .collect();
    if present.is_empty() {
        if !value.is_empty() {
            let _ = keys.iter().any(|&k| tag_replace(tag, k, value));
        }
    } else {
        for key in present {
            tag_replace(tag, key, value);
        }
    }
}

/// Pictures that a new cover replaces. Back covers, booklets and so on stay.
fn is_cover(kind: PictureType) -> bool {
    matches!(kind, PictureType::CoverFront | PictureType::Other)
}

fn picture(cover: &Cover) -> Picture {
    Picture::unchecked(cover.data.to_vec())
        .pic_type(PictureType::CoverFront)
        .mime_type(cover.mime.clone())
        .build()
}

// ---------- saving ----------

/// A finished, checked copy waiting to replace the original. Dropping it
/// without [`Prepared::commit`] deletes the copy.
pub struct Prepared {
    copy: PathBuf,
    original: PathBuf,
}

impl Drop for Prepared {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.copy);
    }
}

impl Prepared {
    /// Blocking: swap the copy in. Keeps trying for a moment, as a player
    /// that just closed the file may take a few milliseconds to let go.
    pub fn commit(self) -> Result<()> {
        let mut tries = 0;
        loop {
            match std::fs::rename(&self.copy, &self.original) {
                Ok(()) => return Ok(()),
                Err(_) if tries < 20 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(err) => {
                    return Err(err).context("The file is in use or can't be changed");
                }
            }
        }
    }
}

/// Blocking: make the edits on a copy of `path` and check the result.
pub fn prepare(path: &Path, edits: &[Edit], art: &ArtEdit) -> Result<Prepared> {
    let kind = file_type(path)?;
    if std::fs::metadata(path)?.permissions().readonly() {
        bail!("The file is marked read-only.");
    }
    let before = load_as(path, kind)?;

    // The added extension keeps library scans from picking the copy up.
    let mut name = path.file_name().context("not a file")?.to_os_string();
    name.push(".viv-tmp");
    let prepared = Prepared {
        copy: path.with_file_name(name),
        original: path.to_path_buf(),
    };
    std::fs::copy(path, &prepared.copy).context("Couldn't write to the song's folder")?;

    if kind == FileType::Flac {
        write_flac(&prepared.copy, edits, art)?;
    } else {
        write_other(&prepared.copy, kind, edits, art)?;
    }
    check(path, &prepared.copy, kind, &before, edits, art)?;
    Ok(prepared)
}

fn open_rw(path: &Path) -> Result<File> {
    Ok(File::options().read(true).write(true).open(path)?)
}

fn write_flac(path: &Path, edits: &[Edit], art: &ArtEdit) -> Result<()> {
    let mut flac = read_flac(path, true)?;
    if flac.vorbis_comments().is_none() {
        flac.set_vorbis_comments(VorbisComments::new());
    }
    let tag = flac.vorbis_comments_mut().context("no tag")?;
    let mut items: Vec<(String, String)> = tag.take_items().collect();
    for edit in edits {
        vorbis_apply(&mut items, edit);
    }
    for (key, value) in items {
        tag.push(key, value);
    }
    if !matches!(art, ArtEdit::Keep) {
        for kind in [PictureType::CoverFront, PictureType::Other] {
            // Usually picture blocks of their own, sometimes inside the comments.
            flac.remove_picture_type(kind);
            if let Some(tag) = flac.vorbis_comments_mut() {
                tag.remove_picture_type(kind);
            }
        }
    }
    if let ArtEdit::Set(cover) = art {
        let picture = picture(cover);
        let info = PictureInformation::from_picture(&picture).unwrap_or_default();
        flac.insert_picture(picture, Some(info))?;
    }
    flac.save_to(&mut open_rw(path)?, WriteOptions::default())?;
    Ok(())
}

fn write_other(path: &Path, kind: FileType, edits: &[Edit], art: &ArtEdit) -> Result<()> {
    let mut file = read_other(path, kind, true)?;
    let primary = file.primary_tag_type();
    if file.primary_tag().is_none() {
        let tag = match file.first_tag() {
            Some(other) => {
                let mut tag = other.clone();
                tag.re_map(primary);
                tag
            }
            None => Tag::new(primary),
        };
        file.insert_tag(tag);
    }
    // Older tags in the same file (ID3v1) get the edits too, where they fit.
    let kinds: Vec<_> = file.tags().iter().map(lofty::tag::Tag::tag_type).collect();
    for kind in kinds {
        let Some(tag) = file.tag_mut(kind) else {
            continue;
        };
        for edit in edits {
            tag_apply(tag, edit);
        }
        if !matches!(art, ArtEdit::Keep) {
            tag.remove_picture_type(PictureType::CoverFront);
            tag.remove_picture_type(PictureType::Other);
        }
        if kind == primary
            && let ArtEdit::Set(cover) = art
        {
            tag.push_picture(picture(cover));
        }
    }
    file.save_to(&mut open_rw(path)?, WriteOptions::default())?;
    Ok(())
}

// ---------- checking ----------

/// Values that mean the same once written ("03" and "3").
fn same_value(key: &TagKey, a: &str, b: &str) -> bool {
    if a.trim() == b.trim() {
        return true;
    }
    matches!(key, TagKey::Field(f) if f.is_count())
        && matches!((a.trim().parse::<u32>(), b.trim().parse::<u32>()), (Ok(a), Ok(b)) if a == b)
}

/// Compare the edited copy with the original: the edits took, every other
/// tag is as it was, and the audio is all there.
fn check(
    original: &Path,
    copy: &Path,
    kind: FileType,
    before: &TagSheet,
    edits: &[Edit],
    art: &ArtEdit,
) -> Result<()> {
    let after = load_as(copy, kind).context("The edited file couldn't be read back")?;
    let wanted = |v: &TagValue| {
        edits
            .iter()
            .rfind(|(k, _)| *k == v.key)
            .map_or_else(|| v.value.clone(), |(_, new)| one_line(new))
    };
    for tag in &before.values {
        let got = after
            .values
            .iter()
            .find(|v| v.key == tag.key)
            .map_or("", |v| v.value.as_str());
        if !same_value(&tag.key, &wanted(tag), got) {
            bail!(
                "This kind of file can't store that value for “{}”.",
                tag.label
            );
        }
    }
    for (key, value) in edits {
        let is_new = !before.values.iter().any(|v| v.key == *key);
        if is_new
            && !value.trim().is_empty()
            && !after
                .values
                .iter()
                .any(|v| v.key == *key && v.value == one_line(value))
        {
            bail!("This kind of file can't store one of the added tags.");
        }
    }
    if after.hidden != before.hidden {
        bail!("Saving would have lost some of the file's other tags.");
    }

    let (old_len, new_len) = if kind == FileType::Flac {
        (audio_len(original)?, audio_len(copy)?)
    } else {
        let len = |p: &Path| -> Result<u64> {
            Ok(read_other(p, kind, false)?
                .properties()
                .duration()
                .as_millis() as u64)
        };
        (len(original)?, len(copy)?)
    };
    // Outside FLAC this compares lengths in ms, which some formats estimate.
    let slack = if kind == FileType::Flac { 0 } else { 60 };
    if old_len.abs_diff(new_len) > slack {
        bail!("Saving would have changed the audio.");
    }

    let covers = |data: Vec<(PictureType, &[u8])>| -> bool {
        match art {
            ArtEdit::Keep => true,
            ArtEdit::Set(cover) => data
                .iter()
                .any(|(k, d)| is_cover(*k) && *d == cover.data.as_slice()),
            ArtEdit::Remove => !data.iter().any(|(k, _)| is_cover(*k)),
        }
    };
    let art_ok = match art {
        ArtEdit::Keep => true,
        _ if kind == FileType::Flac => {
            let flac = read_flac(copy, true)?;
            covers(
                flac.pictures()
                    .iter()
                    .map(|(p, _)| (p.pic_type(), p.data()))
                    .collect(),
            )
        }
        _ => {
            let file = read_other(copy, kind, true)?;
            covers(
                file.tags()
                    .iter()
                    .flat_map(lofty::tag::Tag::pictures)
                    .map(|p| (p.pic_type(), p.data()))
                    .collect(),
            )
        }
    };
    if !art_ok {
        bail!("This kind of file can't store cover art.");
    }
    Ok(())
}

/// Bytes of audio in a FLAC file: everything after its metadata blocks.
fn audio_len(path: &Path) -> Result<u64> {
    let mut file = BufReader::new(File::open(path)?);
    let total = file.seek(SeekFrom::End(0))?;
    Ok(total - audio_start(&mut file)?)
}

fn audio_start(file: &mut (impl Read + Seek)) -> Result<u64> {
    file.rewind()?;
    let mut head = [0u8; 10];
    file.read_exact(&mut head)?;
    let mut at = 0u64;
    if head.starts_with(b"ID3") {
        let size = head[6..10]
            .iter()
            .fold(0u64, |n, &b| (n << 7) | u64::from(b & 0x7f));
        at = 10 + size;
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut head[..4])?;
    }
    if &head[..4] != b"fLaC" {
        bail!("Not a FLAC file.");
    }
    at += 4;
    loop {
        file.seek(SeekFrom::Start(at))?;
        let mut block = [0u8; 4];
        file.read_exact(&mut block)?;
        at += 4 + u64::from(u32::from_be_bytes([0, block[1], block[2], block[3]]));
        if block[0] & 0x80 != 0 {
            return Ok(at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn edit(field: Field, value: &str) -> Edit {
        (TagKey::Field(field), value.to_string())
    }

    /// A smallest valid FLAC: stream info, then stand-in audio bytes.
    fn tiny_flac() -> Vec<u8> {
        let mut b = b"fLaC".to_vec();
        b.extend([0x80, 0, 0, 34]);
        b.extend(4096u16.to_be_bytes());
        b.extend(4096u16.to_be_bytes());
        b.extend([0; 6]);
        // 44.1 kHz, 2 channels, 16 bits, 44100 samples.
        let packed: u64 = (44_100 << 44) | (1 << 41) | (15 << 36) | 44_100;
        b.extend(packed.to_be_bytes());
        b.extend([0; 16]);
        b.extend((0..5000u32).map(|i| (i % 251) as u8));
        b
    }

    fn png(side: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbImage::from_pixel(side, side, image::Rgb([10, 200, 90]))
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("viv_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn value(sheet: &TagSheet, key: &TagKey) -> String {
        sheet
            .values
            .iter()
            .find(|v| v.key == *key)
            .map(|v| v.value.clone())
            .unwrap_or_default()
    }

    #[test]
    fn shouted_tag_names_are_calmed_down() {
        assert_eq!(readable("ENCODER"), "Encoder");
        assert_eq!(readable("TRACK_MOOD"), "Track mood");
        assert_eq!(readable("ISRC"), "ISRC");
        assert_eq!(readable("MusicBrainz Id"), "MusicBrainz Id");
    }

    #[test]
    fn edits_keep_key_spelling_order_and_synonyms() {
        let mut t = items(&[
            ("Album Artist", "Old"),
            ("TOTALTRACKS", "9"),
            ("WEIRD KEY", "stays"),
            ("YEAR", "2001"),
            ("DATE", "2001-02-03"),
        ]);
        vorbis_apply(&mut t, &edit(Field::AlbumArtist, "New"));
        vorbis_apply(&mut t, &edit(Field::TrackTotal, "10"));
        vorbis_apply(&mut t, &edit(Field::Year, "2020-05-06"));
        vorbis_apply(&mut t, &edit(Field::Title, "Added"));
        assert_eq!(
            t,
            items(&[
                ("Album Artist", "New"),
                ("TOTALTRACKS", "10"),
                ("WEIRD KEY", "stays"),
                ("YEAR", "2020"),
                ("DATE", "2020-05-06"),
                ("TITLE", "Added"),
            ])
        );
        vorbis_apply(&mut t, &edit(Field::Year, ""));
        assert!(!t.iter().any(|(k, _)| k == "YEAR" || k == "DATE"));
    }

    #[test]
    fn repeated_tags_stay_repeated_and_single_ones_stay_single() {
        let mut t = items(&[("GENRE", "Rock"), ("ARTIST", "A"), ("GENRE", "Jazz")]);
        vorbis_apply(&mut t, &edit(Field::Genre, "Rock; Funk; Soul"));
        vorbis_apply(&mut t, &edit(Field::Artist, "A; B"));
        assert_eq!(
            t,
            items(&[
                ("GENRE", "Rock"),
                ("GENRE", "Funk"),
                ("GENRE", "Soul"),
                ("ARTIST", "A; B")
            ])
        );
    }

    #[test]
    fn combined_track_numbers_are_edited_in_halves() {
        let mut t = items(&[("TRACKNUMBER", "3/12")]);
        vorbis_apply(&mut t, &edit(Field::Track, "4"));
        assert_eq!(t, items(&[("TRACKNUMBER", "4/12")]));
        vorbis_apply(&mut t, &edit(Field::TrackTotal, "13"));
        assert_eq!(t, items(&[("TRACKNUMBER", "4"), ("TRACKTOTAL", "13")]));
    }

    #[test]
    fn flac_round_trip_changes_only_what_was_asked() {
        let dir = temp_dir("flac_edit");
        let path = dir.join("song.flac");
        std::fs::write(&path, tiny_flac()).unwrap();

        let cover = cover_from_bytes(png(8)).unwrap();
        let edits = [edit(Field::Title, "Héllo"), edit(Field::Track, "7")];
        prepare(&path, &edits, &ArtEdit::Set(cover.clone()))
            .unwrap()
            .commit()
            .unwrap();
        let sheet = load(&path).unwrap();
        assert_eq!(value(&sheet, &TagKey::Field(Field::Title)), "Héllo");
        assert_eq!(value(&sheet, &TagKey::Field(Field::Track)), "7");
        let (isrc, _) = sheet
            .addable
            .iter()
            .find(|(_, label)| *label == "ISRC")
            .unwrap()
            .clone();
        prepare(&path, &[(isrc.clone(), "QZ123".into())], &ArtEdit::Keep)
            .unwrap()
            .commit()
            .unwrap();
        let sheet = load(&path).unwrap();
        assert_eq!(value(&sheet, &isrc), "QZ123");
        assert!(!sheet.addable.iter().any(|(key, _)| *key == isrc));
        assert_eq!(
            read_flac(&path, true).unwrap().pictures()[0].0.data(),
            cover.data.as_slice()
        );

        // A second cover replaces the first, and can be taken out again.
        let other = cover_from_bytes(png(9)).unwrap();
        prepare(&path, &[], &ArtEdit::Set(other.clone()))
            .unwrap()
            .commit()
            .unwrap();
        let flac = read_flac(&path, true).unwrap();
        assert_eq!(flac.pictures().len(), 1);
        assert_eq!(flac.pictures()[0].0.data(), other.data.as_slice());
        prepare(&path, &[], &ArtEdit::Remove)
            .unwrap()
            .commit()
            .unwrap();
        assert!(read_flac(&path, true).unwrap().pictures().is_empty());

        // The audio bytes are exactly the originals.
        let bytes = std::fs::read(&path).unwrap();
        let start = audio_start(&mut Cursor::new(&bytes)).unwrap() as usize;
        let original = tiny_flac();
        assert_eq!(bytes[start..], original[original.len() - 5000..]);
        // No working copy is left behind.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_unused_copy_is_deleted_and_the_original_untouched() {
        let dir = temp_dir("flac_drop");
        let path = dir.join("song.flac");
        std::fs::write(&path, tiny_flac()).unwrap();
        drop(prepare(&path, &[edit(Field::Title, "x")], &ArtEdit::Keep).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), tiny_flac());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn covers_are_kept_converted_or_refused() {
        let small = png(16);
        assert_eq!(*cover_from_bytes(small.clone()).unwrap().data, small);
        let mut bmp = Vec::new();
        image::RgbImage::new(4, 4)
            .write_to(&mut Cursor::new(&mut bmp), image::ImageFormat::Bmp)
            .unwrap();
        let converted = cover_from_bytes(bmp).unwrap();
        assert_eq!(
            image::guess_format(&converted.data).unwrap(),
            image::ImageFormat::Jpeg
        );
        assert!(cover_from_bytes(b"definitely not an image".to_vec()).is_err());
    }

    /// Try every kind of edit on copies of real songs:
    /// `VIV_SONGS=<folder> cargo test real_songs -- --ignored --nocapture`.
    /// Files in the folder are changed, so it must hold copies.
    #[test]
    #[ignore = "needs a folder of copied songs"]
    fn real_songs_survive_editing() {
        use rodio::Source as _;
        let dir = std::env::var_os("VIV_SONGS").expect("set VIV_SONGS");
        let audio = |p: &Path| -> (u32, u64) {
            let d = rodio::Decoder::try_from(File::open(p).unwrap()).unwrap();
            let rate = d.sample_rate().get();
            let mut hash = 0xcbf2_9ce4_8422_2325u64;
            for s in d {
                hash = (hash ^ u64::from(s.to_bits())).wrapping_mul(0x100_0000_01b3);
            }
            (rate, hash)
        };
        let raw = |p: &Path| -> Vec<(String, String)> {
            match read_flac(p, false) {
                Ok(f) => f
                    .vorbis_comments()
                    .into_iter()
                    .flat_map(lofty::ogg::tag::VorbisComments::items)
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                Err(_) => Vec::new(),
            }
        };
        let cover = cover_from_bytes(png(64)).unwrap();
        let try_song = |path: PathBuf| -> bool {
            let name = path.file_name().unwrap().to_owned();
            let run = || -> Result<()> {
                let (sound, tags, before) = (audio(&path), raw(&path), load(&path)?);
                prepare(&path, &[], &ArtEdit::Set(cover.clone()))?.commit()?;
                anyhow::ensure!(raw(&path) == tags, "a cover-only save changed tags");
                // Change every tag there is, one save, then put them all back.
                let count = |v: &TagValue| matches!(v.key, TagKey::Field(f) if f.is_count());
                let titles: Vec<Edit> = before
                    .values
                    .iter()
                    .filter(|v| matches!(v.key, TagKey::Field(_)))
                    .map(|v| match v.key {
                        TagKey::Field(Field::Year) => (v.key.clone(), "1999".into()),
                        TagKey::Field(Field::Bpm) => (v.key.clone(), "121".into()),
                        _ if count(v) => (v.key.clone(), "11".into()),
                        _ => (v.key.clone(), "Tëst value".into()),
                    })
                    .collect();
                prepare(&path, &titles, &ArtEdit::Keep)?.commit()?;
                let back: Vec<Edit> = before
                    .values
                    .iter()
                    .map(|v| (v.key.clone(), v.value.clone()))
                    .collect();
                prepare(&path, &back, &ArtEdit::Remove)?.commit()?;
                // Every tag offered for adding really can be, and removed again.
                let mut adds: Vec<Edit> = load(&path)?
                    .addable
                    .into_iter()
                    .map(|(key, label)| {
                        (
                            key,
                            if label == "Original date" {
                                "1998"
                            } else {
                                "Added"
                            }
                            .into(),
                        )
                    })
                    .collect();
                prepare(&path, &adds, &ArtEdit::Keep)
                    .context("adding tags")?
                    .commit()?;
                adds.iter_mut().for_each(|(_, value)| value.clear());
                prepare(&path, &adds, &ArtEdit::Keep)
                    .context("removing added tags")?
                    .commit()?;
                anyhow::ensure!(audio(&path) == sound, "the decoded audio changed");
                Ok(())
            };
            let result = run();
            let run_ok = result.is_ok();
            match result {
                Ok(()) => println!("ok    {}", name.to_string_lossy()),
                Err(ref err) => println!("FAIL  {}: {err:#}", name.to_string_lossy()),
            }
            run_ok
        };
        let songs: Vec<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| file_type(p).is_ok())
            .collect();
        assert!(!songs.is_empty());
        let ok = std::thread::scope(|s| {
            let runs: Vec<_> = songs
                .iter()
                .map(|p| s.spawn(|| try_song(p.clone())))
                .collect();
            runs.into_iter().all(|r| r.join().unwrap_or(false))
        });
        assert!(ok, "some songs failed");
    }
}
