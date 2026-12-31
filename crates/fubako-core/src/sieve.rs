//! Which files a dialog shows for another program: only folders, or files of some kinds.

use serde::{Deserialize, Serialize};

use crate::Entry;

/// A kind of files that a program asks for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rule {
    /// The name looks like this: `*.png`.
    Name(String),
    /// The MIME type is this or a kind of it: `text/plain`, `image/*`.
    Kind(String),
}

/// Folders, and the files that any of the rules fits.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sieve {
    names: Vec<Vec<Sign>>,
    kinds: Vec<String>,
}

impl Sieve {
    /// Lets only folders through.
    pub fn folders() -> Self {
        Self::default()
    }

    pub fn any(rules: &[Rule]) -> Self {
        let mut sieve = Self::default();
        for rule in rules {
            match rule {
                Rule::Name(pattern) => sieve.names.push(signs(pattern)),
                Rule::Kind(kind) => sieve.kinds.push(kind.clone()),
            }
        }
        sieve
    }

    pub fn passes(&self, entry: &Entry) -> bool {
        if entry.is_folder() || self.kinds.iter().any(|kind| is_of(entry, kind)) {
            return true;
        }
        if self.names.is_empty() {
            return false;
        }
        let name: Vec<char> = entry.name.to_lowercase().chars().collect();
        self.names.iter().any(|pattern| looks_like(&name, pattern))
    }
}

fn is_of(entry: &Entry, kind: &str) -> bool {
    match kind.strip_suffix("/*") {
        Some(family) => {
            let own = entry.content_type.split('/').next();
            own.is_some_and(|own| own.eq_ignore_ascii_case(family)) || family == "*"
        }
        None => gio::content_type_is_a(&entry.content_type, kind),
    }
}

/// What a pattern consists of.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Sign {
    /// Any letters, or none.
    Star,
    /// Any letter.
    One,
    Letter(char),
    /// One of these, from the first to the last of each pair; or none of them.
    Set(Vec<(char, char)>, bool),
}

impl Sign {
    fn fits(&self, letter: char) -> bool {
        match self {
            Self::Star => false,
            Self::One => true,
            Self::Letter(own) => *own == letter,
            Self::Set(pairs, none) => {
                let mut pairs = pairs.iter();
                pairs.any(|(first, last)| (*first..=*last).contains(&letter)) != *none
            }
        }
    }
}

/// Reads a pattern with the signs of a shell in it: `*`, `?` and `[a-z]`. Case does not matter,
/// as few mean it to.
fn signs(pattern: &str) -> Vec<Sign> {
    let pattern: Vec<char> = pattern.to_lowercase().chars().collect();
    let last_bracket = pattern.iter().rposition(|letter| *letter == ']');
    let mut signs = Vec::new();
    let mut rest = &pattern[..];
    while let Some((first, more)) = rest.split_first() {
        let at = pattern.len() - rest.len();
        // A bracket that comes first is one of the letters.
        let end = (*first == '[' && last_bracket.is_some_and(|last| last > at + 1))
            .then(|| more.iter().skip(1).position(|letter| *letter == ']'))
            .flatten();
        rest = more;
        signs.push(match (first, end) {
            ('*', _) => Sign::Star,
            ('?', _) => Sign::One,
            (_, Some(end)) => {
                let inside = &more[..=end];
                rest = &more[end + 2..];
                match inside {
                    ['!' | '^', others @ ..] if !others.is_empty() => {
                        Sign::Set(pairs(others), true)
                    }
                    _ => Sign::Set(pairs(inside), false),
                }
            }
            (letter, None) => Sign::Letter(*letter),
        });
    }
    signs
}

fn pairs(mut set: &[char]) -> Vec<(char, char)> {
    let mut pairs = Vec::new();
    while let Some((first, rest)) = set.split_first() {
        let last;
        (last, set) = match rest {
            ['-', last, more @ ..] => (last, more),
            _ => (first, rest),
        };
        pairs.push((*first, *last));
    }
    pairs
}

fn looks_like(name: &[char], pattern: &[Sign]) -> bool {
    let (mut at, mut sign) = (0, 0);
    // The last star, and where what it stands for ends so far.
    let mut star = None;
    while at < name.len() {
        if pattern.get(sign) == Some(&Sign::Star) {
            star = Some((sign, at));
            sign += 1;
        } else if pattern.get(sign).is_some_and(|sign| sign.fits(name[at])) {
            (at, sign) = (at + 1, sign + 1);
        } else if let Some((place, end)) = star {
            star = Some((place, end + 1));
            (at, sign) = (end + 1, place + 1);
        } else {
            return false;
        }
    }
    pattern[sign..].iter().all(|sign| *sign == Sign::Star)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn looks_like(name: &str, pattern: &str) -> bool {
        let name: Vec<char> = name.to_lowercase().chars().collect();
        super::looks_like(&name, &signs(pattern))
    }

    #[test]
    fn names_are_compared_as_in_a_shell() {
        for (name, pattern, fits) in [
            ("a.png", "*.png", true),
            ("A.PNG", "*.png", true),
            ("a.png", "*.[pP][nN][gG]", true),
            ("a.png.txt", "*.png", false),
            ("png", "*.png", false),
            ("anything", "*", true),
            ("", "*", true),
            ("a.b.b", "*.b", true),
            ("ab", "?", false),
            ("x7", "x[0-9]", true),
            ("xa", "x[!0-9]", true),
            ("x7", "x[!0-9]", false),
            ("x]", "x[]]", true),
            ("x-", "x[a-]", true),
            ("x[", "x[", true),
            ("x[]", "x[]", true),
            ("x[a", "x[a", true),
            ("x!", "x[!]", true),
            ("b7.x", "[a-c][0-9].[xy]", true),
            ("über.txt", "Ü*", true),
        ] {
            assert_eq!(looks_like(name, pattern), fits, "{name} {pattern}");
        }
        let many = "a".repeat(2000);
        assert!(!looks_like(
            &many,
            &"*a".repeat(200).replace("*a*a", "*a*b")
        ));
    }

    #[test]
    fn folders_always_pass() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("sub")).unwrap();
        std::fs::write(folder.path().join("a.txt"), "text").unwrap();
        let here = crate::Location::local(folder.path());
        let entries = crate::list::list(&here, &gio::Cancellable::new()).unwrap();
        let passed = |sieve: &Sieve| {
            let passed = entries.iter().filter(|entry| sieve.passes(entry));
            let mut names: Vec<_> = passed.map(|entry| entry.name.as_str()).collect();
            names.sort_unstable();
            names
        };
        let kind = |kind: &str| Sieve::any(&[Rule::Kind(kind.to_owned())]);
        assert_eq!(passed(&Sieve::folders()), ["sub"]);
        for (sieve, all) in [
            (kind("text/*"), true),
            (kind("*/*"), true),
            (kind("text/plain"), true),
            (kind("image/*"), false),
            (Sieve::any(&[Rule::Name("*.TXT".to_owned())]), true),
        ] {
            let names: &[&str] = if all { &["a.txt", "sub"] } else { &["sub"] };
            assert_eq!(passed(&sieve), names, "{sieve:?}");
        }
    }
}
