//! Finds matching lines, and the context around them, in a byte buffer.

use memchr::{memchr, memchr_iter, memrchr};

use crate::matcher::Matcher;

#[derive(Clone, Copy, Debug, Default)]
pub struct SearchOptions {
    /// Report lines that do *not* match.
    pub invert: bool,
    /// Lines of context to report before each match.
    pub before: usize,
    /// Lines of context to report after each match.
    pub after: usize,
    /// Stop after this many matching lines.
    pub max_count: Option<u64>,
    /// Work out line numbers. When false, every reported number is 0.
    pub line_numbers: bool,
}

/// Something found by [`search`]. Lines never include their terminator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event<'a> {
    Match {
        number: u64,
        line: &'a [u8],
    },
    Context {
        number: u64,
        line: &'a [u8],
    },
    /// Lines were skipped between the previous event and the next one. Only
    /// reported when context was asked for.
    Gap,
}

/// Runs `matcher` over `haystack`, calling `on_event` in line order. Returns
/// the number of matching lines.
///
/// The regex runs over the whole buffer, so lines that cannot match cost
/// nothing beyond the regex engine's own scan: line boundaries are only looked
/// for around a match, and newlines are only counted up to one.
pub fn search<'h>(
    matcher: &Matcher,
    opts: &SearchOptions,
    haystack: &'h [u8],
    on_event: impl FnMut(Event<'h>),
) -> u64 {
    let limit = opts.max_count.unwrap_or(u64::MAX);
    let mut reporter = Reporter {
        haystack,
        opts,
        on_event,
        reported_to: 0,
        counted_to: 0,
        number: 1,
        after_left: 0,
        any: false,
    };
    let mut lines = MatchingLines {
        matcher,
        haystack,
        at: 0,
    };
    let mut count = 0;
    if opts.invert {
        let mut at = 0;
        while count < limit && at < haystack.len() {
            // Every line between here and the next regex match is a result.
            let hit = lines.next().unwrap_or(Span {
                start: haystack.len(),
                next: haystack.len(),
            });
            while count < limit && at < hit.start {
                let next = line_end(haystack, at);
                reporter.matched(Span { start: at, next });
                count += 1;
                at = next;
            }
            if at == hit.start {
                at = hit.next;
            }
        }
    } else {
        while count < limit {
            let Some(line) = lines.next() else { break };
            reporter.matched(line);
            count += 1;
        }
    }
    reporter.finish();
    count
}

/// A line: `start` is its first byte, `next` the first byte of the line after.
#[derive(Clone, Copy)]
struct Span {
    start: usize,
    next: usize,
}

/// Iterates over the lines that contain a regex match.
struct MatchingLines<'m, 'h> {
    matcher: &'m Matcher,
    haystack: &'h [u8],
    at: usize,
}

impl Iterator for MatchingLines<'_, '_> {
    type Item = Span;

    fn next(&mut self) -> Option<Span> {
        // Also rejects the empty match just past a final newline, where there
        // is no line.
        if self.at >= self.haystack.len() {
            return None;
        }
        let (found, _) = self.matcher.find_at(self.haystack, self.at)?;
        if found == self.haystack.len() && self.haystack.ends_with(b"\n") {
            return None;
        }
        let start =
            memrchr(b'\n', &self.haystack[self.at..found]).map_or(self.at, |i| self.at + i + 1);
        self.at = line_end(self.haystack, found);
        Some(Span {
            start,
            next: self.at,
        })
    }
}

/// The offset just past the terminator of the line containing `at`.
fn line_end(haystack: &[u8], at: usize) -> usize {
    memchr(b'\n', &haystack[at..]).map_or(haystack.len(), |i| at + i + 1)
}

/// Surrounds matching lines with context and line numbers.
struct Reporter<'h, 'o, F> {
    haystack: &'h [u8],
    opts: &'o SearchOptions,
    on_event: F,
    /// Everything before this offset has been reported or skipped.
    reported_to: usize,
    /// `number` is the line number at this offset.
    counted_to: usize,
    number: u64,
    /// How much trailing context the previous match is still owed.
    after_left: usize,
    any: bool,
}

impl<'h, F: FnMut(Event<'h>)> Reporter<'h, '_, F> {
    fn matched(&mut self, line: Span) {
        self.trailing_context(line.start);
        let mut start = line.start;
        for _ in 0..self.opts.before {
            if start <= self.reported_to {
                break;
            }
            let previous = &self.haystack[self.reported_to..start - 1];
            start = memrchr(b'\n', previous).map_or(self.reported_to, |i| self.reported_to + i + 1);
        }
        let wants_context = self.opts.before + self.opts.after > 0;
        if wants_context && self.any && start > self.reported_to {
            (self.on_event)(Event::Gap);
        }
        while start < line.start {
            start = self.context(start);
        }
        let (number, text) = (self.number_at(line.start), self.text(line));
        (self.on_event)(Event::Match { number, line: text });
        self.reported_to = line.next;
        self.after_left = self.opts.after;
        self.any = true;
    }

    fn finish(&mut self) {
        self.trailing_context(self.haystack.len());
    }

    /// Reports context owed to the previous match, stopping at `limit`.
    fn trailing_context(&mut self, limit: usize) {
        while self.after_left > 0 && self.reported_to < limit {
            self.reported_to = self.context(self.reported_to);
            self.after_left -= 1;
        }
    }

    /// Reports the line at `start` as context and returns where it ends.
    fn context(&mut self, start: usize) -> usize {
        let line = Span {
            start,
            next: line_end(self.haystack, start),
        };
        let (number, text) = (self.number_at(start), self.text(line));
        (self.on_event)(Event::Context { number, line: text });
        line.next
    }

