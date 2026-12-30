//! Sizes, dates and counts in words.

use fubako_core::Entry;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan as _, Zoned};

/// `1234567` as `1.2 MB`, in powers of ten as disks are sold and Nemo shows them.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["kB", "MB", "GB", "TB", "PB", "EB"];
    if bytes < 1000 {
        return count(usize::try_from(bytes).unwrap_or(0), "byte");
    }
    #[allow(clippy::cast_precision_loss)] // one digit after the point is shown
    let mut value = bytes as f64;
    let mut unit = "";
    for next in UNITS {
        value /= 1000.0;
        unit = next;
        // 999.95 would be shown as 1000.0.
        if value < 999.95 {
            break;
        }
    }
    format!("{value:.1} {unit}")
}

/// About how long this many seconds are, as `45 s`, `3 min` or `2 h 10 min`.
pub fn duration(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{} s", seconds.max(1)),
        60..3600 => format!("{} min", seconds.div_ceil(60)),
        _ => format!("{} h {} min", seconds / 3600, seconds % 3600 / 60),
    }
}

/// `1 item`, `2 items`.
pub fn count(count: usize, noun: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{} {noun}{s}", grouped(count))
}

fn grouped(count: usize) -> String {
    let digits = count.to_string();
    let mut text = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push('\u{2009}');
        }
        text.push(digit);
    }
    text
}

/// A moment as `Today 14:32`, `Yesterday 9:05` or `3 Dec 2026, 14:32`.
pub fn date(seconds: i64) -> String {
    let now = Timestamp::now().to_zoned(TimeZone::system());
    date_in(seconds, &now).unwrap_or_default()
}

fn date_in(seconds: i64, now: &Zoned) -> Option<String> {
    let time = Timestamp::from_second(seconds)
        .ok()?
        .to_zoned(now.time_zone().clone());
    let yesterday: Date = now.date().checked_sub(1.day()).ok()?;
    let pattern = if time.date() == now.date() {
        "Today %H:%M"
    } else if time.date() == yesterday {
        "Yesterday %H:%M"
    } else {
        "%-d %b %Y, %H:%M"
    };
    jiff::fmt::strtime::format(pattern, &time).ok()
}

/// What kind of thing `entry` is, as `PNG image`, from the system's MIME database.
pub fn kind(entry: &Entry) -> String {
    let link = entry.link.as_ref();
    if link.is_some_and(|link| link.broken) {
        return "Broken link".to_owned();
    }
    if entry.is_folder() {
        let kind = if link.is_some() {
            "Link to folder"
        } else {
            "Folder"
        };
        return kind.to_owned();
    }
    fubako_core::entry::describe(&entry.content_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_keep_one_digit_after_the_point() {
        for (bytes, text) in [
            (0, "0 bytes"),
            (1, "1 byte"),
            (999, "999 bytes"),
            (1000, "1.0 kB"),
            (1_234_567, "1.2 MB"),
            (999_960, "1.0 MB"),
            (u64::MAX, "18.4 EB"),
        ] {
            assert_eq!(size(bytes), text);
        }
    }

    #[test]
    fn counts_are_grouped() {
        assert_eq!(count(1, "item"), "1 item");
        assert_eq!(count(50_000, "item"), "50\u{2009}000 items");
    }

    #[test]
    fn durations_are_rough() {
        let words = [0, 59, 61, 7_800].map(duration);
        assert_eq!(words, ["1 s", "59 s", "2 min", "2 h 10 min"]);
    }

    #[test]
    fn recent_days_have_names() {
        let now: Zoned = "2026-12-30T17:00[Europe/Zurich]".parse().unwrap();
        let at = |text: &str| {
            let time: Zoned = format!("{text}[Europe/Zurich]").parse().unwrap();
            date_in(time.timestamp().as_second(), &now).unwrap()
        };
        assert_eq!(at("2026-12-30T09:05"), "Today 09:05");
        assert_eq!(at("2026-12-29T23:59"), "Yesterday 23:59");
        assert_eq!(at("2026-12-03T14:32"), "3 Dec 2026, 14:32");
    }
}
