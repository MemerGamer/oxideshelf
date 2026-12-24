"""Checks the size and the start time of a release build of the launcher.

Usage: python .github/check_build.py path/to/oxideshelf [--no-start]

The size limit is the one in `docs/launcher.md`. A CI machine draws without a graphics card, so
its start time says nothing about a real computer; the limit here only finds a start that became
much slower or hangs. The first start is not counted, because the file is not in the disk cache.
"""

import pathlib
import re
import subprocess
import sys

MAX_BYTES = 11_000_000
MAX_START_MS = 5_000
STARTS = 5


def main():
    program = pathlib.Path(sys.argv[1]).resolve()
    size = program.stat().st_size
    print(f"size: {size / 1e6:.2f} MB, limit {MAX_BYTES / 1e6:.0f} MB")
    failed = size > MAX_BYTES
    if "--no-start" not in sys.argv:
        times = []
        for _ in range(STARTS + 1):
            done = subprocess.run(
                [program, "--bench-startup"], capture_output=True, text=True, timeout=60
            )
            found = re.search(r"startup_ms=([\d.]+)", done.stdout)
            if done.returncode != 0 or not found:
                sys.exit(f"the window did not open (exit {done.returncode}): {done.stderr}")
            times.append(float(found[1]))
        best = min(times[1:])
        print(f"start: {', '.join(f'{t:.0f}' for t in times)} ms")
        print(f"best start: {best:.0f} ms, limit {MAX_START_MS} ms")
        failed |= best > MAX_START_MS
    sys.exit("the build is over a limit" if failed else 0)


if __name__ == "__main__":
    main()
