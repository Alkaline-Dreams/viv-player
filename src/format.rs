//! Turning values into text for the screen.

use std::time::Duration;

pub(crate) fn format_time(d: Duration) -> String {
    let secs = d.as_secs();
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

pub(crate) fn format_duration_long(d: Duration) -> String {
    let mins = (d.as_secs() + 30) / 60;
    if mins >= 60 {
        let h = mins / 60;
        let m = mins % 60;
        if m == 0 {
            format!("{h} hr")
        } else {
            format!("{h} hr {m} min")
        }
    } else {
        format!("{} min", mins.max(1))
    }
}

/// "1 song", "12 songs".
pub(crate) fn format_count(n: usize, noun: &str) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("{n} {noun}{s}")
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.;
    const MB: f64 = KB * 1024.;
    const GB: f64 = MB * 1024.;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_time_supports_hours() {
        assert_eq!(format_time(Duration::from_secs(65)), "1:05");
        assert_eq!(format_time(Duration::from_secs(3665)), "1:01:05");
    }

    #[test]
    fn counts_are_singular_only_for_one() {
        assert_eq!(format_count(0, "song"), "0 songs");
        assert_eq!(format_count(1, "song"), "1 song");
        assert_eq!(format_count(2, "album"), "2 albums");
    }
}
