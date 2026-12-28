//! Parses ignore files and decides which paths they exclude.

use std::{fs, os::unix::ffi::OsStrExt, path::Path, sync::Arc};

use memchr::memrchr;

use crate::glob::Glob;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The last rule to match excludes the path.
    Exclude,
    /// The last rule to match was a `!` rule.
    Include,
}

/// An ordered list of gitignore rules, all relative to the same directory.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    rules: Vec<Rule>,
}

#[derive(Clone, Debug)]
struct Rule {
    glob: Glob,
    verdict: Verdict,
    dir_only: bool,
    /// Match against the whole relative path rather than just the file name.
    anchored: bool,
}

impl Rules {
    pub fn parse(contents: &[u8]) -> Rules {
        let mut rules = Rules::default();
        rules.extend(contents);
        rules
    }

    /// Appends the rules in `contents`, which take precedence over earlier ones.
    pub fn extend(&mut self, contents: &[u8]) {
        let contents = contents.strip_prefix(b"\xef\xbb\xbf").unwrap_or(contents);
        self.rules
            .extend(contents.split(|&b| b == b'\n').filter_map(Rule::parse));
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Whether any rule is a plain one, as opposed to a `!` rule.
    pub fn has_plain_rule(&self) -> bool {
        self.rules
            .iter()
            .any(|rule| rule.verdict == Verdict::Exclude)
    }

    /// What the last matching rule says about `path`, if any rule matches.
    pub fn verdict(&self, path: &[u8], is_dir: bool) -> Option<Verdict> {
        let name = &path[memrchr(b'/', path).map_or(0, |i| i + 1)..];
        let matching = self.rules.iter().rev().find(|rule| {
            (is_dir || !rule.dir_only) && rule.glob.matches(if rule.anchored { path } else { name })
        });
        matching.map(|rule| rule.verdict)
    }
}

impl Rule {
    fn parse(line: &[u8]) -> Option<Rule> {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.starts_with(b"#") {
            return None;
        }
        let mut pattern = trim_trailing_spaces(line);
        let mut verdict = Verdict::Exclude;
        if let Some(rest) = pattern.strip_prefix(b"!") {
            (pattern, verdict) = (rest, Verdict::Include);
        }
        let mut dir_only = false;
        if let Some(rest) = pattern.strip_suffix(b"/") {
            (pattern, dir_only) = (rest, true);
        }
        let anchored = pattern.contains(&b'/');
        let pattern = pattern.strip_prefix(b"/").unwrap_or(pattern);
        if pattern.is_empty() {
            return None;
        }
        Some(Rule {
            glob: Glob::new(pattern)?,
            verdict,
            dir_only,
            anchored,
        })
    }
}

/// Removes trailing spaces, except one that is escaped with a backslash.
fn trim_trailing_spaces(line: &[u8]) -> &[u8] {
    let (mut end, mut i) = (0, 0);
    while i < line.len() {
        let kept = line[i] != b' ';
        // Step over whatever a backslash escapes, space or not.
        i += if line[i] == b'\\' { 2 } else { 1 };
        if kept {
            end = i.min(line.len());
        }
    }
    &line[..end]
}

/// The ignore rules in force in one directory: its own, then its parent's, and
/// so on. Sharing parents makes descending into a directory without an ignore
/// file free.
#[derive(Clone, Debug, Default)]
pub struct IgnoreStack(Option<Arc<Layer>>);

#[derive(Debug)]
struct Layer {
    rules: Rules,
    /// How much of a visited path to drop to make it relative to this layer.
    strip: usize,
    /// What to put in front instead, for layers above the root of the walk.
    prefix: Vec<u8>,
    parent: IgnoreStack,
}

/// Which files of interest a directory listing turned up. Knowing this avoids
/// a failed `open` for each kind of ignore file in every directory.
#[derive(Clone, Copy, Debug, Default)]
pub struct Present {
    pub git: bool,
    pub gitignore: bool,
    pub ignore: bool,
}

impl IgnoreStack {
    /// The rules that apply to `root` from the directories above it, if it is
    /// inside a git repository.
    pub fn above(root: &Path) -> IgnoreStack {
        let Ok(absolute) = root.canonicalize() else {
            return IgnoreStack::default();
        };
        if absolute.join(".git").exists() {
            return IgnoreStack::default();
        }
        let mut parents: Vec<&Path> = vec![];
        let in_repository = absolute.ancestors().skip(1).any(|dir| {
            parents.push(dir);
            dir.join(".git").exists()
        });
        if !in_repository {
            return IgnoreStack::default();
        }
        let mut stack = IgnoreStack::default();
        for dir in parents.into_iter().rev() {
            let present = Present {
                git: dir.join(".git").exists(),
                gitignore: true,
                ignore: true,
            };
            let below = absolute.strip_prefix(dir).expect("dir is an ancestor");
            let mut prefix = below.as_os_str().as_bytes().to_vec();
            prefix.push(b'/');
            stack = stack.push(read_rules(dir, present), strip_len(root), prefix);
        }
        stack
    }

