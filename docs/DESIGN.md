# siftr: design

**What:** a recursive, line-oriented search tool in the grep family, written in Rust.
**Why:** a small codebase that shows how a fast search tool works, with every
performance claim backed by a measurement someone else can re-run.

## Goals

- Correct first: agree with `grep` on which lines match, and with `git` on which
  files are ignored. Both are checked by differential tests.
- Fast on source trees: use every core, never do per-line work on lines that
  cannot match.
- Small enough to read in one sitting.

## Non-goals

- Replacing ripgrep. No PCRE, multi-line matching, compressed files, or
  encodings other than UTF-8/ASCII-compatible bytes.
- Windows support is not claimed, because it is not tested.

## Approaches considered

| Approach | Trade-off | Verdict |
|---|---|---|
| Glue together ripgrep's own crates (`grep`, `ignore`) | Least code, but nothing of interest is ours | No |
| Write everything, including the regex engine | A regex engine is a project of its own and would dominate this one | No |
| Take the regex engine and SIMD byte search from crates; write the walker, ignore rules, searcher and printer | Effort goes into the parts that make a *search tool* | **Chosen** |

## Parts

| Module | Responsibility | Knows nothing about |
|---|---|---|
| `matcher` | Turn patterns and flags into one line-safe regex | files, output |
| `searcher` | Find matching and context lines in a byte buffer | files, output format |
| `contents` | Read or map a file | what is in it |
| `glob` | Match one gitignore-style glob against a path | ignore files |
| `ignore` | Parse ignore files; decide whether a path is ignored | threads |
| `walk` | Visit every eligible file on N threads | searching |
| `printer` | Format results for one file into a buffer | threads |
| `cli` / `main` | Flags, wiring, exit codes | |

## Behaviour that must hold

- Exit status: 0 if something matched, 1 if nothing did, 2 on error.
- A file's output is never interleaved with another file's.
- Output piped elsewhere is `path:line:text`, with no colour.
