//! Names made comparable the way people read them: without case and accents.

use std::cmp::Ordering;
use std::iter::Peekable;
use std::str::Chars;

use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::is_combining_mark;

/// `name` in lower case and without accents: `Über Café` is `uber cafe`.
pub fn fold(name: &str) -> String {
    if name.is_ascii() {
        return name.to_ascii_lowercase();
    }
    name.nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

/// Orders folded names with the numbers in them by value: `photo 2` before `photo 10`.
pub fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let order = compare_numbers(&mut a, &mut b);
                if order != Ordering::Equal {
                    return order;
                }
            }
            (Some(x), Some(y)) if x == y => {
                a.next();
                b.next();
            }
            // Letters and digits come after punctuation, as people expect `a.txt` before `ab.txt`.
            (Some(x), Some(y)) => {
                return x
                    .is_alphanumeric()
                    .cmp(&y.is_alphanumeric())
                    .then(x.cmp(&y));
            }
        }
    }
}

fn compare_numbers(a: &mut Peekable<Chars<'_>>, b: &mut Peekable<Chars<'_>>) -> Ordering {
    let zeros =
        |chars: &mut Peekable<Chars<'_>>| std::iter::from_fn(|| chars.next_if_eq(&'0')).count();
    let leading = zeros(a).cmp(&zeros(b));
    let mut order = Ordering::Equal;
    loop {
        let x = a.next_if(char::is_ascii_digit);
        let y = b.next_if(char::is_ascii_digit);
        match (x, y) {
            (None, None) => return order.then(leading),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => order = order.then(x.cmp(&y)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn case_and_accents_do_not_matter() {
        assert_eq!(fold("README.md"), "readme.md");
        assert_eq!(fold("Über Café"), "uber cafe");
        assert_eq!(fold("文箱"), "文箱");
    }

    #[test]
    fn numbers_count_by_value() {
        let mut names = vec!["f10", "f2", "f1", "f02", "f", "f1a", "f1.txt", "g", "f 1"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(
            names,
            ["f", "f 1", "f1", "f1.txt", "f1a", "f2", "f02", "f10", "g"]
        );
    }

    #[test]
    fn long_numbers_do_not_overflow() {
        let (small, large) = ("9".repeat(40), format!("1{}", "0".repeat(40)));
        assert_eq!(natural(&small, &large), Ordering::Less);
        assert_eq!(natural(&large, &large), Ordering::Equal);
    }
}
