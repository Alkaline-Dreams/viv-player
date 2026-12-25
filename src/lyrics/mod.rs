//! Lyrics: LRC parsing and finding lyrics for a track.
//!
//! Sources, in order of preference (the first *synced* result wins; if none
//! is synced, the first plain result is used):
//!   1. `<track>.lrc` next to the audio file
//!   2. ID3v2 `SYLT` (synchronized lyrics) frames in MP3 files
//!   3. Lyrics tags (ID3 `USLT`, Vorbis `LYRICS`, MP4 `©lyr`, ...), which
//!      are parsed as LRC because many taggers store timestamped text there
//!   4. `<track>.txt` next to the audio file
//!
//! Lyrics picked from online before replace any of these that aren't synced, or
//! that don't say when each word is sung if the picked ones do.

pub mod anim;
pub mod backdrop;
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
mod gpu;
pub mod online;
pub mod pace;
pub mod swap;
pub mod sweep;
pub mod sync;
mod wipe;
mod words;

use std::{path::Path, time::Duration};

use lofty::{config::ParseOptions, file::TaggedFile, prelude::*, probe::Probe, tag::ItemKey};

#[cfg(all(test, windows))]
pub(crate) use wipe::tests::draw_text;
use words::TimedText;
pub use words::WordTimes;

#[derive(Clone, Debug, PartialEq)]
pub struct LyricLine {
    pub time: Duration,
    pub text: String,
    /// When each word is sung, if that's known.
    pub words: WordTimes,
}

/// How closely lyrics follow the song.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Detail {
    Plain,
    Lines,
    Words,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Lyrics {
    /// Timestamped lines, sorted by time.
    Synced(Vec<LyricLine>),
    /// Plain text, one entry per line (blank entries separate verses).
    Plain(Vec<String>),
}

impl Lyrics {
    /// Index of the line that should be highlighted at `position`.
    pub fn line_at(&self, position: Duration) -> Option<usize> {
        match self {
            Lyrics::Synced(lines) => lines.partition_point(|l| l.time <= position).checked_sub(1),
            Lyrics::Plain(_) => None,
        }
    }

    pub fn is_synced(&self) -> bool {
        matches!(self, Lyrics::Synced(_))
    }

    pub fn detail(&self) -> Detail {
        if self.has_words() {
            Detail::Words
        } else if self.is_synced() {
            Detail::Lines
        } else {
            Detail::Plain
        }
    }

    /// Some lines say when each word is sung.
    pub fn has_words(&self) -> bool {
        match self {
            Lyrics::Synced(lines) => lines.iter().any(|l| !l.words.is_empty()),
            Lyrics::Plain(_) => false,
        }
    }
}

pub struct LoadedLyrics {
    pub lyrics: Lyrics,
    /// Where they came from, for display ("Embedded", "song.lrc").
    pub source: String,
}

impl LoadedLyrics {
    pub fn is_online(&self) -> bool {
        self.source == online::SOURCE
    }

    /// "song.lrc", "LRCLIB, word-synced" or "Embedded, not synced".
    pub fn describe(&self) -> String {
        match self.lyrics.detail() {
            Detail::Words => format!("{}, word-synced", self.source),
            Detail::Lines => self.source.clone(),
            Detail::Plain => format!("{}, not synced", self.source),
        }
    }
}

/// Format `d` as an LRC timestamp `[mm:ss.xx]` (centisecond precision).
pub fn format_lrc_time(d: Duration) -> String {
    let total_cs = (d.as_millis() + 5) / 10;
    let cs = total_cs % 100;
    let total_secs = total_cs / 100;
    let secs = total_secs % 60;
    let mins = total_secs / 60;
    format!("[{mins:02}:{secs:02}.{cs:02}]")
}

/// Format `d` as `mm:ss.xx` (without brackets) for editor readouts.
pub fn format_precise_time(d: Duration) -> String {
    let total_cs = (d.as_millis() + 5) / 10;
    let cs = total_cs % 100;
    let total_secs = total_cs / 100;
    let secs = total_secs % 60;
    let mins = total_secs / 60;
    format!("{mins:02}:{secs:02}.{cs:02}")
}

