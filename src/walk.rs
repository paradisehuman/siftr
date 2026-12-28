//! Visits every eligible file under a set of roots, on several threads.

use std::{
    fs, io,
    ops::ControlFlow,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::{Condvar, Mutex},
    thread,
};

use crate::ignore::{IgnoreStack, Present, Rules, Verdict, strip_len};

#[derive(Clone, Debug)]
pub struct WalkOptions {
    /// Visit files and directories whose names start with a dot.
    pub hidden: bool,
    /// Honour `.gitignore`, `.ignore` and `.git/info/exclude`, and skip `.git`.
    pub use_ignore_files: bool,
    pub threads: usize,
    /// Globs a file must pass, with the opposite sense to an ignore file: a
    /// plain rule selects files and a `!` rule rejects them.
    pub filters: Vec<Rules>,
}

#[derive(Debug)]
pub struct Found {
    pub path: PathBuf,
    /// The file was itself a root, rather than being found inside one.
    pub explicit: bool,
}

pub type WalkResult = Result<Found, (PathBuf, io::Error)>;

/// Calls a visitor for each file under `roots`, in no particular order.
///
/// `make_visitor` runs once on each thread, so a visitor can own scratch space.
/// The walk ends early once any visitor breaks.
pub fn walk<V>(roots: &[PathBuf], opts: &WalkOptions, make_visitor: impl Fn() -> V + Sync)
where
    V: FnMut(WalkResult) -> ControlFlow<()>,
{
    // Reversed because the queue is last in, first out.
    let queue = Queue::new(roots.iter().rev().cloned().map(Work::Root).collect());
    thread::scope(|scope| {
        for _ in 0..opts.threads.max(1) {
            scope.spawn(|| {
                let mut visit = make_visitor();
                while let Some(work) = queue.pop() {
                    let _done = Done(&queue);
                    if process(work, opts, &queue, &mut visit).is_break() {
                        queue.stop();
                    }
                }
            });
        }
    });
}

enum Work {
    Root(PathBuf),
    File(PathBuf),
    Directory {
        path: PathBuf,
        above: IgnoreStack,
        root_len: usize,
    },
}

fn process(
    work: Work,
    opts: &WalkOptions,
    queue: &Queue,
    visit: &mut impl FnMut(WalkResult) -> ControlFlow<()>,
) -> ControlFlow<()> {
    match work {
        Work::File(path) => visit(Ok(Found {
            path,
            explicit: false,
        })),
        Work::Root(path) => match fs::metadata(&path) {
            Err(error) => visit(Err((path, error))),
            Ok(metadata) if metadata.is_dir() => {
                let above = if opts.use_ignore_files {
                    IgnoreStack::above(&path)
                } else {
                    IgnoreStack::default()
                };
                let root_len = strip_len(&path);
                queue.push(vec![Work::Directory {
                    path,
                    above,
                    root_len,
                }]);
                ControlFlow::Continue(())
            }
            Ok(_) => visit(Ok(Found {
                path,
                explicit: true,
            })),
        },
        Work::Directory {
            path,
            above,
            root_len,
        } => {
            match read_directory(&path, &above, root_len, opts) {
                Ok(found) => queue.push(found),
                Err(error) => visit(Err((path, error)))?,
            }
            ControlFlow::Continue(())
        }
    }
}

/// Lists the eligible entries of one directory.
fn read_directory(
    dir: &Path,
    above: &IgnoreStack,
    root_len: usize,
    opts: &WalkOptions,
) -> io::Result<Vec<Work>> {
    let entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    let mut ignores = IgnoreStack::default();
    if opts.use_ignore_files {
        let mut present = Present::default();
        for entry in &entries {
            match entry.file_name().as_bytes() {
                b".git" => present.git = true,
                b".gitignore" => present.gitignore = true,
                b".ignore" => present.ignore = true,
                _ => {}
            }
        }
        ignores = above.enter(dir, present);
    }
    let mut found = Vec::with_capacity(entries.len());
    for entry in entries {
        let name = entry.file_name();
        if (!opts.hidden && name.as_bytes().starts_with(b"."))
            || (opts.use_ignore_files && name == ".git")
        {
            continue;
        }
        // This comes from the directory listing itself, without a `stat`.
        let kind = entry.file_type()?;
        if !kind.is_dir() && !kind.is_file() {
            continue;
        }
        let path = dir.join(name);
        if ignores.excludes(&path, kind.is_dir()) || !passes(&path, kind.is_dir(), root_len, opts) {
            continue;
        }
        found.push(if kind.is_dir() {
            Work::Directory {
                path,
                above: ignores.clone(),
                root_len,
            }
        } else {
            Work::File(path)
        });
    }
    Ok(found)
}

