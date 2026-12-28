# Changelog

## 1.0.0

The first release.

- Parallel recursive search that honours `.gitignore`, `.ignore` and
  `.git/info/exclude`, and skips hidden and binary files.
- Regular expressions, fixed strings, whole words, ignore case and smart case,
  and several patterns at once.
- Context lines, counts, file names only, matching parts only, inverted matches
  and a limit per file.
- File selection by glob and by type.
- Colour and headings on a terminal, plain `path:line:text` when piped, and
  sorted output on request.
- Files of 4 MiB and up are memory-mapped.
