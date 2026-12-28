//! Formats the results for one file into a byte buffer.

use crate::{matcher::Matcher, searcher::Event};

const PATH: &[u8] = b"\x1b[35m";
const NUMBER: &[u8] = b"\x1b[32m";
const MATCH: &[u8] = b"\x1b[1;31m";
const RESET: &[u8] = b"\x1b[0m";

#[derive(Clone, Copy, Debug, Default)]
pub struct Format {
    pub color: bool,
    /// Print the path once above its results rather than on every line.
    pub heading: bool,
    pub show_path: bool,
    pub line_numbers: bool,
    /// Print each match on a line of its own instead of the line around it.
    pub only_matching: bool,
}

/// Writes results for the file at `path` to the end of `out`.
pub struct Printer<'a> {
    pub format: Format,
    pub matcher: &'a Matcher,
    pub path: &'a [u8],
    pub out: &'a mut Vec<u8>,
}

impl Printer<'_> {
    pub fn event(&mut self, event: Event) {
        match event {
            Event::Gap => self.out.extend_from_slice(b"--\n"),
            Event::Context { .. } if self.format.only_matching => {}
            Event::Context { number, line } => {
                self.line_prefix(number, b'-');
                self.end_line(line);
            }
            Event::Match { number, line } if self.format.only_matching => {
                for_each_match(self.matcher, line, |start, end| {
                    self.line_prefix(number, b':');
                    self.styled(MATCH, &line[start..end]);
                    self.out.push(b'\n');
                });
            }
            Event::Match { number, line } => {
                self.line_prefix(number, b':');
                let mut plain_from = 0;
                if self.format.color {
                    for_each_match(self.matcher, line, |start, end| {
                        self.out.extend_from_slice(&line[plain_from..start]);
                        self.styled(MATCH, &line[start..end]);
                        plain_from = end;
                    });
                }
                self.end_line(&line[plain_from..]);
            }
        }
    }

    /// The path alone, on a line of its own.
    pub fn path_line(&mut self) {
        self.styled(PATH, self.path);
        self.out.push(b'\n');
    }

    pub fn count(&mut self, count: u64) {
        if self.format.show_path {
            self.styled(PATH, self.path);
            self.out.push(b':');
        }
        self.end_line(count.to_string().as_bytes());
    }

    pub fn binary_matches(&mut self) {
        self.styled(PATH, self.path);
        self.end_line(b": binary file matches");
    }

    fn line_prefix(&mut self, number: u64, separator: u8) {
        if self.format.show_path && !self.format.heading {
            self.styled(PATH, self.path);
            self.out.push(separator);
        }
        if self.format.line_numbers {
            self.styled(NUMBER, number.to_string().as_bytes());
            self.out.push(separator);
        }
    }

    fn styled(&mut self, style: &[u8], text: &[u8]) {
        if self.format.color {
            self.out.extend_from_slice(style);
        }
        self.out.extend_from_slice(text);
        if self.format.color {
            self.out.extend_from_slice(RESET);
        }
    }

    fn end_line(&mut self, text: &[u8]) {
        self.out.extend_from_slice(text);
        self.out.push(b'\n');
    }
}

/// Calls `f` with the bounds of every non-empty match in `line`.
fn for_each_match(matcher: &Matcher, line: &[u8], mut f: impl FnMut(usize, usize)) {
    let mut at = 0;
    while let Some((start, end)) = matcher.find_at(line, at) {
        if start < end {
            f(start, end);
        }
        // Step past an empty match so the search always advances.
        at = if start < end { end } else { end + 1 };
        if at > line.len() {
            break;
        }
    }
}
