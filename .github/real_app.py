"""Installs, starts, updates and removes real apps from the catalog, with the launcher's own engine.

For CI machines only: it runs the listed apps. Everything happens in a temporary folder.

Usage: python .github/real_app.py path/to/engine app-id [app-id ...]

For each app it reads the last releases from the GitHub API and writes two small catalogs from
`catalog/<id>.toml`: one that ends at the release before the newest one, and one with the newest.
The launcher checks them like the published catalog.

The first time a downloaded app is opened, macOS and Windows ask the person. Nobody can answer on
a CI machine, so the script first checks that the launcher left the mark that makes the system
ask, and then approves the app the way the person would.
"""

import argparse
import json
import os
import pathlib
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time
import tomllib
import urllib.request

WINDOWS = os.name == "nt"
SYSTEM = "windows" if WINDOWS else "macos"
FOLDER = "Oxideshelf" if WINDOWS else "oxideshelf"
# For the GitHub API only. The variables of the CI job are not passed on to the apps.
TOKEN = os.environ.pop("GITHUB_TOKEN", None)
PRIVATE = ("GITHUB_", "ACTIONS_", "RUNNER_", "GH_")
CATALOG = pathlib.Path(__file__).resolve().parent.parent / "catalog"


def releases(repo):
    request = urllib.request.Request(f"https://api.github.com/repos/{repo}/releases?per_page=20")
    if TOKEN:
        request.add_header("Authorization", f"Bearer {TOKEN}")
    with urllib.request.urlopen(request, timeout=60) as answer:
        found = json.load(answer)
    return [r for r in found if not r["draft"] and not r["prerelease"]]


def fact(release, pattern):
    names = [a for a in release["assets"] if re.search(pattern, a["name"])]
    if len(names) != 1 or not (names[0].get("digest") or "").startswith("sha256:"):
        return None
    asset = names[0]
    return {
        "name": asset["name"],
        "url": asset["browser_download_url"],
        "size": asset["size"],
        "sha256": asset["digest"].removeprefix("sha256:"),
    }


def entry(app, release):
    record = json.loads(json.dumps(app, default=str))
    record.pop("media", None)
    others = [
        fact(release, o["asset"]) if o["system"] == SYSTEM else None
        for o in app.get("other_systems", [])
    ]
    return {
        "catalog": record,
        "live": {
            "version": release["tag_name"],
            "released": release["published_at"],
            "installs": [None] * len(app["install"]),
            "other_systems": others,
            "problems": [],
        },
    }


class Launcher:
    """The engine with its data in a temporary folder."""

    def __init__(self, engine, root):
        self.engine = engine
        self.root = root
        self.data = root / "oxideshelf-example-xdg" / "data" / FOLDER
        self.cache = root / "oxideshelf-example-xdg" / "cache" / FOLDER

    def catalog(self, row):
        self.cache.mkdir(parents=True, exist_ok=True)
        now = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
        value = {"schema_version": 1, "generated_at": now, "apps": [row]}
        (self.cache / "catalog.json").write_text(json.dumps(value), encoding="utf-8")

    def run(self, action, app, fails=False):
        env = {k: v for k, v in os.environ.items() if not k.upper().startswith(PRIVATE)}
        env.update(TMPDIR=str(self.root), TMP=str(self.root), TEMP=str(self.root))
        started = time.monotonic()
        done = subprocess.run(
            [self.engine, action, app], env=env, capture_output=True, text=True, timeout=900
        )
        last = (done.stderr.strip() or done.stdout.strip()).splitlines()[-1:]
        print(f"  {action}: {time.monotonic() - started:.1f} s, exit {done.returncode}, {last}")
        if (done.returncode != 0) != fails:
            raise SystemExit(f"{app}: {action} did not end as expected")
        return done.stderr

    def record(self, app):
        file = self.data / "installed.json"
        if not file.exists():
            return None
        return json.loads(file.read_text(encoding="utf-8"))["apps"].get(app)

    def start(self, app):
        """Opens the app and waits for its process. Returns whether it runs."""
        folder = self.data / "apps"
        file = self.record(app)["file"]
        approve(folder / app, folder / app / file if WINDOWS else folder / file)
        self.run("open", app)
        until = time.monotonic() + 30
        while not (alive := running(self.data)) and time.monotonic() < until:
            time.sleep(0.5)
        # Some apps end at once when something is missing on the machine.
        time.sleep(3)
        alive = running(self.data)
        print(f"  running: {sorted(pathlib.PureWindowsPath(p).name for p in alive.values())}")
        return bool(alive)

    def files(self):
        """What is on disk, apart from the lock files."""
        return sorted(
            str(p.relative_to(self.data)) for p in self.data.rglob("*") if ".lock" not in p.name
        )


def approve(folder, installed):
    """Checks the internet mark of the installed app, and then allows the app to start."""
    if WINDOWS:
        mark = pathlib.Path(f"{installed}:Zone.Identifier").read_text(encoding="utf-8")
        assert "ZoneId=3" in mark, mark
        for program in folder.rglob("*"):
            if program.suffix.lower() in (".exe", ".dll"):
                # A program that the app made itself has no mark.
                pathlib.Path(f"{program}:Zone.Identifier").unlink(missing_ok=True)
        return
    name = "com.apple.quarantine"
    read = ["xattr", "-p", name, installed]
    mark = subprocess.run(read, capture_output=True, text=True, check=True).stdout.strip()
    flags, _, rest = mark.partition(";")
    assert int(flags, 16) & 0x40 == 0, f"the app was approved by the launcher: {mark}"
    told = subprocess.run(
        ["spctl", "--assess", "--type", "execute", "-vv", installed], capture_output=True, text=True
    )
    print(f"  Gatekeeper: {' | '.join(told.stderr.splitlines()[:2])}")
    approved = f"{int(flags, 16) | 0x40:04x};{rest}"
    subprocess.run(["xattr", "-r", "-w", name, approved, installed], check=True)


