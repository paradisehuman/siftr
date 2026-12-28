mod cli;

use std::{
    fs::{self, File},
    io::{self, IsTerminal, Read, Write},
    ops::ControlFlow,
    os::unix::{ffi::OsStrExt, fs::FileTypeExt},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread,
};

use clap::Parser;
use siftr::{
    matcher::{Case, Matcher, MatcherOptions},
    printer::{Format, Printer},
    searcher::{SearchOptions, search},
    walk::{Found, WalkOptions, walk},
};

use cli::{Args, Color};

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("siftr: {message}");
            ExitCode::from(2)
        }
    }
}

fn run(mut args: Args) -> Result<ExitCode, String> {
    let mut patterns = std::mem::take(&mut args.patterns);
    let mut paths = std::mem::take(&mut args.paths);
    match args.pattern.take() {
        Some(first) if patterns.is_empty() => patterns.push(first),
        Some(first) => paths.insert(0, first.into()),
        None if patterns.is_empty() => return Err("no pattern given; try --help".into()),
        None => {}
    }
    let case = match (args.ignore_case, args.smart_case) {
        (true, _) => Case::Insensitive,
        (_, true) => Case::Smart,
        _ => Case::Sensitive,
    };
    let options = MatcherOptions {
        case,
        fixed: args.fixed_strings,
        word: args.word_regexp,
    };
    let matcher = Matcher::new(&patterns, options)?;

    let implicit_root = paths.is_empty();
    let use_stdin = if implicit_root {
        stdin_has_data()
    } else {
        paths == [Path::new("-")]
    };
    if implicit_root {
        paths.push(".".into());
    }
    let one_file = use_stdin || (paths.len() == 1 && !paths[0].is_dir());
    let terminal = io::stdout().is_terminal();
    let color = match args.color {
        Color::Always => true,
        Color::Never => false,
        Color::Auto => terminal && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty()),
    };
    let format = Format {
        color,
        heading: !one_file && (args.heading || (terminal && !args.no_heading)),
        show_path: !one_file,
        line_numbers: args.line_number || !(args.no_line_number || use_stdin),
        only_matching: args.only_matching,
    };
    let only_first = args.quiet || args.files_with_matches;
    let lines_wanted = !only_first && !args.count;
    let context = if lines_wanted && !args.only_matching {
        args.context
    } else {
        0
    };
    let search_options = SearchOptions {
        invert: args.invert_match,
        before: args
            .before_context
            .filter(|_| lines_wanted)
            .unwrap_or(context),
        after: args
            .after_context
            .filter(|_| lines_wanted)
            .unwrap_or(context),
        max_count: if only_first {
            Some(args.max_count.unwrap_or(1).min(1))
        } else {
            args.max_count
        },
        line_numbers: format.line_numbers && lines_wanted,
    };
    let walk_options = WalkOptions {
        hidden: args.hidden,
        use_ignore_files: !args.no_ignore,
        threads: args
            .threads
            .unwrap_or_else(|| thread::available_parallelism().map_or(1, usize::from)),
        filters: args.filters()?,
    };
    let output = Output {
        sorted: args.sort.then(|| Mutex::new(vec![])),
        separator: match () {
            () if !lines_wanted => b"",
            () if format.heading => b"\n",
            () if search_options.before + search_options.after > 0 => b"--\n",
            () => b"",
        },
        printed_any: Mutex::new(false),
    };
    let app = App {
        args: &args,
        format,
        search_options,
        output,
        strip_dot: implicit_root,
        matched: AtomicBool::new(false),
        failed: AtomicBool::new(false),
    };

    if use_stdin {
        let mut haystack = vec![];
        io::stdin()
            .read_to_end(&mut haystack)
            .map_err(|e| format!("standard input: {e}"))?;
        let _ = app.search_bytes(
            &matcher,
            Path::new("(standard input)"),
            true,
            &haystack,
            &mut vec![],
        );
    } else {
        walk(&paths, &walk_options, || {
            // Clones do not share the regex engine's scratch space, so threads
            // never contend for it.
            let matcher = matcher.clone();
            let (mut haystack, mut out) = (vec![], vec![]);
            let app = &app;
            move |found| {
                let result = found.and_then(|found| match read(&found.path, &mut haystack) {
                    Ok(()) => Ok(found),
                    Err(error) => Err((found.path, error)),
                });
                match result {
                    Ok(Found { path, explicit }) => {
                        app.search_bytes(&matcher, &path, explicit, &haystack, &mut out)
                    }
                    Err((path, error)) => {
                        app.failed.store(true, Relaxed);
                        eprintln!("siftr: {}: {error}", path.display());
                        ControlFlow::Continue(())
                    }
                }
            }
        });
    }
    app.output.finish();

    let (matched, failed) = (app.matched.into_inner(), app.failed.into_inner());
    Ok(ExitCode::from(match (matched, failed) {
        (true, _) if args.quiet => 0,
        (_, true) => 2,
        (true, false) => 0,
        (false, false) => 1,
    }))
}

