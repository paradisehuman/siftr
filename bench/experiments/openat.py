"""Is opening a file relative to its directory cheaper than by its whole path?

    python3 bench/experiments/openat.py CORPUS/tree
"""

import os
import statistics
import sys
import time

os.chdir(sys.argv[1])
listing = [(top, files) for top, _, files in os.walk(".") if "/.git" not in top and files]
total = sum(len(files) for _, files in listing)


def by_path():
    for top, files in listing:
        for name in files:
            os.close(os.open(f"{top}/{name}", os.O_RDONLY))


def by_directory():
    for top, files in listing:
        directory = os.open(top, os.O_RDONLY)
        for name in files:
            os.close(os.open(name, os.O_RDONLY, dir_fd=directory))
        os.close(directory)


times = {by_path: [], by_directory: []}
for _ in range(7):
    for method in times:
        start = time.perf_counter()
        method()
        times[method].append((time.perf_counter() - start) / total * 1e6)
for method, samples in times.items():
    print(f"{method.__name__:<13} {statistics.median(samples):5.1f} us per file")
