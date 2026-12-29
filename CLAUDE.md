# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

siftr is a parallel, gitignore-aware `grep` in Rust. It is meant to be read in one sitting and to back every claim with a check: small and measured beats feature-complete. `docs/DESIGN.md` lists the goals and non-goals (no PCRE, multi-line matching, compressed files, non-UTF-8 encodings or Windows).

## Commands

```sh
cargo test --locked                               # everything
cargo test --lib glob::                           # one module's unit tests
cargo test --test cli standard_input              # command-line tests matching a name
cargo test --test git_differential                # compare the walker with git (needs `git`)
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
```

CI runs all of these on stable (tests on Linux and macOS), plus `cargo check --locked` on Rust 1.88. The minimum version is written in both `Cargo.toml` and `.github/workflows/ci.yml`; keep them in step.

Benchmarks need a release build and `rg` on the `PATH`:

```sh
cargo build --release
bench/corpus.sh /tmp/corpus                       # once; fails if the directory exists
bench/bench.py tools /tmp/corpus                  # against ripgrep, git grep and grep
bench/bench.py experiments /tmp/corpus mmap       # named patches only; omit the name for all
bench/bench.py sizes /tmp/corpus                  # reading against mapping, by file size
```

`uv run docs/demo/record.py` re-records the README's GIF from the release binary (macOS only).

## Architecture

The library crate (`src/lib.rs`) holds the parts; the binary (`main.rs`, `cli.rs`) wires them together. The modules are kept ignorant of each other on purpose: `searcher` knows nothing of files or output format, `walk` nothing of searching, `printer` nothing of threads. `main.rs` is the only place they meet: `walk` calls a per-thread visitor closure, which loads a file through `Contents`, runs `search`, feeds its `Event`s to a `Printer` that fills a buffer, and hands the buffer to `Output` for a single locked write.

Invariants that span files:

- **Matches never cross a newline.** `matcher::confine_to_line` rewrites the parsed regex so that nothing in it can match `\n`. `searcher` depends on this: it runs the regex over the whole buffer and looks for line boundaries only around a match, never re-checking. Any new way of building a pattern has to go through that rewrite.
- **The walk ends when `Queue::unfinished` reaches zero**, counting items both queued and in progress. A directory's children must be pushed before its own `Done` guard drops. A visitor returning `ControlFlow::Break` (closed output pipe, `--quiet` after a match) stops all threads.
- **Paths are matched as byte suffixes.** `ignore` and `walk` strip a precomputed length (`strip_len`) from the visited path rather than computing relative paths, so visited paths must stay joined onto the root as it was given. Layers above the root put a `prefix` in front instead.
- **`-g` and `-t` reuse `ignore::Rules` with the opposite sense**: a plain rule (`Verdict::Exclude`) selects a file and a `!` rule rejects it. See `walk::passes`.
- **Ignore precedence**, lowest to highest, is `.git/info/exclude`, `.gitignore`, `.ignore`, with deeper directories over shallower ones. A nested repository starts afresh. Ignore files above the root count only inside a git repository; those at or below it always count.
- **Files named on the command line are `explicit`**: they bypass ignore rules and filters, and a binary one is reported rather than skipped.
- **Exit status** is 0 for a match, 1 for none and 2 for any error, even if something matched (except with `--quiet`, where a match wins).

## Tests

Two parts are checked against an independent answer rather than only by example:

- `tests/git_differential.rs` builds random trees of ignore files and requires exactly the files `git ls-files` reports. Git is the authority on gitignore semantics. On failure the trees are kept and their path is printed.
- `searcher`'s unit tests compare `search` with a naive line-by-line version on random input. A new `SearchOptions` field needs handling in `naive` and a random value in that test.

`tests/cli.rs` runs the real binary. Its `stdout` helper adds `--sort`, since output order otherwise varies between runs.

## Performance changes

Performance claims in the README and code comments come from `bench/bench.py`, with results in `bench/results`. Rejected ideas are listed in the README under "What did not work"; check there before trying an optimisation. Each one is a patch in `bench/experiments` that applies to the commit in `bench/experiments/BASE`, not to `main`, so do not rebase them when the source changes.

## Releasing

Pushing a `v*` tag builds and publishes the release. The tag must match `version` in `Cargo.toml`, and the whole of `CHANGELOG.md` becomes the release notes.
