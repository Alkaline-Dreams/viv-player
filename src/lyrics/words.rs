//! When each word of a line is sung.

use std::time::Duration;

use serde::Deserialize;

use super::{LyricLine, format_lrc, format_precise_time, parse_timestamp};

/// The times in one line. Empty if only the line's own is known.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WordTimes {
    /// In order. Usually words, but they can be syllables.
    pub starts: Vec<Word>,
    /// When the last one ends, from the line's start.
    pub end: Option<Duration>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Word {
    /// Where it is in the line's text, in bytes.
    pub at: usize,
    /// When it's sung, from the line's start. So it stays right when the line is
    /// moved.
    pub after: Duration,
}

impl WordTimes {
    pub fn is_empty(&self) -> bool {
        self.starts.is_empty()
    }

    /// Add `text` with these times to `out`, as [`TimedText::from_lrc`] reads it.
    pub(super) fn write(&self, line: Duration, text: &str, out: &mut String) {
        let tag = |after: Duration| format!("<{}>", format_precise_time(line + after));
        let mut written = 0;
        for word in &self.starts {
            let Some(before) = text.get(written..word.at) else {
                break;
            };
            out.push_str(before);
            out.push_str(&tag(word.after));
            written = word.at;
        }
        out.push_str(&text[written..]);
        if let Some(end) = self.end {
            out.push_str(&tag(end));
        }
    }
}

/// A line being put together from pieces of text and the times between them.
/// Runs of spaces become one.
#[derive(Default)]
pub struct TimedText {
    text: String,
    starts: Vec<(usize, Duration)>,
    /// Applies to the next letter.
    mark: Option<Duration>,
    space: bool,
}

impl TimedText {
    /// Read the rest of an LRC line, which may have word times (enhanced LRC):
    /// `<00:01.20>Hello <00:01.80>world`.
    pub fn from_lrc(mut rest: &str) -> Self {
        let mut line = Self::default();
        while let Some(start) = rest.find('<') {
            let tag = rest[start..].find('>').and_then(|len| {
                let time = parse_timestamp(&rest[start + 1..start + len])?;
                Some((time, start + len + 1))
            });
            if let Some((time, end)) = tag {
                line.push(&rest[..start]);
                line.mark(time);
                rest = &rest[end..];
            } else {
                line.push(&rest[..=start]);
                rest = &rest[start + 1..];
            }
        }
        line.push(rest);
        line
    }

    /// What comes next is sung at `time`.
    pub fn mark(&mut self, time: Duration) {
        self.mark = Some(time);
    }

    pub fn push(&mut self, text: &str) {
        for c in text.chars() {
            if c.is_whitespace() {
                self.space = true;
                continue;
            }
            if self.space && !self.text.is_empty() {
                self.text.push(' ');
            }
            self.space = false;
            if let Some(time) = self.mark.take() {
                self.starts.push((self.text.len(), time));
            }
            self.text.push(c);
        }
    }

    /// The line, which starts at `time`. Word times that make no sense, or say
    /// nothing new, are left out.
    pub fn finish(self, time: Duration) -> LyricLine {
        let last = self.starts.last().map(|(_, t)| *t);
        // One with no text after it.
        let end = self.mark.filter(|end| last.is_some_and(|last| *end > last));
        let in_order = self.starts.is_sorted_by_key(|(_, t)| *t);
        let known = in_order && (self.starts.len() > 1 || end.is_some());
        let words = if known {
            WordTimes {
                starts: self
                    .starts
                    .into_iter()
                    .map(|(at, t)| Word {
                        at,
                        after: t.saturating_sub(time),
                    })
                    .collect(),
                end: end.map(|end| end.saturating_sub(time)),
            }
        } else {
            WordTimes::default()
        };
        LyricLine {
            time,
            text: self.text,
            words,
        }
    }
}

/// The parts used of a lyricsfile, LRCLIB's format for lyrics with word times. It's
/// YAML.
#[derive(Deserialize)]
struct LyricsFile {
    #[serde(default)]
    lines: Vec<FileLine>,
}

