# siftr

[![CI](https://github.com/paradisehuman/siftr/actions/workflows/ci.yml/badge.svg)](https://github.com/paradisehuman/siftr/actions/workflows/ci.yml)

A fast, parallel, gitignore-aware `grep`, in about 1,400 lines of Rust
(not counting tests and comments).

![siftr searching its own source code](docs/demo/demo.gif)

siftr searches a source tree on every core, skips what `.gitignore` tells it to,
and prints results you can read or pipe. It is a small project that takes its
claims seriously: which files it searches is checked against `git`, which lines
it finds is checked against a naive search, and every speed claim below comes
with the script that measured it, including the ideas that did not work.

If you need a search tool for daily use, use
[ripgrep](https://github.com/BurntSushi/ripgrep), which does far more. If you
want to see how such a tool works, this one can be read in one sitting.

## Install

Download a binary for Linux (x86-64) or macOS (Apple silicon) from the
[releases page](https://github.com/paradisehuman/siftr/releases), or build it
with Rust 1.88 or later:

```sh
cargo install --git https://github.com/paradisehuman/siftr
```

The macOS binary isn't notarized by Apple, so macOS may block it if you download
it in a browser. Building with `cargo install` avoids that. To use the download
anyway, run it once, then choose Open Anyway in System Settings → Privacy &
Security.

## Use

```sh
siftr 'fn \w+_rules'            # search the current directory
siftr -i todo src docs          # ignore case, search two directories
siftr -t rust -g '!gen' unwrap  # Rust files only, but nothing under gen/
siftr -C2 panic src/main.rs     # two lines of context
siftr -l -w unsafe              # just the names of files containing the word
git diff | siftr '^\+.*dbg!'    # search standard input
```

`siftr --help` lists every flag. The short ones mean what they mean in `grep`.
The exit status is 0 if something matched, 1 if nothing did and 2 on error.

## Architecture

```mermaid
flowchart LR
    args([arguments]) --> cli[cli]
    cli -->|patterns| matcher[matcher<br/>one line-safe regex]
    cli -->|paths, globs| queue

    subgraph walk [walk: N threads]
        queue[(shared stack<br/>of work)] -->|directory| list[list entries]
        list --> ignore[ignore + glob<br/>drop excluded paths]
        ignore -->|files and<br/>subdirectories| queue
        queue -->|file| read[contents<br/>read or map]
        read --> searcher[searcher<br/>whole-buffer search]
        searcher -->|matches, context| printer[printer<br/>format one file]
    end

    matcher -.->|a clone per thread| searcher
    printer -->|one write<br/>per file| out([standard output])
```

Each thread takes an item off a shared stack. A directory is listed, filtered
and turned into more items; a file is searched and its results are formatted
into a buffer that is written in one go. The walk is over when no item is queued
or in progress.

| Module | Job |
|---|---|
| [`matcher`](src/matcher.rs) | Turn patterns and flags into one regex that cannot match across lines |
| [`searcher`](src/searcher.rs) | Find matching lines, context and line numbers in a buffer |
| [`glob`](src/glob.rs) | Match one gitignore-style glob |
| [`ignore`](src/ignore.rs) | Parse ignore files and layer them by directory |
| [`walk`](src/walk.rs) | Visit every eligible file, in parallel |
| [`contents`](src/contents.rs) | Read a small file, map a large one |
| [`printer`](src/printer.rs) | Format one file's results |
| [`main`](src/main.rs), [`cli`](src/cli.rs) | Flags, wiring, output and exit status |

## Design decisions

**Search the file, not its lines.** Most lines do not match, so splitting a file
into lines first is wasted work. siftr runs the regex over the whole file and
looks for line boundaries only around a match.

**Make the regex line-safe up front.** Searching a whole file has a trap:
`a[^z]*` would run past the end of its line. Rather than check every match
afterwards, siftr rewrites the parsed pattern so that nothing in it can match a
newline. It then never needs to look at a match twice. A pattern that requires a
newline is reported as an error rather than silently never matching.

**Borrow the regex engine, write the rest.** `regex-automata` and `memchr` are
excellent, and a homemade engine would have been slower and most of the project.
The walker, ignore rules, searcher and printer are what make this a search tool,
so those are written here.

**Let git say what git ignores.** The gitignore format is full of corner cases,
and a hand-written list of tests only covers the ones its author knows. A test
builds 300 random directory trees with random ignore files and checks that siftr
selects exactly the files that `git ls-files` does.

**Globs without exponential blow-up.** A recursive matcher can take practically
forever on a pattern like `*a*a*a*a*b`. siftr's only ever retries from the latest
`*` and the latest `**/`, which is enough, and keeps the cost polynomial.

**Write each file's results at once.** Threads format into their own buffers and
hold the output lock for a single write. Files are never interleaved, though
their order varies between runs. `--sort` fixes the order, at the price of
holding all output until the end.

**Read small files, map large ones.** Reading copies the file, mapping it costs
page faults. Measurements put the break-even point between 1 and 4 MiB, so files
from 4 MiB up are mapped. The catch is that if another program truncates a mapped
file during the search, the operating system kills siftr. It never writes
anything, so all that is lost is the search.

### Where it differs from ripgrep

- `.gitignore` files count even outside a git repository.
- A file is binary if there is a NUL in its first 8,000 bytes, which is git's
  rule. ripgrep looks at the whole file.
- Your global gitignore (`core.excludesFile`) is not read.
- Files are assumed to be UTF-8 or another superset of ASCII. UTF-16 files look
  binary and are skipped.
- An idle socket on standard input, which editors and other tools tend to leave
  there, is not waited for. Use `-` to read from one.
- Windows is not supported.

## Benchmarks

Measured on an M1 Pro (10 cores, 16 GB) with macOS 27.3, ripgrep 16.0.0, git
2.54.0 and the `grep` that comes with macOS. Times are medians with a warm page
cache, and the best in each row is bold. The machine was in ordinary use, so the
tools took turns, one run each per round, to share any disturbance equally.
Before timing, siftr's and ripgrep's output was compared for each query and was
identical.

**A source tree:** 14,790 files, 385 MB.

| Query | Matching lines | siftr | ripgrep | git grep |
|---|--:|--:|--:|--:|
| `zzyzx_none` | 0 | 277 ms | 269 ms | **228 ms** |
| `PM_RESUME` | 15 | 279 ms | 267 ms | **223 ms** |
| `-i pm_resume` | 15 | 277 ms | 263 ms | **247 ms** |
| `SOCKET_ERROR\|EPOLLWAKEUP\|O_CLOEXEC` | 860 | 270 ms | **263 ms** | 1,209 ms |
| `[A-Z]+_SUSPEND` | 1,825 | 278 ms | **269 ms** | 944 ms |
| `-w unsafe` | 179,185 | 267 ms | 266 ms | **250 ms** |
| `return` | 29,665 | 272 ms | 272 ms | **226 ms** |

**One large file:** 339 MB of Rust.

| Query | Matching lines | siftr | ripgrep | grep |
|---|--:|--:|--:|--:|
| `zzyzx_none` | 0 | **38 ms** | 55 ms | 1,002 ms |
| `PM_RESUME` | 15 | **48 ms** | 58 ms | 1,647 ms |
| `-i pm_resume` | 15 | **70 ms** | 84 ms | 7,187 ms |
| `SOCKET_ERROR\|EPOLLWAKEUP\|O_CLOEXEC` | 860 | **72 ms** | 84 ms | 7,814 ms |
| `[A-Z]+_SUSPEND` | 1,820 | **49 ms** | 57 ms | 6,284 ms |
| `-w unsafe` | 178,970 | **83 ms** | 87 ms | 3,108 ms |
| `return` | 29,290 | **55 ms** | 62 ms | 1,940 ms |

What this does and does not show:

- On a tree, siftr and ripgrep are about even, with ripgrep up to 5% ahead.
  Neither is limited by searching. siftr spends about 75 ms of CPU time in its own
  code and over 2,000 ms in the kernel. Opening a file takes about 25 µs here,
  reading it 4 µs, and going from one thread to ten only halves the total while
  more than tripling the time spent in the kernel. Linux may well look
  different; it was not measured.
- `git grep` wins on simple patterns. It takes the list of files from its index
  instead of walking the tree. On harder patterns its regex engine is slower.
- On a large file siftr is ahead of ripgrep, but ripgrep also does more: for one,
  it looks for NUL bytes in the whole file rather than the first 8,000 bytes.

### What did not work

Each idea was built and timed against the same baseline. The numbers are run
time relative to that baseline, for a pattern with no matches and one with many.
Below 1 is faster. Differences of up to about 4% can be noise.

| Idea | Tree | Large file | Verdict |
|---|--:|--:|---|
| [Map every file instead of reading it](bench/experiments/mmap.patch) | 1.00, 0.97 | 0.55, 0.61 | **Kept for files of 4 MiB and up.** A sweep over file sizes showed mapping 5–6% slower at 256 KiB and 1 MiB, 28% faster at 4 MiB and 43% faster at 16 MiB |
| [Run the regex on each line separately](bench/experiments/line-by-line.patch) | 0.99, 0.96 | 3.49, 2.97 | Rejected. It is how one would write this first. The tree hides the cost, since opening files dominates, but it uses about 3.5 times the user CPU |
| [Give each thread its own queue and let idle ones steal (`crossbeam-deque`)](bench/experiments/work-stealing.patch) | 0.96, 0.98 | 1.04, 1.04 | Rejected. The only idea that was faster on the tree in every run, but by 2–6%, which does not pay for another dependency and idle threads that poll |
| [Ask for the file size, then read exactly that much](bench/experiments/exact-read.patch) | 1.01, 1.01 | 1.31, 1.22 | Rejected. Saves a system call per file, which does not show. Slower on a large file, probably because the buffer has to be zeroed first |
| [Take up to 32 items off the queue per lock](bench/experiments/batch-pop.patch) | 1.01, 1.00 | 1.03, 1.01 | Rejected. The lock was never the bottleneck |
| [Search a directory's files on the thread that listed it](bench/experiments/inline-files.patch) | 0.99, 1.00 | 0.99, 0.98 | Rejected. No faster, and one huge directory would keep one thread busy while the rest wait |
| [Collect 64 KiB of output before taking the output lock](bench/experiments/batched-output.patch) | 1.01, 1.01 | 0.98, 0.99 | Rejected. No faster, and results would show up later |
| [Look for a NUL in the first 8,000 bytes before reading the rest](bench/experiments/early-binary-check.patch) | 1.01, 1.01 | 0.99, 0.99 | Rejected. Source trees have too few large binaries for it to matter |
| [Share one compiled regex between threads instead of cloning it](bench/experiments/shared-regex.patch) | 1.01, 1.01 | 1.00, 0.98 | No difference. The clone stays, as it rules out contention for the engine's scratch space |
| *The baseline again, to show the noise* | 1.02, 1.01 | 0.99, 0.99 | |

One more was dropped after [a quick test](bench/experiments/openat.py): opening
files relative to their directory's handle instead of by path. It was about 26%
slower per file, since every directory needs a handle of its own and holds only
three files on average.

The lesson was to measure before optimising. Most of these looked like obvious
wins, and most of them sped up something that was already almost free.

### Run them yourself

```sh
cargo build --release
bench/corpus.sh /tmp/corpus             # the crates in Cargo.lock, five times over
bench/bench.py tools /tmp/corpus        # about four minutes, mostly macOS grep
bench/bench.py experiments /tmp/corpus  # about three minutes
bench/bench.py sizes /tmp/corpus        # where mapping overtakes reading
```

The numbers above are from [`bench/results`](bench/results).

## Develop

```sh
cargo test                                 # unit, command-line and git comparison tests
cargo clippy --all-targets -- -D warnings
cargo build --release && uv run docs/demo/record.py   # re-record the demo (macOS)
```

CI runs the tests on Linux and macOS, the lints, and a build with the oldest
supported Rust. Pushing a `v*` tag builds the binaries and publishes a release.

## License

[MIT](LICENSE)