/// Whether a path gets through every filter.
fn passes(path: &Path, is_dir: bool, root_len: usize, opts: &WalkOptions) -> bool {
    let relative = &path.as_os_str().as_bytes()[root_len..];
    opts.filters
        .iter()
        .all(|rules| match rules.verdict(relative, is_dir) {
            Some(Verdict::Exclude) => true,
            Some(Verdict::Include) => false,
            // Something inside an unselected directory may still be selected.
            None => is_dir || !rules.has_plain_rule(),
        })
}

/// A shared stack of work that knows when all of it is finished.
///
/// Last in, first out keeps the walk roughly depth-first, so the queue holds
/// the siblings along a few paths rather than a whole level of the tree.
struct Queue {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    ready: Vec<Work>,
    /// Items that are ready or being processed. Zero means the walk is over,
    /// since only processing can add more.
    unfinished: usize,
}

impl Queue {
    fn new(ready: Vec<Work>) -> Queue {
        let unfinished = ready.len();
        Queue {
            state: Mutex::new(State { ready, unfinished }),
            changed: Condvar::new(),
        }
    }

    fn push(&self, mut work: Vec<Work>) {
        if work.is_empty() {
            return;
        }
        let mut state = self.state.lock().unwrap();
        // Once stopped there may be nobody left to do the work.
        if state.unfinished > 0 {
            state.unfinished += work.len();
            state.ready.append(&mut work);
            self.changed.notify_all();
        }
    }

    /// Waits for an item. Returns `None` once there will be no more.
    fn pop(&self) -> Option<Work> {
        let mut state = self.state.lock().unwrap();
        loop {
            if state.unfinished == 0 {
                return None;
            }
            if let Some(work) = state.ready.pop() {
                return Some(work);
            }
            state = self.changed.wait(state).unwrap();
        }
    }

    fn stop(&self) {
        let mut state = self.state.lock().unwrap();
        state.ready.clear();
        state.unfinished = 0;
        self.changed.notify_all();
    }
}

/// Marks one item as finished when dropped, even if the visitor panicked, so
/// that the other threads never wait for it.
struct Done<'q>(&'q Queue);

