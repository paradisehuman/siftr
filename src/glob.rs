//! Gitignore-style globs, matched byte by byte with bounded backtracking.
//!
//! `*`, `?` and `[...]` never match a `/`. `**` crosses directories, but only
//! when it is a whole path component; anywhere else it means the same as `*`.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glob {
    tokens: Vec<Token>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Byte(u8),
    /// `?`
    Any,
    /// `*`
    Star,
    /// `[...]`, as inclusive ranges.
    Class {
        negated: bool,
        ranges: Vec<(u8, u8)>,
    },
    /// `**/`: any number of leading directories, including none.
    Directories,
    /// A trailing `/**`: at least one more byte, of any kind.
    Everything,
}

impl Glob {
    /// Returns `None` if the glob is malformed. Git treats such a pattern as
    /// one that never matches.
    pub fn new(pattern: &[u8]) -> Option<Glob> {
        let mut tokens = Vec::with_capacity(pattern.len());
        let mut i = 0;
        while i < pattern.len() {
            match pattern[i] {
                b'\\' => {
                    i += 1;
                    tokens.push(Token::Byte(*pattern.get(i)?));
                }
                b'?' => tokens.push(Token::Any),
                b'[' => {
                    let (class, end) = parse_class(pattern, i + 1)?;
                    tokens.push(class);
                    i = end;
                }
                b'*' => {
                    let stars = pattern[i..].iter().take_while(|&&b| b == b'*').count();
                    let starts_component = i == 0 || pattern[i - 1] == b'/';
                    i += stars;
                    match pattern.get(i) {
                        Some(b'/') if stars > 1 && starts_component => {
                            tokens.push(Token::Directories);
                            i += 1;
                        }
                        None if stars > 1 && starts_component && i > stars => {
                            tokens.push(Token::Everything)
                        }
                        _ => tokens.push(Token::Star),
                    }
                    continue;
                }
                byte => tokens.push(Token::Byte(byte)),
            }
            i += 1;
        }
        Some(Glob { tokens })
    }

    pub fn matches(&self, path: &[u8]) -> bool {
        // On a mismatch it is enough to retry from the latest wildcard of each
        // kind. Moving an earlier `*` could only reach positions the later one
        // already covers, which keeps this O(tokens * path) per directory
        // rather than exponential in the number of wildcards.
        let mut star: Option<(usize, usize)> = None;
        let mut directories: Option<(usize, usize)> = None;
        let (mut t, mut p) = (0, 0);
        loop {
            let matched = match self.tokens.get(t) {
                None if p == path.len() => return true,
                None => false,
                Some(Token::Star) => {
                    t += 1;
                    star = Some((t, p));
                    continue;
                }
                Some(Token::Directories) => {
                    t += 1;
                    directories = Some((t, p));
                    star = None;
                    continue;
                }
                Some(Token::Everything) if p < path.len() => return true,
                Some(Token::Everything) => false,
                Some(token) => path.get(p).is_some_and(|&byte| token.accepts(byte)),
            };
            if matched {
                t += 1;
                p += 1;
                continue;
            }
            if let Some((after, from)) = star
                && path.get(from).is_some_and(|&b| b != b'/')
            {
                star = Some((after, from + 1));
                (t, p) = (after, from + 1);
            } else if let Some((after, from)) = directories
                && let Some(slash) = path[from..].iter().position(|&b| b == b'/')
            {
                directories = Some((after, from + slash + 1));
                star = None;
                (t, p) = (after, from + slash + 1);
            } else {
                return false;
            }
        }
    }
}

impl Token {
    /// Whether a token that consumes exactly one byte accepts this one.
    fn accepts(&self, byte: u8) -> bool {
        match self {
            Token::Byte(expected) => byte == *expected,
            Token::Any => byte != b'/',
            Token::Class { negated, ranges } => {
                let inside = ranges
                    .iter()
                    .any(|&(low, high)| low <= byte && byte <= high);
                byte != b'/' && inside != *negated
            }
            Token::Star | Token::Directories | Token::Everything => false,
        }
    }
}