    /// The rules in force inside `dir`, given those in force in its parent.
    pub fn enter(&self, dir: &Path, present: Present) -> IgnoreStack {
        // A nested repository answers only to its own rules, as with git.
        let outer = if present.git {
            IgnoreStack::default()
        } else {
            self.clone()
        };
        if !(present.git || present.gitignore || present.ignore) {
            return outer;
        }
        outer.push(read_rules(dir, present), strip_len(dir), vec![])
    }

    fn push(self, rules: Rules, strip: usize, prefix: Vec<u8>) -> IgnoreStack {
        if rules.is_empty() {
            return self;
        }
        IgnoreStack(Some(Arc::new(Layer {
            rules,
            strip,
            prefix,
            parent: self,
        })))
    }

    pub fn excludes(&self, path: &Path, is_dir: bool) -> bool {
        let path = path.as_os_str().as_bytes();
        let mut next = &self.0;
        while let Some(layer) = next {
            let below = &path[layer.strip..];
            let verdict = if layer.prefix.is_empty() {
                layer.rules.verdict(below, is_dir)
            } else {
                layer
                    .rules
                    .verdict(&[&layer.prefix, below].concat(), is_dir)
            };
            if let Some(verdict) = verdict {
                return verdict == Verdict::Exclude;
            }
            next = &layer.parent.0;
        }
        false
    }
}

/// The length of `dir` plus the separator that follows it in a joined path.
pub fn strip_len(dir: &Path) -> usize {
    let bytes = dir.as_os_str().as_bytes();
    bytes.len() + usize::from(!bytes.ends_with(b"/"))
}

/// Reads a directory's ignore files, lowest precedence first. Unreadable ones
/// are treated as empty.
fn read_rules(dir: &Path, present: Present) -> Rules {
    let mut rules = Rules::default();
    let sources = [
        (present.git, ".git/info/exclude"),
        (present.gitignore, ".gitignore"),
        (present.ignore, ".ignore"),
    ];
    for (_, name) in sources.into_iter().filter(|(present, _)| *present) {
        if let Ok(contents) = fs::read(dir.join(name)) {
            rules.extend(&contents);
        }
    }
    rules
}

#[cfg(test)]
mod tests {
    use super::Verdict::*;
    use super::*;

    fn verdict(rules: &str, path: &str) -> Option<Verdict> {
        let (path, is_dir) = path.strip_suffix('/').map_or((path, false), |p| (p, true));
        Rules::parse(rules.as_bytes()).verdict(path.as_bytes(), is_dir)
    }

    #[test]
    fn a_rule_without_a_slash_matches_at_any_depth() {
        assert_eq!(verdict("*.o\n", "a.o"), Some(Exclude));
        assert_eq!(verdict("*.o\n", "x/y/a.o"), Some(Exclude));
        assert_eq!(verdict("*.o\n", "a.c"), None);
    }

    #[test]
    fn a_rule_with_a_slash_is_anchored() {
        assert_eq!(verdict("/a", "a"), Some(Exclude));
        assert_eq!(verdict("/a", "x/a"), None);
        assert_eq!(verdict("x/a", "x/a"), Some(Exclude));
        assert_eq!(verdict("x/a", "y/x/a"), None);
    }

    #[test]
    fn a_trailing_slash_only_matches_directories() {
        assert_eq!(verdict("out/", "out/"), Some(Exclude));
        assert_eq!(verdict("out/", "x/out/"), Some(Exclude));
        assert_eq!(verdict("out/", "out"), None);
    }

    #[test]
    fn the_last_matching_rule_wins() {
        assert_eq!(verdict("*.o\n!keep.o", "keep.o"), Some(Include));
        assert_eq!(verdict("!keep.o\n*.o", "keep.o"), Some(Exclude));
    }

    #[test]
    fn comments_blanks_and_escapes() {
        assert_eq!(verdict("#a\n\n", "#a"), None);
        assert_eq!(verdict("\\#a", "#a"), Some(Exclude));
        assert_eq!(verdict("\\!a", "!a"), Some(Exclude));
        assert_eq!(verdict("a  \n", "a"), Some(Exclude));
        assert_eq!(verdict("a\\ \n", "a "), Some(Exclude));
        assert_eq!(verdict("a\r\n", "a"), Some(Exclude));
        assert_eq!(verdict("\u{feff}a\n", "a"), Some(Exclude));
    }

    #[test]
    fn malformed_rules_are_skipped() {
        assert_eq!(verdict("[a\nb", "b"), Some(Exclude));
    }
}
