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
        let h = format_number((mins / 60) as usize);
        let m = mins % 60;
        // Next to a thousand hours, minutes don't matter.
        if m == 0 || mins >= 60_000 {
            format!("{h} hr")
        } else {
            format!("{h} hr {m} min")
        }
    } else {
        format!("{} min", mins.max(1))
    }
}

/// How long ago something was: "5 min ago", "2 weeks ago".
pub(crate) fn format_ago(d: Duration) -> String {
    let minutes = (d.as_secs() / 60) as usize;
    let days = minutes / (24 * 60);
    let (n, unit) = match days {
        0 if minutes == 0 => return "Just now".to_string(),
        0 if minutes < 60 => return format!("{minutes} min ago"),
        0 => return format!("{} hr ago", minutes / 60),
        1..14 => (days, "day"),
        14..61 => (days / 7, "week"),
        61..730 => (days * 2 / 61, "month"),
        _ => (days / 365, "year"),
    };
    format!("{} ago", format_count(n, unit))
}

/// 1234567 as "1,234,567".
pub(crate) fn format_number(n: usize) -> String {
    let digits = n.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (ix, digit) in digits.chars().enumerate() {
        if ix > 0 && (digits.len() - ix).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

/// "1 song", "12 songs", "1,200 songs".
pub(crate) fn format_count(n: usize, noun: &str) -> String {
    let s = if n == 1 { "" } else { "s" };
    format!("{} {noun}{s}", format_number(n))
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
    fn times_ago_and_large_numbers_are_easy_to_read() {
        let ago = |minutes: u64| format_ago(Duration::from_secs(minutes * 60));
        let day = 24 * 60;
        assert_eq!([ago(0), ago(1)], ["Just now", "1 min ago"]);
        assert_eq!([ago(90), ago(day)], ["1 hr ago", "1 day ago"]);
        assert_eq!(
            [ago(20 * day), ago(61 * day)],
            ["2 weeks ago", "2 months ago"]
        );
        assert_eq!(
            [ago(365 * day), ago(730 * day)],
            ["11 months ago", "2 years ago"]
        );
        let numbers = [0, 999, 1000, 1_234_567].map(format_number);
        assert_eq!(numbers, ["0", "999", "1,000", "1,234,567"]);
        let hours = |hours: u64| format_duration_long(Duration::from_secs(hours * 3600 + 120));
        assert_eq!([hours(999), hours(14_627)], ["999 hr 2 min", "14,627 hr"]);
    }

    #[test]
    fn counts_are_singular_only_for_one() {
        assert_eq!(format_count(0, "song"), "0 songs");
        assert_eq!(format_count(1, "song"), "1 song");
        assert_eq!(format_count(2, "album"), "2 albums");
    }
}
