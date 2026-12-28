#!/usr/bin/env python3
"""Times siftr against other tools, and against rejected versions of itself.

    bench/corpus.sh DIR              build the corpus (once)
    bench/bench.py tools DIR         siftr, ripgrep, git grep and the system's grep
    bench/bench.py experiments DIR   every patch in bench/experiments

Contenders take turns, one run each per round, so that anything that drifts
(temperature, other processes) affects all of them alike. Output is read through
a pipe and thrown away. The page cache is warm. Reported times are medians.
"""

import argparse
import json
import os
import shlex
import statistics
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent

TOOL_QUERIES = {
    "no match": "zzyzx_none",
    "rare literal": "PM_RESUME",
    "ignore case": "-i pm_resume",
    "alternation": "-E 'SOCKET_ERROR|EPOLLWAKEUP|O_CLOEXEC'",
    "regex": "-E '[A-Z]+_SUSPEND'",
    "whole word": "-w unsafe",
    "many matches": "return",
}
EXPERIMENT_QUERIES = {"no match": "zzyzx_none", "many matches": "return"}


def run(command, cwd):
    """Runs a command; returns (wall, user, system) seconds and its line count."""
    lines = 0
    start = time.perf_counter()
    process = subprocess.Popen(
        command, cwd=cwd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, bufsize=0
    )
    while chunk := os.read(process.stdout.fileno(), 1 << 20):
        lines += chunk.count(b"\n")
    _, status, usage = os.wait4(process.pid, 0)
    wall = time.perf_counter() - start
    process.returncode = os.waitstatus_to_exitcode(status)
    if process.returncode not in (0, 1):
        sys.exit(f"{shlex.join(command)} exited with {process.returncode}")
    return (wall, usage.ru_utime, usage.ru_stime), lines


def compare(contenders, cwd, rounds):
    """Times {name: command}. Returns {name: {...milliseconds...}}."""
    lines = {name: run(command, cwd)[1] for name, command in contenders.items()}
    if len(set(lines.values())) > 1:
        print(f"   WARNING: tools disagree on the number of output lines: {lines}")
    runs = {name: [] for name in contenders}
    for _ in range(rounds):
        for name, command in contenders.items():
            runs[name].append(run(command, cwd)[0])
    results = {}
    for name, samples in runs.items():
        wall, user, system = (statistics.median(column) * 1000 for column in zip(*samples))
        spread = statistics.quantiles([sample[0] * 1000 for sample in samples], n=4)
        results[name] = {
            "lines": lines[name], "wall": wall, "user": user, "system": system,
            "quartiles": [spread[0], spread[2]],
        }
    first = next(iter(results.values()))["wall"]
    for name, r in results.items():
        print(
            f"   {name:<20} {r['wall']:7.1f} ms  [{r['quartiles'][0]:.1f}, {r['quartiles'][1]:.1f}]"
            f"  x{r['wall'] / first:.2f}   user {r['user']:5.0f}  sys {r['system']:5.0f}"
        )
    return results


def tools(corpus, rounds):
    siftr = str(ROOT / "target/release/siftr")
    results = {}
    for label, query in TOOL_QUERIES.items():
        # `-E` only means something to git; the others always use regexes.
        ours = [arg for arg in shlex.split(query) if arg != "-E"]
        for target in ("tree", "big.txt"):
            print(f"== {label}, {target}: {shlex.join(ours)}")
            contenders = {
                "siftr": [siftr, *ours, target],
                "ripgrep": ["rg", "--no-config", "-n", *ours, target],
            }
            if target == "tree":
                contenders["git grep"] = ["git", "-C", "tree", "grep", "-nI", *shlex.split(query)]
            else:
                contenders["grep"] = ["/usr/bin/grep", "-n", *shlex.split(query), target]
            results[f"{label}, {target}"] = compare(contenders, corpus, rounds)
    return results


def experiments(corpus, rounds, only):
    base = (HERE / "experiments/BASE").read_text().strip()
    patches = sorted((HERE / "experiments").glob("*.patch"))
    patches = [patch for patch in patches if not only or patch.stem in only]
    work = ROOT / "target/experiments"

    def build(name, patch=None):
        tree = work / name
        if not tree.exists():
            subprocess.run(["git", "clone", "-q", ROOT, tree], check=True)
        # Untracked files survive this, so only changed code is compiled again.
        subprocess.run(["git", "-C", tree, "checkout", "-q", "-f", base], check=True)
        if patch:
            subprocess.run(["git", "-C", tree, "apply", patch], check=True)
        subprocess.run(["cargo", "build", "--quiet", "--release"], cwd=tree, check=True)
        return name, str(tree / "target/release/siftr")

    with ThreadPoolExecutor(4) as pool:
        jobs = [pool.submit(build, "baseline")]
        jobs += [pool.submit(build, patch.stem, patch) for patch in patches]
        binaries = dict(job.result() for job in jobs)
    # The baseline again under another name shows how much is just noise.
    binaries["baseline (again)"] = binaries["baseline"]
    results = {}
    for label, query in EXPERIMENT_QUERIES.items():
        for target in ("tree", "big.txt"):
            print(f"== {label}, {target}: siftr {query}")
            commands = {name: [path, query, target] for name, path in binaries.items()}
            results[f"{label}, {target}"] = compare(commands, corpus, rounds)
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("what", choices=["tools", "experiments"])
    parser.add_argument("corpus", type=Path)
    parser.add_argument("only", nargs="*", help="names of experiments to run")
    parser.add_argument("--rounds", type=int, default=20)
    parser.add_argument("--json", type=Path, help="also write the results here")
    args = parser.parse_args()
    if args.what == "tools":
        results = tools(args.corpus, args.rounds)
    else:
        results = experiments(args.corpus, args.rounds, args.only)
    if args.json:
        args.json.write_text(json.dumps(results, indent=1) + "\n")


if __name__ == "__main__":
    main()
