//! Finding names in the current folder from a few letters typed.

use crate::fold::fold;

/// How well a name matches, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Start,
    WordStart,
    Inside,
    /// In pieces that each start a word: `inv20` in `invoice march 2024`.
    Pieces,
    /// With other letters between: `fbk` in `fubako`.
    Scattered,
}

/// The places in `names`, which are [folded](fold), that hold `query`: those that start with it,
/// then those with a word that does, then the rest, each in the order they are shown. Names that
/// hold its letters only scattered are found when there are no better ones.
pub fn matches<'a>(names: impl Iterator<Item = &'a str>, query: &str) -> Vec<usize> {
    let query = Query::new(query);
    if query.text.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(Rank, usize)> = names
        .enumerate()
        .filter_map(|(index, name)| query.rank(name).map(|rank| (rank, index)))
        .collect();
    found.sort_unstable();
    if found
        .first()
        .is_some_and(|(best, _)| *best < Rank::Scattered)
    {
        found.retain(|(rank, _)| *rank < Rank::Scattered);
    }
    found.into_iter().map(|(_, index)| index).collect()
}

struct Query {
    text: String,
    /// Its letters without the spaces, or none if they are too many to look for in pieces.
    letters: Vec<char>,
}

impl Query {
    /// The letters fit into the bits of a number, with one to spare.
    const MOST: usize = 63;

    fn new(typed: &str) -> Self {
        let text = fold(typed);
        let mut letters: Vec<char> = text.chars().filter(|it| !it.is_whitespace()).collect();
        if letters.len() > Self::MOST {
            letters.clear();
        }
        Self { text, letters }
    }

    fn rank(&self, name: &str) -> Option<Rank> {
        if name.starts_with(&self.text) {
            return Some(Rank::Start);
        }
        let whole = name.match_indices(&self.text).map(|(at, _)| {
            let before = name[..at].chars().next_back();
            if before.is_some_and(char::is_alphanumeric) {
                Rank::Inside
            } else {
                Rank::WordStart
            }
        });
        whole.min().or_else(|| self.rank_letters(name))
    }

    fn rank_letters(&self, name: &str) -> Option<Rank> {
        if self.letters.is_empty() {
            return None;
        }
        let done = 1_u64 << self.letters.len();
        // Bit n is set when the first n letters were found: in pieces up to the letter before, in
        // pieces up to anywhere, and scattered.
        let (mut running, mut pieces, mut scattered) = (0_u64, 1_u64, 1_u64);
        let mut before = None;
        for letter in name.chars() {
            let wanted = self.letters.iter().enumerate();
            let fitting = wanted
                .filter(|(_, wanted)| **wanted == letter)
                .fold(0, |bits, (place, _)| bits | 1_u64 << place);
            let from = if starts_word(before, letter) {
                running | pieces
            } else {
                running
            };
            running = (from & fitting) << 1;
            pieces |= running;
            scattered |= (scattered & fitting) << 1;
            before = Some(letter);
        }
        if pieces & done != 0 {
            Some(Rank::Pieces)
        } else {
            (scattered & done != 0).then_some(Rank::Scattered)
        }
    }
}

fn starts_word(before: Option<char>, letter: char) -> bool {
    before.is_none_or(|before| {
        !before.is_alphanumeric() || before.is_ascii_digit() != letter.is_ascii_digit()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(names: &[&str], query: &str) -> Vec<usize> {
        let folded: Vec<String> = names.iter().map(|name| fold(name)).collect();
        matches(folded.iter().map(String::as_str), query)
    }

    #[test]
    fn starts_come_before_words_before_the_rest() {
        let names = ["autodoc", "my documents", "Documents", "x", "docs"];
        assert_eq!(found(&names, "doc"), [2, 4, 1, 0]);
    }

    #[test]
    fn case_and_accents_do_not_matter() {
        assert_eq!(found(&["Über", "uber"], "UB"), [0, 1]);
        assert_eq!(found(&["Uber"], "über"), [0]);
    }

    #[test]
    fn nothing_typed_finds_nothing() {
        assert!(found(&["a"], "").is_empty());
        assert!(found(&["a"], "b").is_empty());
    }

    #[test]
    fn pieces_that_start_words_are_found_together() {
        let names = [
            "invoice march 2024.pdf",
            "invoice 2023",
            "in love 24",
            "minivan 24",
        ];
        assert_eq!(found(&names, "inv202"), [0, 1]);
        assert_eq!(found(&names, "inv 202"), [0, 1]);
        assert_eq!(found(&names, "im2"), [0]);
        assert_eq!(found(&["casino.txt", "invoice notes"], "ino"), [0, 1]);
        assert_eq!(found(&["img_0042.jpg", "img 42"], "img42"), [1]);
    }

    #[test]
    fn scattered_letters_count_only_without_anything_better() {
        assert_eq!(found(&["fubako", "readme"], "fbk"), [0]);
        assert_eq!(found(&["fubako", "fbk.txt"], "fbk"), [1]);
        assert!(found(&["fubako"], "kbf").is_empty());
    }

    #[test]
    fn very_much_typed_is_looked_for_as_it_is() {
        let long = "a".repeat(100);
        assert_eq!(found(&[&long, "b"], &long), [0]);
        assert_eq!(found(&["a b"], &"a".repeat(64)), [] as [usize; 0]);
    }

    #[test]
    fn a_later_word_start_beats_an_earlier_middle() {
        assert_eq!(found(&["xab ab", "xabx"], "ab"), [0, 1]);
    }
}
