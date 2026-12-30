//! Finding a name in the current folder from the first letters typed.

use crate::fold::fold;

/// How well a name matches, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Start,
    WordStart,
    Inside,
}

/// The places in `names`, which are [folded](fold), that hold `query`: those that start with it,
/// then those with a word that does, then the rest, each in the order they are shown.
pub fn matches<'a>(names: impl Iterator<Item = &'a str>, query: &str) -> Vec<usize> {
    let query = fold(query);
    if query.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(Rank, usize)> = names
        .enumerate()
        .filter_map(|(index, name)| rank(name, &query).map(|rank| (rank, index)))
        .collect();
    found.sort_unstable();
    found.into_iter().map(|(_, index)| index).collect()
}

/// True for names a filter for `query` keeps.
pub fn holds(name: &str, query: &str) -> bool {
    name.contains(&fold(query))
}

fn rank(name: &str, query: &str) -> Option<Rank> {
    if name.starts_with(query) {
        return Some(Rank::Start);
    }
    name.match_indices(query)
        .map(|(at, _)| {
            let before = name[..at].chars().next_back();
            if before.is_some_and(char::is_alphanumeric) {
                Rank::Inside
            } else {
                Rank::WordStart
            }
        })
        .min()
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
    fn a_later_word_start_beats_an_earlier_middle() {
        assert_eq!(found(&["xab ab", "xabx"], "ab"), [0, 1]);
    }
}
