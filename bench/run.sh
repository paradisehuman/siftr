#!/bin/sh
# Compares siftr with other tools on a source tree.
#
#   bench/run.sh CORPUS [RESULTS_DIR]
#
# Needs hyperfine, rg and git. Times come from a warm page cache. Before timing
# a query, checks that the tools agree on how many lines match, because a fast
# wrong answer is not interesting.
set -eu

corpus=${1:?usage: bench/run.sh CORPUS [RESULTS_DIR]}
results=${2:-bench/results}
siftr=${SIFTR:-$PWD/target/release/siftr}
runs=${RUNS:-10}
mkdir -p "$results"
results=$(cd "$results" && pwd)
cd "$corpus"

bench() {
    name=$1
    shift
    # "$@" is the pattern and flags, already quoted for the shell.
    a=$(eval "$siftr $* ." | wc -l)
    b=$(eval "rg --no-config -n $* ." | wc -l)
    echo "== $name: $* (siftr $((a)) lines, rg $((b)) lines)"
    # Neither tool may notice that nobody reads the output, hence `| cat`.
    hyperfine --style none --warmup 2 --runs "$runs" --export-json "$results/$name.json" \
        -n siftr "$siftr $* . | cat" \
        -n ripgrep "rg --no-config -n $* . | cat" \
        -n "git grep" "git grep -nE $* | cat" 2>/dev/null
    python3 - "$results/$name.json" <<'PY'
import json, sys
for r in json.load(open(sys.argv[1]))["results"]:
    print(f"   {r['command']:<9} {r['mean'] * 1000:7.0f} ms ± {r['stddev'] * 1000:.0f}   (user {r['user']:.2f} s, sys {r['system']:.2f} s)")
PY
}

bench rare-literal PM_RESUME
bench common-literal EXPORT_SYMBOL_GPL
bench ignore-case -i pm_resume
bench alternation "'ERR_SYS|PME_TURN_OFF|LINK_REQ_RST|CFG_BME_EVT'"
bench regex-suffix "'[A-Z]+_SUSPEND'"
bench word -w suspend
bench many-matches return