#[derive(Deserialize)]
struct FileLine {
    #[serde(default)]
    text: String,
    start_ms: u64,
    end_ms: Option<u64>,
    #[serde(default)]
    words: Vec<FileWord>,
}

#[derive(Deserialize)]
struct FileWord {
    text: String,
    start_ms: u64,
}

/// A lyricsfile as LRC text, if it says when words are sung.
pub fn lrc_from_lyricsfile(yaml: &str) -> Option<String> {
    let file: LyricsFile = serde_saphyr::from_str(yaml).ok()?;
    let lines: Vec<LyricLine> = file
        .lines
        .into_iter()
        .map(|from| {
            let mut line = TimedText::default();
            for word in &from.words {
                line.mark(Duration::from_millis(word.start_ms));
                line.push(&word.text);
            }
            if from.words.is_empty() {
                line.push(&from.text);
            } else if let Some(end) = from.end_ms {
                line.mark(Duration::from_millis(end));
            }
            line.finish(Duration::from_millis(from.start_ms))
        })
        .collect();
    lines
        .iter()
        .any(|l| !l.words.is_empty())
        .then(|| format_lrc(&lines))
}

#[cfg(test)]
mod tests {
    use super::{
        super::{Lyrics, parse},
        *,
    };

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn only_line(text: &str) -> LyricLine {
        match parse(text) {
            Some(Lyrics::Synced(mut lines)) if lines.len() == 1 => lines.remove(0),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn reads_word_times_and_writes_them_back() {
        let text = "[00:01.00]<00:01.20>Hello  <00:01.80>wor<00:02.00>ld<00:02.50>\n";
        let line = only_line(text);
        assert_eq!(line.text, "Hello world");
        let word = |at, after| Word {
            at,
            after: ms(after),
        };
        assert_eq!(
            line.words.starts,
            [word(0, 200), word(6, 800), word(9, 1000)]
        );
        assert_eq!(line.words.end, Some(ms(1500)));
        assert_eq!(only_line(&format_lrc(std::slice::from_ref(&line))), line);

        // They move along with the line.
        let moved = LyricLine {
            time: ms(11_000),
            ..line.clone()
        };
        let moved = only_line(&format_lrc(&[moved]));
        assert_eq!((moved.time, moved.words), (ms(11_000), line.words));
    }

    #[test]
    fn reads_a_lyricsfile() {
        let yaml = "version: '1.0'
metadata:
  title: 'A: B'
lines:
- text: Don't 'go'
  start_ms: 1000
  end_ms: 2500
  words:
  - text: 'Don''t '
    start_ms: 1000
  - text: '''go'''
    start_ms: 1500
- text: 'No'
  start_ms: 4000
plain: |
  Don't 'go'
";
        assert_eq!(
            lrc_from_lyricsfile(yaml).as_deref(),
            Some("[00:01.00]<00:01.00>Don't <00:01.50>'go'<00:02.50>\n[00:04.00]No\n")
        );
        let without = "lines:\n- text: Words\n  start_ms: 1000\n";
        assert_eq!(lrc_from_lyricsfile(without), None);
        assert_eq!(lrc_from_lyricsfile("lines: ["), None);
    }

    #[test]
    fn leaves_out_times_that_say_nothing() {
        for text in [
            "[00:01.00]Hello world",
            "[00:01.00]<00:01.00>Hello world",
            "[00:01.00]Hello world<00:02.00>",
            "[00:01.00]<00:03.00>Hello <00:02.00>world",
        ] {
            let line = only_line(text);
            assert_eq!(line.text, "Hello world");
            assert!(line.words.is_empty(), "{text}");
        }
        assert_eq!(only_line("[00:01.00]I <3 you").text, "I <3 you");
        // A single word that says how long it is does.
        assert!(
            !only_line("[00:01.00]<00:01.00>Hey<00:02.00>")
                .words
                .is_empty()
        );
        // Which of these the word times are for is anyone's guess.
        let Some(Lyrics::Synced(lines)) = parse("[00:01.00][00:09.00]<00:01.00>La <00:02.00>la")
        else {
            panic!()
        };
        assert!(lines.len() == 2 && lines.iter().all(|l| l.words.is_empty()));
    }
}