/// Serialize synced lines to standard LRC text (sorted by timestamp). Known word
/// times go in as in `<00:01.20>Hello <00:01.80>world<00:02.10>`.
pub fn format_lrc(lines: &[LyricLine]) -> String {
    let mut sorted = lines.to_vec();
    sorted.sort_by_key(|l| l.time);
    let mut out = String::new();
    for line in sorted {
        out.push_str(&format_lrc_time(line.time));
        line.words.write(line.time, line.text.trim_end(), &mut out);
        out.push('\n');
    }
    out
}

/// Atomically write `<track>.lrc` next to `track_path`.
pub fn save_lrc(track_path: &Path, lines: &[LyricLine]) -> std::io::Result<std::path::PathBuf> {
    use std::io::Write as _;
    let lrc_path = track_path.with_extension("lrc");
    let text = format_lrc(lines);
    let tmp = lrc_path.with_extension(format!("lrc.{}.tmp", std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp, &lrc_path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(lrc_path)
}

/// Find lyrics for `path`. `tagged` is the already-parsed tag data, if any.
pub fn load(path: &Path, tagged: Option<&TaggedFile>) -> Option<LoadedLyrics> {
    let own = own(path, tagged);
    let synced = own.as_ref().is_some_and(|own| own.lyrics.is_synced());
    if synced && own.as_ref().is_some_and(|own| own.lyrics.has_words()) {
        return own;
    }
    online::saved(path)
        .filter(|saved| !synced || saved.lyrics.has_words())
        .or(own)
}

/// The lyrics that came with the song, leaving out those from online.
pub fn read_own(path: &Path) -> Option<LoadedLyrics> {
    let options = ParseOptions::new().read_properties(false);
    let tagged = Probe::open(path).and_then(|probe| probe.options(options).read());
    own(path, tagged.ok().as_ref())
}

fn own(path: &Path, tagged: Option<&TaggedFile>) -> Option<LoadedLyrics> {
    // Each source is only read if the ones before it didn't yield synced
    // lyrics, so the common case (an .lrc file) stays cheap.
    let sources: [&dyn Fn() -> Option<LoadedLyrics>; 4] = [
        &|| sidecar(path, "lrc"),
        &|| {
            read_sylt(path).map(|lyrics| LoadedLyrics {
                lyrics,
                source: "Embedded".into(),
            })
        },
        &|| {
            embedded_text(tagged?).and_then(|text| {
                Some(LoadedLyrics {
                    lyrics: parse(&text)?,
                    source: "Embedded".into(),
                })
            })
        },
        &|| sidecar(path, "txt"),
    ];

    let mut fallback = None;
    for source in sources {
        if let Some(found) = source() {
            if found.lyrics.is_synced() {
                return Some(found);
            }
            fallback.get_or_insert(found);
        }
    }
    fallback
}

fn sidecar(track: &Path, ext: &str) -> Option<LoadedLyrics> {
    let path = track.with_extension(ext);
    let bytes = std::fs::read(&path).ok()?;
    let text = decode_text(&bytes);
    let lyrics = if ext == "lrc" {
        parse(&text)?
    } else {
        plain(&text)?
    };
    Some(LoadedLyrics {
        lyrics,
        source: path.file_name()?.to_string_lossy().into_owned(),
    })
}

/// Decode a text file, honouring UTF-8/UTF-16 byte order marks.
pub(crate) fn decode_text(bytes: &[u8]) -> String {
    fn utf16(bytes: &[u8], le: bool) -> String {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| {
                if le {
                    u16::from_le_bytes(c)
                } else {
                    u16::from_be_bytes(c)
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    }
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn embedded_text(tagged: &TaggedFile) -> Option<String> {
    tagged.tags().iter().find_map(|tag| {
        tag.get_string(ItemKey::Lyrics)
            .or_else(|| tag.get_string(ItemKey::UnsyncLyrics))
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
    })
}

/// Read synchronized lyrics from an MP3's ID3v2 `SYLT` frame.
fn read_sylt(path: &Path) -> Option<Lyrics> {
    use lofty::{
        config::ParsingMode,
        id3::v2::{Frame, SyncTextContentType, SynchronizedTextFrame, TimestampFormat},
        mpeg::MpegFile,
    };

    let is_mp3 = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("mp3"));
    if !is_mp3 {
        return None;
    }

    let mut file = std::fs::File::open(path).ok()?;
    let mpeg = MpegFile::read_from(&mut file, ParseOptions::new().read_properties(false)).ok()?;
    let tag = mpeg.id3v2()?;

    for frame in tag {
        let Frame::Binary(binary) = frame else {
            continue;
        };
        if binary.id().as_str() != "SYLT" {
            continue;
        }
        let Ok(sylt) =
            SynchronizedTextFrame::parse(&binary.data, ParsingMode::BestAttempt, binary.flags())
        else {
            continue;
        };
        // Only millisecond timestamps can be mapped to playback time.
        if sylt.timestamp_format != TimestampFormat::MS
            || !matches!(
                sylt.content_type,
                SyncTextContentType::Lyrics | SyncTextContentType::Other
            )
        {
            continue;
        }
        if let Some(lyrics) = sylt_to_lyrics(&sylt.content) {
            return Some(lyrics);
        }
    }
    None
}

/// SYLT entries are either whole lines, or syllables where a leading
/// newline starts a new line (the ID3 spec's karaoke convention).
fn sylt_to_lyrics(entries: &[(u32, String)]) -> Option<Lyrics> {
    let karaoke = entries
        .iter()
        .skip(1)
        .any(|(_, t)| t.starts_with('\n') || t.starts_with('\r'));
    let mut lines: Vec<(Duration, TimedText)> = Vec::new();
    for (ms, text) in entries {
        let time = Duration::from_millis(u64::from(*ms));
        let starts_line = !karaoke || lines.is_empty() || text.starts_with(['\n', '\r']);
        if starts_line {
            lines.push((time, TimedText::default()));
        }
        if let Some((_, line)) = lines.last_mut() {
            if karaoke {
                line.mark(time);
            }
            line.push(text);
        }
    }
    let mut lines: Vec<_> = lines
        .into_iter()
        .map(|(time, line)| line.finish(time))
        .collect();
    lines.sort_by_key(|l| l.time);
    (!lines.is_empty()).then_some(Lyrics::Synced(lines))
}

/// Parse LRC text. Falls back to plain lyrics if there are no timestamps.
pub fn parse(text: &str) -> Option<Lyrics> {
    let mut raw_synced = Vec::new();
    let mut offset_ms: i64 = 0;

    for raw in text.lines() {
        let mut rest = raw.trim_start_matches('\u{feff}').trim();
        let mut times = Vec::new();

        // A line may start with several tags: [00:12.00][01:30.50]text
        while let Some(after) = rest.strip_prefix('[') {
            let Some(end) = after.find(']') else { break };
            let tag = &after[..end];
            if let Some(t) = parse_timestamp(tag) {
                times.push(t);
            } else if let Some((key, value)) = tag.split_once(':')
                && key.eq_ignore_ascii_case("offset")
            {
                if let Ok(parsed) = value.trim().parse::<i64>() {
                    offset_ms = parsed;
                }
            } else if !is_metadata_tag(tag) {
                // Not an LRC tag at all, e.g. "[Chorus]": keep it as text.
                break;
            }
            rest = after[end + 1..].trim_start();
        }

        if times.is_empty() {
            continue;
        }
        let line = TimedText::from_lrc(rest).finish(times[0]);
        let repeated = times.len() > 1;
        for time in times {
            let mut line = LyricLine {
                time,
                ..line.clone()
            };
            if repeated {
                // They're for one of the times, and it doesn't say which.
                line.words = WordTimes::default();
            }
            raw_synced.push(line);
        }
    }

    if raw_synced.is_empty() {
        return plain(text);
    }
    let mut synced: Vec<LyricLine> = raw_synced
        .into_iter()
        .map(|line| LyricLine {
            time: apply_offset(line.time, offset_ms),
            ..line
        })
        .collect();
    synced.sort_by_key(|l| l.time);
    Some(Lyrics::Synced(synced))
}

fn plain(text: &str) -> Option<Lyrics> {
    let lines: Vec<String> = text
        .lines()
        .map(|l| l.trim_start_matches('\u{feff}').trim().to_string())
        .collect();
    let start = lines.iter().position(|l| !l.is_empty())?;
    let end = lines.iter().rposition(|l| !l.is_empty())?;
    Some(Lyrics::Plain(lines[start..=end].to_vec()))
}

/// `mm:ss`, `mm:ss.xx`, `mm:ss.xxx` or `mm:ss:xx`.
fn parse_timestamp(tag: &str) -> Option<Duration> {
    let (min, rest) = tag.split_once(':')?;
    let (sec, frac) = match rest.find(['.', ':']) {
        Some(i) => (&rest[..i], Some(&rest[i + 1..])),
        None => (rest, None),
    };
    let all_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !all_digits(min) || !all_digits(sec) {
        return None;
    }
    let min_ms = min.parse::<u64>().ok()?.checked_mul(60_000)?;
    let sec_ms = sec.parse::<u64>().ok()?.checked_mul(1000)?;
    let mut ms = min_ms.checked_add(sec_ms)?;
    if let Some(frac) = frac {
        if !all_digits(frac) {
            return None;
        }
        // Scale to milliseconds: ".5" -> 500, ".05" -> 50, ".123456" -> 123.
        let digits: String = frac.chars().chain("000".chars()).take(3).collect();
        ms = ms.checked_add(digits.parse::<u64>().ok()?)?;
    }
    Some(Duration::from_millis(ms))
}

fn is_metadata_tag(tag: &str) -> bool {
    match tag.split_once(':') {
        Some((key, _)) => {
            !key.is_empty() && key.len() <= 8 && key.chars().all(|c| c.is_ascii_alphabetic())
        }
        None => false,
    }
}

/// A positive LRC offset makes lyrics appear earlier.
fn apply_offset(t: Duration, offset_ms: i64) -> Duration {
    let shifted = (t.as_millis() as i128 - i128::from(offset_ms)).clamp(0, u64::MAX as i128);
    Duration::from_millis(shifted as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn parses_basic_lrc() {
        let lrc = "[ti:Song]\n[ar:Artist]\n[00:01.50]First\n[00:03.00]Second\n";
        let Some(Lyrics::Synced(lines)) = parse(lrc) else {
            panic!("expected synced")
        };
        assert_eq!(lines.len(), 2);
        assert_eq!(
            lines[0],
            LyricLine {
                time: ms(1500),
                text: "First".into(),
                words: WordTimes::default(),
            }
        );
        assert_eq!(lines[1].time, ms(3000));
    }

    #[test]
    fn handles_repeated_timestamps_and_sorting() {
        let lrc = "[00:10.00][00:30.00]Chorus\n[00:20.00]Verse";
        let Some(Lyrics::Synced(lines)) = parse(lrc) else {
            panic!()
        };
        let texts: Vec<_> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["Chorus", "Verse", "Chorus"]);
    }

    #[test]
    fn timestamp_formats() {
        assert_eq!(parse_timestamp("01:02"), Some(ms(62_000)));
        assert_eq!(parse_timestamp("01:02.5"), Some(ms(62_500)));
        assert_eq!(parse_timestamp("01:02.05"), Some(ms(62_050)));
        assert_eq!(parse_timestamp("01:02.123"), Some(ms(62_123)));
        assert_eq!(parse_timestamp("01:02:34"), Some(ms(62_340)));
        assert_eq!(parse_timestamp("ar:Someone"), None);
    }

    #[test]
    fn offset_and_word_timings() {
        let lrc = "[offset:500]\n[00:02.00]<00:02.00>Hello <00:02.50>world";
        let Some(Lyrics::Synced(lines)) = parse(lrc) else {
            panic!()
        };
        assert_eq!(lines[0].time, ms(1500));
        assert_eq!(lines[0].text, "Hello world");
        // The words move with their line.
        assert_eq!(lines[0].words.starts[1].after, ms(500));

        // Offset tag at the bottom or uppercase still applies to every line.
        let lrc = "[00:02.00]Line\n[OFFSET:+250]";
        let Some(Lyrics::Synced(lines)) = parse(lrc) else {
            panic!()
        };
        assert_eq!(lines[0].time, ms(1750));
    }

    #[test]
    fn rejects_overflowing_timestamps() {
        assert_eq!(parse_timestamp("9999999999999999:00"), None);
        assert_eq!(parse_timestamp("00:99999999999999999"), None);
    }

    #[test]
    fn plain_text_fallback() {
        let text = "\n\nLine one\n\nLine two\n\n";
        assert_eq!(
            parse(text),
            Some(Lyrics::Plain(vec![
                "Line one".into(),
                "".into(),
                "Line two".into()
            ]))
        );
        // Section labels in brackets are not timestamps.
        assert!(matches!(parse("[Chorus]\nLa la"), Some(Lyrics::Plain(_))));
    }

    #[test]
    fn line_at_position() {
        let Some(lyrics) = parse("[00:01.00]A\n[00:05.00]B") else {
            panic!()
        };
        assert_eq!(lyrics.line_at(ms(500)), None);
        assert_eq!(lyrics.line_at(ms(1000)), Some(0));
        assert_eq!(lyrics.line_at(ms(4999)), Some(0));
        assert_eq!(lyrics.line_at(ms(9000)), Some(1));
    }

    #[test]
    fn sylt_lines_and_karaoke() {
        let lines = [(1000, "Hello".to_string()), (2000, "World".to_string())];
        let Some(Lyrics::Synced(l)) = sylt_to_lyrics(&lines) else {
            panic!()
        };
        assert_eq!(l.len(), 2);

        let karaoke = [
            (1000, "Hel".to_string()),
            (1200, "lo".to_string()),
            (2000, "\nWor".to_string()),
            (2200, "ld".to_string()),
        ];
        let Some(Lyrics::Synced(k)) = sylt_to_lyrics(&karaoke) else {
            panic!()
        };
        let texts: Vec<_> = k.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["Hello", "World"]);
        assert_eq!(k[1].time, ms(2000));
        // It says when each syllable is sung.
        assert_eq!(k[0].words.starts[1].at, 3);
        assert_eq!(k[0].words.starts[1].after, ms(200));
    }

    #[test]
    fn decodes_utf16_bom() {
        let mut bytes = vec![0xFF, 0xFE];
        for u in "[00:01.00]Hi".encode_utf16() {
            bytes.extend(u.to_le_bytes());
        }
        assert_eq!(decode_text(&bytes), "[00:01.00]Hi");
    }

    #[test]
    fn format_lrc_round_trips_through_parse() {
        let input = vec![
            LyricLine {
                time: ms(65_430),
                text: "Second line".into(),
                words: WordTimes::default(),
            },
            LyricLine {
                time: ms(12_050),
                text: "First line".into(),
                words: WordTimes::default(),
            },
            LyricLine {
                time: ms(90_000),
                text: String::new(),
                words: WordTimes::default(),
            },
        ];
        let text = format_lrc(&input);
        assert_eq!(
            text,
            "[00:12.05]First line\n[01:05.43]Second line\n[01:30.00]\n"
        );
        let Some(Lyrics::Synced(parsed)) = parse(&text) else {
            panic!("expected synced lyrics");
        };
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].time, ms(12_050));
        assert_eq!(parsed[0].text, "First line");
        assert_eq!(parsed[1].time, ms(65_430));
        assert_eq!(parsed[2].time, ms(90_000));
        assert_eq!(parsed[2].text, "");
    }
}