impl Drop for Done<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().unwrap();
        // Already zero if the walk was stopped.
        state.unfinished = state.unfinished.saturating_sub(1);
        if state.unfinished == 0 {
            self.0.changed.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::Path, sync::Mutex};

    use tempfile::TempDir;

    use super::*;

    const DEFAULT: WalkOptions = WalkOptions {
        hidden: false,
        use_ignore_files: true,
        threads: 4,
        filters: vec![],
    };

    /// Creates files from `(path, contents)` pairs. A path ending in `/` is a
    /// directory.
    fn tree(files: &[(&str, &str)]) -> TempDir {
        let dir = TempDir::new().unwrap();
        for (path, contents) in files {
            let full = dir.path().join(path);
            if path.ends_with('/') {
                fs::create_dir_all(full).unwrap();
            } else {
                fs::create_dir_all(full.parent().unwrap()).unwrap();
                fs::write(full, contents).unwrap();
            }
        }
        dir
    }

    /// Walks `root` and returns what was found relative to `base`, sorted.
    fn list(base: &Path, root: &str, opts: &WalkOptions) -> Vec<String> {
        let found = Mutex::new(vec![]);
        walk(&[base.join(root)], opts, || {
            |result: WalkResult| {
                let path = result.unwrap().path;
                let path = path
                    .strip_prefix(base)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .to_string();
                found.lock().unwrap().push(path);
                ControlFlow::Continue(())
            }
        });
        let mut found = found.into_inner().unwrap();
        found.sort();
        found
    }

    #[test]
    fn finds_files_in_nested_directories() {
        let t = tree(&[("a", ""), ("b/c", ""), ("b/d/e", ""), ("empty/", "")]);
        assert_eq!(list(t.path(), "", &DEFAULT), ["a", "b/c", "b/d/e"]);
    }

    #[test]
    fn hidden_files_are_skipped_unless_asked_for() {
        let t = tree(&[("a", ""), (".b", ""), (".c/d", ""), (".git/config", "")]);
        assert_eq!(list(t.path(), "", &DEFAULT), ["a"]);
        let hidden = WalkOptions {
            hidden: true,
            ..DEFAULT
        };
        assert_eq!(list(t.path(), "", &hidden), [".b", ".c/d", "a"]);
    }

    #[test]
    fn ignore_files_apply_below_their_directory_and_deeper_ones_win() {
        let t = tree(&[
            (".gitignore", "*.log\n/out/\n"),
            ("a.log", ""),
            ("out/a", ""),
            ("sub/.gitignore", "!keep.log\nx\n"),
            ("sub/keep.log", ""),
            ("sub/drop.log", ""),
            ("sub/x", ""),
            ("sub/out/a", ""),
            ("x", ""),
        ]);
        assert_eq!(
            list(t.path(), "", &DEFAULT),
            ["sub/keep.log", "sub/out/a", "x"]
        );
        let all = WalkOptions {
            use_ignore_files: false,
            ..DEFAULT
        };
        assert_eq!(list(t.path(), "", &all).len(), 7);
    }

    #[test]
    fn dot_ignore_overrides_gitignore() {
        let t = tree(&[
            (".gitignore", "a\n"),
            (".ignore", "!a\nb\n"),
            ("a", ""),
            ("b", ""),
        ]);
        assert_eq!(list(t.path(), "", &DEFAULT), ["a"]);
    }

    #[test]
    fn rules_from_parent_directories_apply_inside_a_repository() {
        let files = [
            (".gitignore", "*.log\n/sub/out\n"),
            ("sub/a.log", ""),
            ("sub/out", ""),
            ("sub/b", ""),
        ];
        let t = tree(&files);
        assert_eq!(
            list(t.path(), "sub", &DEFAULT),
            ["sub/a.log", "sub/b", "sub/out"]
        );
        fs::create_dir(t.path().join(".git")).unwrap();
        assert_eq!(list(t.path(), "sub", &DEFAULT), ["sub/b"]);
    }

    #[test]
    fn repository_exclude_file_is_honoured() {
        let t = tree(&[
            (".git/info/exclude", "a\n"),
            ("a", ""),
            ("b", ""),
            ("sub/a", ""),
        ]);
        assert_eq!(list(t.path(), "", &DEFAULT), ["b"]);
        assert!(list(t.path(), "sub", &DEFAULT).is_empty());
    }

    #[test]
    fn a_file_named_as_a_root_is_always_visited() {
        let t = tree(&[(".gitignore", "*\n"), (".a", "")]);
        assert_eq!(list(t.path(), ".a", &DEFAULT), [".a"]);
    }

    #[test]
    fn filters_select_and_reject_files() {
        let t = tree(&[("a.rs", ""), ("b.c", ""), ("d/e.rs", ""), ("gen/f.rs", "")]);
        let with = |rules: &str| WalkOptions {
            filters: vec![Rules::parse(rules.as_bytes())],
            ..DEFAULT
        };
        assert_eq!(
            list(t.path(), "", &with("*.rs")),
            ["a.rs", "d/e.rs", "gen/f.rs"]
        );
        assert_eq!(list(t.path(), "", &with("!*.rs")), ["b.c"]);
        assert_eq!(list(t.path(), "", &with("*.rs\n!gen")), ["a.rs", "d/e.rs"]);
    }

    #[test]
    fn symlinks_are_not_followed_unless_they_are_roots() {
        let t = tree(&[("d/a", "")]);
        std::os::unix::fs::symlink(t.path().join("d"), t.path().join("link")).unwrap();
        assert_eq!(list(t.path(), "", &DEFAULT), ["d/a"]);
        assert_eq!(list(t.path(), "link", &DEFAULT), ["link/a"]);
    }

    #[test]
    fn a_missing_root_is_reported() {
        let errors = Mutex::new(0);
        walk(&["/no/such/path".into()], &DEFAULT, || {
            |result: WalkResult| {
                assert!(result.is_err());
                *errors.lock().unwrap() += 1;
                ControlFlow::Continue(())
            }
        });
        assert_eq!(errors.into_inner().unwrap(), 1);
    }

    #[test]
    fn breaking_stops_the_walk() {
        let names: Vec<String> = (0..500).map(|i| format!("d{}/{i}", i % 20)).collect();
        let files: Vec<_> = names.iter().map(|n| (n.as_str(), "")).collect();
        let t = tree(&files);
        let seen = Mutex::new(0);
        walk(&[t.path().into()], &DEFAULT, || {
            |_: WalkResult| {
                *seen.lock().unwrap() += 1;
                ControlFlow::Break(())
            }
        });
        // Each thread can finish at most the file it already had in hand.
        assert!((1..=4).contains(&seen.into_inner().unwrap()));
    }
}