/// Everything the search threads share.
struct App<'a> {
    args: &'a Args,
    format: Format,
    search_options: SearchOptions,
    output: Output,
    /// Nobody typed the leading `./`, so do not print it.
    strip_dot: bool,
    matched: AtomicBool,
    failed: AtomicBool,
}

impl App<'_> {
    fn search_bytes(
        &self,
        matcher: &Matcher,
        path: &Path,
        explicit: bool,
        haystack: &[u8],
        out: &mut Vec<u8>,
    ) -> ControlFlow<()> {
        let binary = !self.args.text && is_binary(haystack);
        if binary && !explicit {
            return ControlFlow::Continue(());
        }
        out.clear();
        let mut options = self.search_options;
        let shown = if self.strip_dot {
            path.strip_prefix(".").unwrap_or(path)
        } else {
            path
        };
        let mut printer = Printer {
            format: self.format,
            matcher,
            path: shown.as_os_str().as_bytes(),
            out,
        };
        let summary = self.args.quiet || self.args.files_with_matches || self.args.count;
        let count = if summary || binary {
            if !self.args.count {
                options.max_count = Some(options.max_count.unwrap_or(1).min(1));
            }
            search(matcher, &options, haystack, |_| {})
        } else {
            if self.format.heading {
                printer.path_line();
            }
            search(matcher, &options, haystack, |event| printer.event(event))
        };
        if count == 0 {
            return ControlFlow::Continue(());
        }
        self.matched.store(true, Relaxed);
        if self.args.quiet {
            return ControlFlow::Break(());
        } else if self.args.files_with_matches {
            printer.path_line();
        } else if self.args.count {
            printer.count(count);
        } else if binary {
            printer.binary_matches();
        }
        self.output.write(shown, out)
    }
}

/// A path and everything to print for it.
type FileOutput = (PathBuf, Vec<u8>);

/// Where each file's finished output goes.
struct Output {
    /// With `--sort`, results wait here until the search is over.
    sorted: Option<Mutex<Vec<FileOutput>>>,
    /// Printed between one file's output and the next.
    separator: &'static [u8],
    /// Held while writing, so that files are never interleaved.
    printed_any: Mutex<bool>,
}

impl Output {
    /// Breaks if nobody is reading the output any more.
    fn write(&self, path: &Path, bytes: &[u8]) -> ControlFlow<()> {
        if let Some(sorted) = &self.sorted {
            sorted.lock().unwrap().push((path.into(), bytes.into()));
            return ControlFlow::Continue(());
        }
        self.print(bytes)
    }

    fn print(&self, bytes: &[u8]) -> ControlFlow<()> {
        let mut printed_any = self.printed_any.lock().unwrap();
        let mut stdout = io::stdout().lock();
        let separator: &[u8] = if *printed_any { self.separator } else { b"" };
        *printed_any = true;
        match stdout
            .write_all(separator)
            .and_then(|()| stdout.write_all(bytes))
        {
            Ok(()) => ControlFlow::Continue(()),
            Err(_) => ControlFlow::Break(()),
        }
    }

    fn finish(&self) {
        if let Some(sorted) = &self.sorted {
            let mut results = std::mem::take(&mut *sorted.lock().unwrap());
            results.sort();
            let _ = results.iter().try_for_each(|(_, bytes)| self.print(bytes));
        }
    }
}

fn read(path: &Path, haystack: &mut Vec<u8>) -> io::Result<()> {
    haystack.clear();
    File::open(path)?.read_to_end(haystack).map(drop)
}

/// A NUL byte near the start means binary. This is the rule git uses.
fn is_binary(haystack: &[u8]) -> bool {
    memchr::memchr(0, &haystack[..haystack.len().min(8000)]).is_some()
}

/// Whether standard input is a pipe, socket or file, as opposed to a terminal
/// or `/dev/null`.
fn stdin_has_data() -> bool {
    fs::metadata("/dev/stdin").is_ok_and(|m| {
        let kind = m.file_type();
        kind.is_fifo() || kind.is_file() || kind.is_socket()
    })
}
