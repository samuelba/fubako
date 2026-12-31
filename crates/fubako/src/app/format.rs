//! Sizes, dates and counts in words.

use fubako_core::Entry;
use fubako_core::details::Amount;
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

/// How much is in some files, or `inside` a single one, as `3.2 MB in 4 files and 1 folder`.
/// More may follow if it is not `whole` yet.
pub fn amount(amount: Amount, inside: bool, whole: bool) -> String {
    let Amount {
        files,
        folders,
        bytes,
        closed,
    } = amount;
    let size = size(bytes);
    let mut words = if inside && folders == 0 {
        size
    } else {
        // A single folder is not in itself.
        let folders = folders - u64::from(inside);
        let count = |number, noun| count(usize::try_from(number).unwrap_or(usize::MAX), noun);
        format!(
            "{size} in {} and {}",
            count(files, "file"),
            count(folders, "folder")
        )
    };
    if closed > 0 {
        words.push_str(", without what you may not read");
    }
    if !whole {
        words.push_str(" so far…");
    }
    words
}

/// The length of music, as `3:07` or `1:02:45`.
pub fn clock(seconds: u64) -> String {
    let (hours, minutes, seconds) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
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

/// The permission bits as `rwxr-xr-x`, the way `ls` writes them.
pub fn permissions(mode: u32) -> String {
    let who = [(6, 0o4000, 's'), (3, 0o2000, 's'), (0, 0o1000, 't')];
    let rights = who.map(|(shift, special, letter)| {
        let may = |bit: u32| mode >> shift & bit != 0;
        let run = match (mode & special != 0, may(0o1)) {
            (true, true) => letter,
            (true, false) => letter.to_ascii_uppercase(),
            (false, true) => 'x',
            (false, false) => '-',
        };
        let read = if may(0o4) { 'r' } else { '-' };
        let write = if may(0o2) { 'w' } else { '-' };
        [read, write, run]
    });
    rights.into_iter().flatten().collect()
}

/// The permission bits as `644`, the way `chmod` takes them.
pub fn octal(mode: u32) -> String {
    format!("{mode:03o}")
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
    fn permissions_are_written_as_ls_does() {
        for (mode, text) in [
            (0o644, "rw-r--r--"),
            (0o755, "rwxr-xr-x"),
            (0o4755, "rwsr-xr-x"),
            (0o2640, "rw-r-S---"),
            (0o1777, "rwxrwxrwt"),
            (0, "---------"),
        ] {
            assert_eq!(permissions(mode), text);
        }
        let numbers = [0o644, 0o4755, 0o7, 0].map(octal);
        assert_eq!(numbers, ["644", "4755", "007", "000"]);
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
