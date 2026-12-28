#!/bin/sh
# Builds the benchmark corpus from the source of every crate in Cargo.lock:
#
#   tree/     five copies, in a git repository so that `git grep` can take part
#   big.txt   all of the tree's Rust code in a single file
#
#   bench/corpus.sh DIRECTORY
#
# Cargo.lock pins the versions, so everyone who runs this gets the same files.
set -eu

corpus=${1:?usage: bench/corpus.sh DIRECTORY}
[ ! -e "$corpus" ] || { echo "$corpus already exists" >&2; exit 1; }
tree=$corpus/tree
mkdir -p "$tree"
cargo vendor --locked --quiet "$tree/copy1" >/dev/null
# Nested ignore files would hide part of the corpus from some tools only.
find "$tree" \( -name .gitignore -o -name .ignore \) -exec rm {} +
for i in 2 3 4 5; do cp -R "$tree/copy1" "$tree/copy$i"; done
find "$tree" -name '*.rs' -print0 | sort -z | xargs -0 cat >"$corpus/big.txt"
git -C "$tree" init -q
git -C "$tree" add -A
echo "$(git -C "$tree" ls-files | wc -l) files, $(du -sh "$tree/copy1" | cut -f1) per copy; big.txt is $(du -h "$corpus/big.txt" | cut -f1)"
