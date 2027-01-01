"""Starts the app in Apple's simulator on a Mac and takes screenshots (used by the workflow
mobile-ios.yml, after `ipa.py --simulator`).

    python3 mobile/ios/tools/simctl.py --shots mobile/dist/shots
"""

from __future__ import annotations

import argparse
import json
import sqlite3
import subprocess
import sys
import time
from pathlib import Path

APP = Path(__file__).resolve().parent.parent / ".build/bundle/Payload/Prism.app"
BUNDLE_ID = "app.prism.mobile"


def simctl(*args, check: bool = True) -> str:
    r = subprocess.run(["xcrun", "simctl", *map(str, args)], capture_output=True, text=True)
    if check and r.returncode:
        sys.exit(f"error: simctl {args[0]}: {r.stderr.strip()}")
    return r.stdout


def device(kind: str) -> tuple[str, str]:
    """The newest phone or tablet this Mac has."""
    runtimes = json.loads(simctl("list", "devices", "available", "-j"))["devices"]
    for runtime in sorted((r for r in runtimes if "iOS" in r), key=lambda r: [int(n) for n in r.split("iOS-")[1].split("-")], reverse=True):
        for d in runtimes[runtime]:
            if d["name"].startswith(kind):
                return d["udid"], d["name"]
    sys.exit(f"error: no {kind} in this Xcode")


def past_first_start(udid: str) -> bool:
    """As if the steps of the first start had been gone through; false when the list isn't there yet."""
    places = [simctl("get_app_container", udid, BUNDLE_ID, "data", check=False).strip()]
    places += [line.split("\t")[-1].strip() for line in simctl("get_app_container", udid, BUNDLE_ID, "groups", check=False).splitlines()]
    for db in (db for place in places if place for db in Path(place).rglob("prism.db")):
        c = sqlite3.connect(db, timeout=10)
        row = c.execute("SELECT value FROM settings WHERE key='settings'").fetchone()
        s = json.loads(row[0]) if row else {}
        s["onboardingDone"] = True
        c.execute("INSERT INTO settings(key, value) VALUES ('settings', ?1) ON CONFLICT(key) DO UPDATE SET value=?1", (json.dumps(s),))
        c.commit()
        c.close()
        return True
    return False


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--shots", type=Path, required=True)
    a = p.parse_args()
    a.shots.mkdir(parents=True, exist_ok=True)
    bad = False
    for kind in ("iPhone", "iPad"):
        udid, name = device(kind)
        print(f"== {name}", flush=True)
        simctl("boot", udid, check=False)
        simctl("bootstatus", udid, "-b")
        simctl("install", udid, APP)
        for look in ("dark", "light"):
            simctl("ui", udid, "appearance", look)
            simctl("launch", "--terminate-running-process", udid, BUNDLE_ID, "-AppleLanguages", "(cs)")
            time.sleep(8)
            simctl("io", udid, "screenshot", a.shots / f"{kind.lower()}-{look}.png")
            if BUNDLE_ID not in simctl("spawn", udid, "launchctl", "list"):
                print(f"error: Prism isn't running on {name} any more", file=sys.stderr)
                bad = True
        def shot(what: str, wait: float = 4) -> None:
            nonlocal bad
            time.sleep(wait)
            simctl("io", udid, "screenshot", a.shots / f"{kind.lower()}-{what}.png")
            if BUNDLE_ID not in simctl("spawn", udid, "launchctl", "list"):
                print(f"error: Prism ended at {what} on {name}", file=sys.stderr)
                bad = True
                simctl("launch", udid, BUNDLE_ID, "-AppleLanguages", "(cs)", check=False)
                time.sleep(4)

        simctl("terminate", udid, BUNDLE_ID, check=False)
        time.sleep(1)
        if not past_first_start(udid):
            print("note: no list of downloads to mark the first start in")
        simctl("ui", udid, "appearance", "dark")
        simctl("launch", udid, BUNDLE_ID, "-AppleLanguages", "(cs)")
        shot("home", 8)
        for where in ("files", "browser", "send", "settings", "settings/appearance"):
            simctl("openurl", udid, f"prism://{where}")
            shot(where.replace("/", "-"))
        # A way into the app from outside: a link, and a file that really downloads.
        simctl("openurl", udid, "prism://add?url=https%3A%2F%2Fproof.ovh.net%2Ffiles%2F1Mb.dat")
        shot("link", 8)
        simctl("shutdown", udid)
    # What Apple's system wrote about a crash.
    for report in (Path.home() / "Library/Logs/DiagnosticReports").glob("Prism*.ips"):
        (a.shots / report.name).write_bytes(report.read_bytes())
        print(f"error: crash report {report.name}", file=sys.stderr)
        bad = True
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