    fn number_at(&mut self, offset: usize) -> u64 {
        if !self.opts.line_numbers {
            return 0;
        }
        let skipped = &self.haystack[self.counted_to..offset];
        self.number += memchr_iter(b'\n', skipped).count() as u64;
        self.counted_to = offset;
        self.number
    }

    fn text(&self, line: Span) -> &'h [u8] {
        let bytes = &self.haystack[line.start..line.next];
        bytes.strip_suffix(b"\n").unwrap_or(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matcher::MatcherOptions;

    const DEFAULT: SearchOptions = SearchOptions {
        invert: false,
        before: 0,
        after: 0,
        max_count: None,
        line_numbers: true,
    };

    /// Renders events the way grep would: `1:match`, `2-context`, `--`.
    fn run(pattern: &str, opts: SearchOptions, haystack: &str) -> Vec<String> {
        run_with(&compile(pattern), opts, haystack)
    }

    fn compile(pattern: &str) -> Matcher {
        Matcher::new(&[pattern.into()], MatcherOptions::default()).unwrap()
    }

    fn run_with(matcher: &Matcher, opts: SearchOptions, haystack: &str) -> Vec<String> {
        let mut out = vec![];
        let count = search(matcher, &opts, haystack.as_bytes(), |event| {
            out.push(match event {
                Event::Match { number, line } => {
                    format!("{number}:{}", str::from_utf8(line).unwrap())
                }
                Event::Context { number, line } => {
                    format!("{number}-{}", str::from_utf8(line).unwrap())
                }
                Event::Gap => "--".into(),
            })
        });
        assert_eq!(count, out.iter().filter(|l| l.contains(':')).count() as u64);
        out
    }

    /// The obvious implementation: split into lines, test each on its own.
    fn naive(matcher: &Matcher, opts: SearchOptions, haystack: &str) -> Vec<String> {
        let mut lines: Vec<&str> = haystack.split('\n').collect();
        if lines.last() == Some(&"") {
            lines.pop();
        }
        let matched: Vec<usize> = (0..lines.len())
            .filter(|&i| matcher.find_at(lines[i].as_bytes(), 0).is_some() != opts.invert)
            .take(opts.max_count.unwrap_or(u64::MAX) as usize)
            .collect();
        let mut out = vec![];
        let mut last: Option<usize> = None;
        for (i, line) in lines.iter().enumerate() {
            let sep = if matched.contains(&i) {
                ':'
            } else if matched
                .iter()
                .any(|&m| i + opts.before >= m && i <= m + opts.after)
            {
                '-'
            } else {
                continue;
            };
            if opts.before + opts.after > 0 && last.is_some_and(|l| l + 1 != i) {
                out.push("--".into());
            }
            last = Some(i);
            out.push(format!("{}{sep}{}", i + 1, line));
        }
        out
    }

    #[test]
    fn reports_each_matching_line_once() {
        assert_eq!(run("a", DEFAULT, "a a\nb\nca\n"), ["1:a a", "3:ca"]);
    }

    #[test]
    fn last_line_needs_no_terminator() {
        assert_eq!(run("b", DEFAULT, "a\nb"), ["2:b"]);
    }

    #[test]
    fn an_empty_match_does_not_invent_a_line_after_the_last_newline() {
        assert_eq!(run("x*", DEFAULT, "a\n\n"), ["1:a", "2:"]);
        assert!(run("x*", DEFAULT, "").is_empty());
    }

    #[test]
    fn invert_reports_the_other_lines() {
        let opts = SearchOptions {
            invert: true,
            ..DEFAULT
        };
        assert_eq!(run("a", opts, "a\nb\n\na\nc"), ["2:b", "3:", "5:c"]);
    }

    #[test]
    fn overlapping_context_is_merged_and_gaps_are_marked() {
        let opts = SearchOptions {
            before: 1,
            after: 1,
            ..DEFAULT
        };
        assert_eq!(
            run("x", opts, "1\nx\n3\nx\n5\n6\n7\nx\n"),
            ["1-1", "2:x", "3-3", "4:x", "5-5", "--", "7-7", "8:x"]
        );
    }

    #[test]
    fn max_count_stops_but_keeps_trailing_context() {
        let opts = SearchOptions {
            max_count: Some(1),
            after: 1,
            ..DEFAULT
        };
        assert_eq!(run("x", opts, "x\nx\nx\n"), ["1:x", "2-x"]);
    }

    #[test]
    fn max_count_of_zero_finds_nothing() {
        assert!(
            run(
                "x",
                SearchOptions {
                    max_count: Some(0),
                    ..DEFAULT
                },
                "x\n"
            )
            .is_empty()
        );
    }

    #[test]
    fn agrees_with_a_naive_line_by_line_search() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut random = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let patterns = [
            "a", "ab|b$", "^$", "^", "$", "a*", "[^a]", r"\Ab", r"a\z", r"\s", r"\bb\b",
        ];
        let matchers = patterns.map(compile);
        for _ in 0..20_000 {
            let len = random(24);
            let haystack: String = (0..len)
                .map(|_| ['a', 'b', ' ', '\n', '\n'][random(5) as usize])
                .collect();
            let which = random(patterns.len() as u64) as usize;
            let opts = SearchOptions {
                invert: random(2) == 0,
                before: random(3) as usize,
                after: random(3) as usize,
                max_count: [None, Some(random(4))][random(2) as usize],
                line_numbers: true,
            };
            assert_eq!(
                run_with(&matchers[which], opts, &haystack),
                naive(&matchers[which], opts, &haystack),
                "pattern {:?}, haystack {haystack:?}, {opts:?}",
                patterns[which]
            );
        }
    }
}
