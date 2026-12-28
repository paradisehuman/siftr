//! Compiles user patterns into a single regex that can be run over a whole
//! file at once without ever matching across a line boundary.

use regex_automata::{Input, meta::Regex};
use regex_syntax::{
    ParserBuilder,
    hir::{
        Class, ClassBytes, ClassBytesRange, ClassUnicode, ClassUnicodeRange, Hir, HirKind, Look,
        Repetition,
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Case {
    #[default]
    Sensitive,
    Insensitive,
    /// Insensitive unless a pattern contains an uppercase letter.
    Smart,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MatcherOptions {
    pub case: Case,
    /// Treat patterns as plain text rather than regexes.
    pub fixed: bool,
    /// Only match where both ends fall on a word boundary.
    pub word: bool,
}

#[derive(Clone, Debug)]
pub struct Matcher {
    regex: Regex,
}

impl Matcher {
    pub fn new(patterns: &[String], opts: MatcherOptions) -> Result<Matcher, String> {
        let insensitive = match opts.case {
            Case::Sensitive => false,
            Case::Insensitive => true,
            Case::Smart => !patterns.iter().any(|p| has_uppercase(p, opts.fixed)),
        };
        let mut parser = ParserBuilder::new()
            .utf8(false)
            .multi_line(true)
            .case_insensitive(insensitive)
            .build();
        let mut alternatives = Vec::with_capacity(patterns.len());
        for pattern in patterns {
            let parsed = if opts.fixed {
                parser.parse(&regex_syntax::escape(pattern))
            } else {
                parser.parse(pattern)
            };
            alternatives.push(confine_to_line(parsed.map_err(|e| e.to_string())?)?);
        }
        let mut hir = Hir::alternation(alternatives);
        if opts.word {
            // The "half" assertions only look outwards, so `-w -- -x` works
            // even though `-` is not a word character.
            hir = Hir::concat(vec![
                Hir::look(Look::WordStartHalfUnicode),
                hir,
                Hir::look(Look::WordEndHalfUnicode),
            ]);
        }
        let regex = Regex::builder()
            .configure(Regex::config().utf8_empty(false))
            .build_from_hir(&hir)
            .map_err(|e| e.to_string())?;
        Ok(Matcher { regex })
    }

    /// The leftmost match starting at or after `at`, as a byte range.
    #[inline]
    pub fn find_at(&self, haystack: &[u8], at: usize) -> Option<(usize, usize)> {
        let input = Input::new(haystack).span(at..haystack.len());
        self.regex.search(&input).map(|m| (m.start(), m.end()))
    }
}

/// Rewrites a regex so that no match can contain a line terminator.
///
/// This is what lets the searcher run the regex over an entire file. Without
/// it, `a[^z]*` would swallow the rest of the file from the first `a`, and each
/// match would have to be re-checked against its own line.
fn confine_to_line(hir: Hir) -> Result<Hir, String> {
    let all = |subs: Vec<Hir>| {
        subs.into_iter()
            .map(confine_to_line)
            .collect::<Result<_, _>>()
    };
    Ok(match hir.into_kind() {
        HirKind::Empty => Hir::empty(),
        HirKind::Literal(literal) => {
            if literal.0.contains(&b'\n') {
                return Err("a pattern cannot contain a newline: matching is line by line".into());
            }
            Hir::literal(literal.0)
        }
        HirKind::Class(Class::Unicode(mut class)) => {
            class.difference(&ClassUnicode::new([ClassUnicodeRange::new('\n', '\n')]));
            Hir::class(Class::Unicode(class))
        }
        HirKind::Class(Class::Bytes(mut class)) => {
            class.difference(&ClassBytes::new([ClassBytesRange::new(b'\n', b'\n')]));
            Hir::class(Class::Bytes(class))
        }
        // `\A` and `\z` mean "start/end of text", and here the text is a line.
        HirKind::Look(Look::Start) => Hir::look(Look::StartLF),
        HirKind::Look(Look::End) => Hir::look(Look::EndLF),
        HirKind::Look(look) => Hir::look(look),
        HirKind::Repetition(rep) => {
            let sub = Box::new(confine_to_line(*rep.sub)?);
            Hir::repetition(Repetition { sub, ..rep })
        }
        // Groups are never reported, so dropping them makes matching cheaper.
        HirKind::Capture(capture) => confine_to_line(*capture.sub)?,
        HirKind::Concat(subs) => Hir::concat(all(subs)?),
        HirKind::Alternation(subs) => Hir::alternation(all(subs)?),
    })
}

/// Whether the user typed an uppercase letter, as opposed to one that is part
/// of an escape such as `\S` or `\p{Greek}`.
fn has_uppercase(pattern: &str, fixed: bool) -> bool {
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && !fixed {
            chars.next();
            if chars.peek() == Some(&'{') {
                chars.by_ref().find(|&c| c == '}');
            }
        } else if c.is_uppercase() {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matcher(pattern: &str, opts: MatcherOptions) -> Matcher {
        Matcher::new(&[pattern.to_string()], opts).unwrap()
    }

    fn find(pattern: &str, opts: MatcherOptions, haystack: &str) -> Option<(usize, usize)> {
        matcher(pattern, opts).find_at(haystack.as_bytes(), 0)
    }

    const DEFAULT: MatcherOptions = MatcherOptions {
        case: Case::Sensitive,
        fixed: false,
        word: false,
    };

    #[test]
    fn finds_leftmost_match_from_offset() {
        let m = matcher("fo+", DEFAULT);
        assert_eq!(m.find_at(b"a foo fo", 0), Some((2, 5)));
        assert_eq!(m.find_at(b"a foo fo", 5), Some((6, 8)));
        assert_eq!(m.find_at(b"a foo fo", 7), None);
    }

    #[test]
    fn several_patterns_match_as_alternatives() {
        let m = Matcher::new(&["foo".into(), "bar".into()], DEFAULT).unwrap();
        assert_eq!(m.find_at(b"a bar foo", 0), Some((2, 5)));
    }

    #[test]
    fn an_alternation_does_not_leak_into_its_neighbour_pattern() {
        let m = Matcher::new(
            &["a|b".into(), "c".into()],
            MatcherOptions {
                word: true,
                ..DEFAULT
            },
        )
        .unwrap();
        assert_eq!(m.find_at(b"ax xb c", 0), Some((6, 7)));
    }

    #[test]
    fn fixed_patterns_are_not_regexes() {
        let opts = MatcherOptions {
            fixed: true,
            ..DEFAULT
        };
        assert_eq!(find("a.b(", opts, "axb( a.b("), Some((5, 9)));
    }

    #[test]
    fn case_modes() {
        let with = |case| MatcherOptions { case, ..DEFAULT };
        assert_eq!(find("foo", with(Case::Sensitive), "FOO"), None);
        assert_eq!(find("foo", with(Case::Insensitive), "FOO"), Some((0, 3)));
        assert_eq!(find("foo", with(Case::Smart), "FOO"), Some((0, 3)));
        assert_eq!(find("Foo", with(Case::Smart), "FOO"), None);
    }

    #[test]
    fn smart_case_ignores_uppercase_in_escapes() {
        // `\S` and `\W` are syntax, not uppercase letters the user typed.
        let smart = MatcherOptions {
            case: Case::Smart,
            ..DEFAULT
        };
        assert_eq!(find(r"foo\S", smart, "FOO!"), Some((0, 4)));
    }

    #[test]
    fn word_requires_boundaries_on_both_sides() {
        let opts = MatcherOptions {
            word: true,
            ..DEFAULT
        };
        assert_eq!(find("foo", opts, "foobar xfoo foo"), Some((12, 15)));
        // A pattern that starts with punctuation can still be a "word".
        assert_eq!(find("-x", opts, "a -x"), Some((2, 4)));
    }

    #[test]
    fn greedy_negated_classes_stop_at_the_line_end() {
        assert_eq!(find("a[^z]*", DEFAULT, "xab\ncd"), Some((1, 3)));
        assert_eq!(find(r"b\s+c", DEFAULT, "b\nc"), None);
        assert_eq!(find("(?s)a.*", DEFAULT, "ab\ncd"), Some((0, 2)));
    }

    #[test]
    fn anchors_apply_to_lines_not_the_buffer() {
        assert_eq!(find("^b", DEFAULT, "ab\nb"), Some((3, 4)));
        assert_eq!(find("a$", DEFAULT, "a\nb"), Some((0, 1)));
        assert_eq!(find(r"\Ab\z", DEFAULT, "a\nb\nc"), Some((2, 3)));
    }

    #[test]
    fn a_literal_newline_is_an_error() {
        let err = Matcher::new(&[r"a\nb".into()], DEFAULT).unwrap_err();
        assert!(err.contains("newline"), "{err}");
    }

    #[test]
    fn an_invalid_regex_is_an_error() {
        assert!(Matcher::new(&["a(".into()], DEFAULT).is_err());
    }

    #[test]
    fn invalid_utf8_haystacks_are_searchable() {
        assert_eq!(matcher("b", DEFAULT).find_at(b"\xff\xfeb", 0), Some((2, 3)));
    }
}