def shortcuts(root):
    return sorted(root.rglob("*.lnk"))


def places(folder):
    """`folder`, and where macOS runs the apps in it from: it runs a downloaded app from a
    read-only mount with a random name."""
    if WINDOWS:
        return [str(folder).lower()]
    mounts = subprocess.run(["mount"], capture_output=True, text=True).stdout.splitlines()
    pairs = [line.rpartition(" (")[0].partition(" on ") for line in mounts if "nullfs" in line]
    return [str(folder).lower()] + [
        to.lower() for source, _, to in pairs if source.startswith(str(folder))
    ]


def running(folder):
    """The processes whose program is below `folder`: `{pid: program}`."""
    where = places(folder)
    if WINDOWS:
        command = "Get-Process | Where-Object Path | ForEach-Object { \"$($_.Id) $($_.Path)\" }"
        out = subprocess.run(
            ["powershell", "-NoProfile", "-Command", command], capture_output=True, text=True
        ).stdout
    else:
        out = subprocess.run(["ps", "-axo", "pid=,comm="], capture_output=True, text=True).stdout
    found = {}
    for line in out.splitlines():
        pid, _, program = line.strip().partition(" ")
        if any(place in program.lower() for place in where):
            found[int(pid)] = program.strip()
    return found


def stop(folder):
    until = time.monotonic() + 30
    while time.monotonic() < until:
        found = running(folder)
        if not found:
            return
        for pid in found:
            if WINDOWS:
                subprocess.run(["taskkill", "/F", "/T", "/PID", str(pid)], capture_output=True)
            else:
                subprocess.run(["kill", "-9", str(pid)], capture_output=True)
        time.sleep(1)
    raise SystemExit("the app could not be stopped")


def matching_release(app, found, skip=0):
    """The newest release that has every file of this system, after `skip` such releases."""
    for release in found:
        row = entry(app, release)
        wanted = [o["system"] == SYSTEM for o in app.get("other_systems", [])]
        if any(wanted) and all(
            f for f, want in zip(row["live"]["other_systems"], wanted) if want
        ):
            if skip == 0:
                return row
            skip -= 1
    return None


def check(engine, app_id):
    app = tomllib.loads((CATALOG / f"{app_id}.toml").read_text(encoding="utf-8"))
    found = releases(app["repo"])
    new, old = matching_release(app, found), matching_release(app, found, 1)
    if not new:
        raise SystemExit(f"{app_id}: no release with a file for {SYSTEM}")
    root = pathlib.Path(tempfile.mkdtemp(prefix="oxideshelf real ")).resolve()
    launcher = Launcher(engine, root)
    print(f"{app_id} on {SYSTEM} {platform.machine()}")
    try:
        # A file that does not match its SHA-256 is refused and leaves nothing behind.
        wrong = json.loads(json.dumps(new))
        for item in wrong["live"]["other_systems"]:
            if item:
                item["sha256"] = "0" * 64
        launcher.catalog(wrong)
        said = launcher.run("install", app_id, fails=True)
        assert "SHA-256" in said, said
        assert launcher.record(app_id) is None
        left = [f for f in launcher.files() if app_id in f and not f.endswith(app_id)]
        assert not left, left

        first = old or new
        launcher.catalog(first)
        launcher.run("install", app_id)
        record = launcher.record(app_id)
        assert record["version"] == first["live"]["version"], record
        print(f"  installed {record['version']}: {record['file']}")
        assert WINDOWS == bool(shortcuts(root)), "wrong Start menu entries"
        runs = launcher.start(app_id)

        if old:
            launcher.catalog(new)
            if runs:
                said = launcher.run("update", app_id, fails=True)
                assert "is open" in said, said
                stop(launcher.data)
            else:
                print("  the old version of the app does not run here")
            launcher.run("update", app_id)
            record = launcher.record(app_id)
            assert record["version"] == new["live"]["version"], record
            print(f"  updated to {record['version']}: {record['file']}")
            runs = launcher.start(app_id)
        assert runs, "the app did not start"
        said = launcher.run("remove", app_id, fails=True)
        assert "is open" in said, said
        stop(launcher.data)

        neighbour = launcher.data / "apps" / "not-from-oxideshelf.txt"
        neighbour.write_text("keep me", encoding="utf-8")
        launcher.run("remove", app_id)
        assert launcher.record(app_id) is None
        # On Windows, files that the app itself made in its folder are kept for the person.
        kept = str(pathlib.Path("apps", app_id, "kept"))
        left = [
            f
            for f in launcher.files()
            if (app["name"].lower() in f.lower() or app_id in f)
            and not f.startswith(kept)
            and f != str(pathlib.Path("apps", app_id))
        ]
        assert not left, left
        assert not shortcuts(root), "the Start menu entry is still there"
        assert neighbour.read_text(encoding="utf-8") == "keep me"
        print("  removed")
    finally:
        stop(root)
        shutil.rmtree(root, ignore_errors=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("engine")
    parser.add_argument("apps", nargs="+")
    options = parser.parse_args()
    engine = str(pathlib.Path(options.engine).resolve())
    for app_id in options.apps:
        check(engine, app_id)


if __name__ == "__main__":
    sys.stdout.reconfigure(line_buffering=True, encoding="utf-8", errors="replace")
    main()