/// Parses a class whose `[` is just before `i`. Returns the offset of its `]`.
fn parse_class(pattern: &[u8], mut i: usize) -> Option<(Token, usize)> {
    let negated = matches!(pattern.get(i), Some(b'!' | b'^'));
    if negated {
        i += 1;
    }
    let mut ranges = vec![];
    let first = i;
    loop {
        let mut low = *pattern.get(i)?;
        if low == b']' && i > first {
            return Some((Token::Class { negated, ranges }, i));
        }
        if low == b'['
            && let Some(rest) = pattern[i..].strip_prefix(b"[:")
            && let Some(end) = rest.windows(2).position(|w| w == b":]")
        {
            ranges.extend_from_slice(named_class(&rest[..end])?);
            i += end + 4;
            continue;
        }
        if low == b'\\' {
            i += 1;
            low = *pattern.get(i)?;
        }
        i += 1;
        let mut high = low;
        if pattern.get(i) == Some(&b'-') && pattern.get(i + 1).is_some_and(|&b| b != b']') {
            i += 1;
            if pattern[i] == b'\\' {
                i += 1;
            }
            high = *pattern.get(i)?;
            i += 1;
        }
        ranges.push((low, high));
    }
}

fn named_class(name: &[u8]) -> Option<&'static [(u8, u8)]> {
    Some(match name {
        b"alnum" => &[(b'0', b'9'), (b'A', b'Z'), (b'a', b'z')],
        b"alpha" => &[(b'A', b'Z'), (b'a', b'z')],
        b"blank" => &[(b' ', b' '), (b'\t', b'\t')],
        b"cntrl" => &[(0, 31), (127, 127)],
        b"digit" => &[(b'0', b'9')],
        b"graph" => &[(33, 126)],
        b"lower" => &[(b'a', b'z')],
        b"print" => &[(32, 126)],
        b"punct" => &[(33, 47), (58, 64), (91, 96), (123, 126)],
        b"space" => &[(9, 13), (b' ', b' ')],
        b"upper" => &[(b'A', b'Z')],
        b"xdigit" => &[(b'0', b'9'), (b'A', b'F'), (b'a', b'f')],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(pattern: &str, matching: &[&str], other: &[&str]) {
        let glob = Glob::new(pattern.as_bytes()).unwrap();
        for path in matching {
            assert!(
                glob.matches(path.as_bytes()),
                "{pattern} should match {path}"
            );
        }
        for path in other {
            assert!(
                !glob.matches(path.as_bytes()),
                "{pattern} should not match {path}"
            );
        }
    }

    #[test]
    fn literals_match_exactly() {
        check("a/b.c", &["a/b.c"], &["a/bxc", "a/b.cc", "xa/b.c", "a"]);
    }

    #[test]
    fn star_stays_within_a_component() {
        check("*.rs", &["a.rs", ".rs", "a.rs.rs"], &["a/b.rs", "a.rsx"]);
        check("a/*/c", &["a/b/c"], &["a/c", "a/b/b/c"]);
        check("*a*b", &["ab", "xaybzb"], &["ba", "a/b"]);
    }

    #[test]
    fn question_mark_is_one_byte_but_not_a_slash() {
        check("a?c", &["abc"], &["ac", "a/c", "abbc"]);
    }

    #[test]
    fn classes() {
        check("[a-c]", &["a", "c"], &["d", "ab", ""]);
        check("[!a-c]", &["d"], &["a", "/"]);
        check("[^a]", &["b"], &["a", "/"]);
        check("[]a]", &["]", "a"], &["b"]);
        check("[a-]", &["a", "-"], &["b"]);
        check(r"[\]]", &["]"], &["\\"]);
        check("[[:digit:]x]", &["4", "x"], &["a", ":"]);
    }

    #[test]
    fn escapes_make_the_next_byte_literal() {
        check(r"\*", &["*"], &["a", r"\*"]);
    }

    #[test]
    fn double_star_as_a_component_crosses_directories() {
        check("**/a", &["a", "x/a", "x/y/a"], &["xa", "a/x"]);
        check("a/**", &["a/b", "a/b/c"], &["a", "ab"]);
        check("a/**/b", &["a/b", "a/x/b", "a/x/y/b"], &["ab", "a/xb"]);
        check("**/a*/b", &["ax/b", "a/c/ax/b"], &["a/c/b"]);
    }

    #[test]
    fn double_star_inside_a_component_is_a_plain_star() {
        check("a**b", &["ab", "axxb"], &["a/b"]);
    }

    #[test]
    fn malformed_globs_are_rejected() {
        assert_eq!(Glob::new(b"[a"), None);
        assert_eq!(Glob::new(br"a\"), None);
    }

    #[test]
    fn many_stars_do_not_blow_up() {
        // Naive recursion needs about 10^13 steps for this.
        let pattern = "*a".repeat(12) + "b";
        check(&pattern, &[], &[&"a".repeat(200)]);
    }
}
