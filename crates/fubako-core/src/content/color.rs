//! The colors of source code.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use syntect::easy::HighlightLines;
use syntect::parsing::{SyntaxReference, SyntaxSet};
use two_face::theme::{EmbeddedLazyThemeSet, EmbeddedThemeName};

/// The rest of a text that takes longer stays plain.
const LONGEST: Duration = Duration::from_millis(700);

/// Some text in one color: red, green and blue, or that of all text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Colored {
    pub text: String,
    pub color: Option<[u8; 3]>,
}

fn syntaxes() -> &'static SyntaxSet {
    static SYNTAXES: OnceLock<SyntaxSet> = OnceLock::new();
    SYNTAXES.get_or_init(two_face::syntax::extra_newlines)
}

fn themes() -> &'static EmbeddedLazyThemeSet {
    static THEMES: OnceLock<EmbeddedLazyThemeSet> = OnceLock::new();
    THEMES.get_or_init(two_face::theme::extra)
}

/// The language of a file, by its whole name, its ending or its first line.
fn language(name: &str, text: &str) -> Option<&'static SyntaxReference> {
    let syntaxes = syntaxes();
    let ending = name.rsplit_once('.').map(|(_, ending)| ending);
    let found = syntaxes
        .find_syntax_by_extension(name)
        .or_else(|| syntaxes.find_syntax_by_extension(ending?))
        .or_else(|| syntaxes.find_syntax_by_extension(&ending?.to_ascii_lowercase()))
        .or_else(|| syntaxes.find_syntax_by_first_line(text));
    found.filter(|syntax| syntax.name != syntaxes.find_syntax_plain_text().name)
}

/// The text in its colors, on a dark ground or a light one. In a single piece if its language is
/// not known.
pub fn color(text: &str, name: &str, dark: bool) -> Vec<Colored> {
    let plain = |text: &str| Colored {
        text: text.to_owned(),
        color: None,
    };
    let Some(language) = language(name, text) else {
        return vec![plain(text)];
    };
    let theme = themes().get(if dark {
        EmbeddedThemeName::OneHalfDark
    } else {
        EmbeddedThemeName::InspiredGithub
    });
    let usual = theme.settings.foreground;
    let mut highlighter = HighlightLines::new(language, theme);
    let mut pieces: Vec<Colored> = Vec::new();
    let mut add = |piece: Colored| match pieces.last_mut() {
        // Space has no color.
        Some(last) if last.color == piece.color || piece.text.trim().is_empty() => {
            last.text.push_str(&piece.text);
        }
        _ => pieces.push(piece),
    };
    let start = Instant::now();
    let mut done = 0;
    for line in text.split_inclusive('\n') {
        if start.elapsed() > LONGEST {
            break;
        }
        let Ok(colored) = highlighter.highlight_line(line, syntaxes()) else {
            break;
        };
        for (style, words) in colored {
            let color = style.foreground;
            add(Colored {
                text: words.to_owned(),
                color: (Some(color) != usual).then_some([color.r, color.g, color.b]),
            });
        }
        done += line.len();
    }
    if done < text.len() {
        add(plain(&text[done..]));
    }
    pieces
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "// a word\nfn main() {\n    let a = \"b\";\n}\n";

    #[test]
    fn code_has_colors_and_loses_nothing() {
        for dark in [true, false] {
            let pieces = color(CODE, "main.rs", dark);
            assert!(pieces.len() > 4, "{pieces:?}");
            let whole: String = pieces.iter().map(|piece| piece.text.as_str()).collect();
            assert_eq!(whole, CODE);
            let comment = &pieces[0];
            assert!(comment.text.starts_with("// a word"));
            assert!(comment.color.is_some());
        }
    }

    #[test]
    fn languages_are_known_by_name_ending_or_first_line() {
        let name = |name, text| language(name, text).map(|language| language.name.as_str());
        assert_eq!(name("Cargo.toml", ""), Some("TOML"));
        assert_eq!(name("Makefile", ""), Some("Makefile"));
        assert_eq!(name("MAIN.RS", ""), Some("Rust"));
        assert!(name("run", "#!/bin/bash\n").is_some());
        assert_eq!(name("letter.txt", "Dear all"), None);
        assert_eq!(color("Dear all", "letter", true).len(), 1);
    }
}
