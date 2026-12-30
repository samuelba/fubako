//! Names for files: which are possible, and how a copy is called.

use std::ffi::{OsStr, OsString};

use crate::entry::split_extension;

/// The most bytes Linux takes for a name.
pub const LONGEST: usize = 255;

/// Why `name` cannot be the name of a file, if so.
pub fn objection(name: &str) -> Option<&'static str> {
    match name {
        "" => Some("A name is needed"),
        "." | ".." => Some("“.” and “..” stand for folders"),
        _ if name.contains('/') => Some("A name cannot have a “/” in it"),
        _ if name.contains('\0') => Some("A name cannot have a zero byte in it"),
        _ if name.len() > LONGEST => Some("The name is too long"),
        _ => None,
    }
}

/// The first of `name (copy)`, `name (copy 2)` and so on that is not `taken`. The extension of a
/// file stays at the end.
pub fn another(name: &OsStr, folder: bool, taken: impl Fn(&OsStr) -> bool) -> OsString {
    // A name that is no text is kept byte by byte, with the addition behind it.
    let Some(text) = name.to_str() else {
        return free(1, &taken, |number| {
            let mut copy = name.to_owned();
            copy.push(addition(number));
            copy
        });
    };
    let (stem, extension) = if folder {
        (text, "")
    } else {
        split_extension(text)
    };
    let (stem, number) = without_addition(stem);
    free(number + 1, &taken, |number| {
        let addition = addition(number);
        let room = LONGEST.saturating_sub(addition.len() + extension.len());
        let mut end = stem.len().min(room);
        while !stem.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}{addition}{extension}", &stem[..end]).into()
    })
}

fn free(first: u64, taken: impl Fn(&OsStr) -> bool, name: impl Fn(u64) -> OsString) -> OsString {
    let mut number = first;
    loop {
        let name = name(number);
        if !taken(&name) {
            return name;
        }
        number += 1;
    }
}

fn addition(number: u64) -> String {
    if number == 1 {
        " (copy)".to_owned()
    } else {
        format!(" (copy {number})")
    }
}

/// `stem` without the ` (copy 2)` an earlier copy got, and the number in it.
fn without_addition(stem: &str) -> (&str, u64) {
    let read = || {
        let (rest, inside) = stem.strip_suffix(')')?.rsplit_once(" (copy")?;
        let number = match inside {
            "" => 1,
            _ => inside.strip_prefix(' ')?.parse().ok()?,
        };
        (!rest.is_empty() && number < u64::from(u32::MAX)).then_some((rest, number))
    };
    read().unwrap_or((stem, 0))
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStrExt as _;

    use super::*;

    fn copy(name: &str, taken: &[&str]) -> String {
        let name = another(OsStr::new(name), false, |name| {
            taken.iter().any(|taken| name == *taken)
        });
        name.into_string().unwrap()
    }

    #[test]
    fn copies_are_counted() {
        assert_eq!(copy("a.txt", &[]), "a (copy).txt");
        assert_eq!(copy("a.txt", &["a (copy).txt"]), "a (copy 2).txt");
        assert_eq!(copy("a (copy).txt", &[]), "a (copy 2).txt");
        assert_eq!(copy("a (copy 7).tar.gz", &[]), "a (copy 8).tar.gz");
        assert_eq!(copy(".bashrc", &[]), ".bashrc (copy)");
        assert_eq!(copy("a (copy x).txt", &[]), "a (copy x) (copy).txt");
        let folder = another(OsStr::new("v1.2"), true, |_| false);
        assert_eq!(folder, "v1.2 (copy)");
    }

    #[test]
    fn long_names_make_room_for_the_addition() {
        let name = format!("{}.txt", "ü".repeat(125));
        let copy = copy(&name, &[]);
        assert!(
            copy.len() <= LONGEST && copy.ends_with("ü (copy).txt"),
            "{copy}"
        );
    }

    #[test]
    fn names_that_are_no_text_keep_their_bytes() {
        let copy = another(OsStr::from_bytes(b"\xff.txt"), false, |_| false);
        assert_eq!(copy.as_bytes(), b"\xff.txt (copy)");
    }

    #[test]
    fn impossible_names_are_explained() {
        for name in ["", ".", "..", "a/b", "a\0b", &"x".repeat(256)] {
            assert!(objection(name).is_some(), "{name:?}");
        }
        assert_eq!(objection("..."), None);
        assert_eq!(objection("a b.txt"), None);
    }
}
