//! Command-line flags and what they mean.

use std::path::PathBuf;

use clap::{ArgAction, Parser, ValueEnum};
use siftr::ignore::Rules;

/// Search files for lines that match a pattern.
///
/// Directories are searched recursively, skipping hidden files, binary files
/// and anything excluded by .gitignore. With no PATH, searches the current
/// directory, or standard input if something is piped in.
#[derive(Debug, Parser)]
#[command(version, max_term_width = 90)]
pub struct Args {
    /// A regular expression. With -e, this is the first PATH instead
    pub pattern: Option<String>,

    /// Files or directories to search; `-` is standard input
    pub paths: Vec<PathBuf>,

    /// A pattern to search for; may be repeated
    #[arg(
        short = 'e',
        long = "regexp",
        value_name = "PATTERN",
        allow_hyphen_values = true
    )]
    pub patterns: Vec<String>,

    /// Treat patterns as plain text
    #[arg(short = 'F', long)]
    pub fixed_strings: bool,

    /// Ignore case
    #[arg(short, long)]
    pub ignore_case: bool,

    /// Ignore case unless a pattern contains an uppercase letter
    #[arg(short = 'S', long, conflicts_with = "ignore_case")]
    pub smart_case: bool,

    /// Only match whole words
    #[arg(short, long)]
    pub word_regexp: bool,

    /// Select lines that do not match
    #[arg(short = 'v', long)]
    pub invert_match: bool,

    /// Stop after NUM matching lines in each file
    #[arg(short, long, value_name = "NUM")]
    pub max_count: Option<u64>,

    /// Show NUM lines after each match
    #[arg(short = 'A', long, value_name = "NUM")]
    pub after_context: Option<usize>,

    /// Show NUM lines before each match
    #[arg(short = 'B', long, value_name = "NUM")]
    pub before_context: Option<usize>,

    /// Show NUM lines before and after each match
    #[arg(
        short = 'C',
        long,
        value_name = "NUM",
        default_value_t = 0,
        hide_default_value = true
    )]
    pub context: usize,

    /// Print only a count of matching lines for each file
    #[arg(short, long)]
    pub count: bool,

    /// Print only the names of files with a match
    #[arg(short = 'l', long, conflicts_with = "count")]
    pub files_with_matches: bool,

    /// Print only the matching parts of a line
    #[arg(short, long)]
    pub only_matching: bool,

    /// Print nothing; exit with status 0 at the first match
    #[arg(short, long)]
    pub quiet: bool,

    /// Show line numbers (the default, except for standard input)
    #[arg(short = 'n', long)]
    pub line_number: bool,

    /// Do not show line numbers
    #[arg(short = 'N', long, conflicts_with = "line_number")]
    pub no_line_number: bool,

    /// Print each path once, above its matches (the default on a terminal)
    #[arg(long)]
    pub heading: bool,

    /// Print the path on every line
    #[arg(long, conflicts_with = "heading")]
    pub no_heading: bool,

    /// When to use colour
    #[arg(long, value_enum, value_name = "WHEN", default_value = "auto")]
    pub color: Color,

    /// Only search files matching GLOB, or not matching if it starts with `!`
    #[arg(short, long = "glob", value_name = "GLOB", allow_hyphen_values = true)]
    pub globs: Vec<String>,

    /// Only search files of a type, such as `rust` or `py`; may be repeated
    #[arg(short = 't', long = "type", value_name = "TYPE")]
    pub types: Vec<String>,

    /// Search hidden files and directories
    #[arg(short = '.', long)]
    pub hidden: bool,

    /// Search files that .gitignore and .ignore exclude
    #[arg(long)]
    pub no_ignore: bool,

    /// Search binary files as if they were text
    #[arg(short = 'a', long)]
    pub text: bool,

    /// Print results in path order. Holds all output until the search is done
    #[arg(long, action = ArgAction::SetTrue)]
    pub sort: bool,

    /// Number of threads [default: one per core]
    #[arg(short = 'j', long, value_name = "NUM")]
    pub threads: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Color {
    Auto,
    Always,
    Never,
}

const TYPES: &[(&str, &str)] = &[
    ("c", "*.c\n*.h"),
    ("cpp", "*.cc\n*.cpp\n*.cxx\n*.hh\n*.hpp\n*.hxx\n*.h"),
    ("css", "*.css\n*.scss"),
    ("go", "*.go"),
    ("html", "*.html\n*.htm"),
    ("java", "*.java"),
    ("js", "*.js\n*.jsx\n*.mjs\n*.cjs"),
    ("json", "*.json"),
    ("make", "Makefile\nmakefile\nGNUmakefile\n*.mk"),
    ("md", "*.md\n*.markdown"),
    ("py", "*.py\n*.pyi"),
    ("rb", "*.rb\nGemfile\nRakefile"),
    ("rust", "*.rs"),
    ("sh", "*.sh\n*.bash\n*.zsh"),
    ("toml", "*.toml"),
    ("ts", "*.ts\n*.tsx\n*.mts\n*.cts"),
    ("yaml", "*.yaml\n*.yml"),
];

impl Args {
    /// The file filters implied by `-t` and `-g`. A file must pass both.
    pub fn filters(&self) -> Result<Vec<Rules>, String> {
        let mut filters = vec![];
        if !self.types.is_empty() {
            let mut rules = Rules::default();
            for name in &self.types {
                let Some((_, globs)) = TYPES.iter().find(|(known, _)| known == name) else {
                    let known: Vec<&str> = TYPES.iter().map(|(name, _)| *name).collect();
                    return Err(format!(
                        "unknown type '{name}'; known: {}",
                        known.join(", ")
                    ));
                };
                rules.extend(globs.as_bytes());
            }
            filters.push(rules);
        }
        if !self.globs.is_empty() {
            filters.push(Rules::parse(self.globs.join("\n").as_bytes()));
        }
        Ok(filters)
    }
}
