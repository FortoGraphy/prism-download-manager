"""Walks through the app in Apple's simulator on a Mac (mobile/ios/Walk, an XCUITest) and keeps the
pictures, the app's log and crash reports. Used by the workflow mobile-ios.yml.

    python3 mobile/ios/tools/walk.py --shots mobile/dist/shots [--kind iPad] [--only test3Tube]

The last test ends the app on purpose; its crash reports are kept as "wanted-…" and aren't an error.
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

from simctl import APP, device, simctl

# KB of the main thread's stack a screen may take; past 1008 an iPhone ends the app.
STACK = 600
ENDS = "test8Ends"
IOS = Path(__file__).resolve().parent.parent


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--shots", type=Path, required=True)
    p.add_argument("--kind", default="iPhone")
    p.add_argument("--only", action="append", default=[], help="one test, may repeat")
    p.add_argument("--minutes", type=float, default=40, help="then the walk is stopped, so that its log is still written")
    a = p.parse_args()
    shots = a.shots.resolve()
    shots.mkdir(parents=True, exist_ok=True)
    udid, name = device(a.kind)
    print(f"== {name}", flush=True)
    simctl("boot", udid, check=False)
    simctl("bootstatus", udid, "-b")
    simctl("install", udid, APP)
    simctl("ui", udid, "appearance", "dark")
    began = time.strftime("%Y-%m-%d %H:%M:%S")
    end = time.monotonic() + a.minutes * 60
    reports = Path.home() / "Library/Logs/DiagnosticReports"
    old = set(reports.glob("Prism*.ips"))

    def walk(what: str, *choice: str) -> int:
        result = IOS / f".build/walk-{what}.xcresult"
        shutil.rmtree(result, ignore_errors=True)  # xcodebuild refuses to write over one
        # Straight into the file: it is there also when something never ends.
        said = shots / f"walk-{what}.txt"
        with said.open("wb") as out:
            p = subprocess.Popen(
                ["xcodebuild", "test", "-project", IOS / "Walk/Walk.xcodeproj", "-scheme", "Walk", "-destination", f"id={udid}",
                 "-derivedDataPath", IOS / ".build/walk", "-resultBundlePath", result,
                 "-test-timeouts-enabled", "YES", "-default-test-execution-time-allowance", "420", "-maximum-test-execution-time-allowance", "480", *choice],
                env={**os.environ, "TEST_RUNNER_SHOTS": str(shots)}, stdout=out, stderr=subprocess.STDOUT,
            )
            try:
                code = p.wait(max(60, end - time.monotonic()))
            except subprocess.TimeoutExpired:
                p.terminate()
                code = 1
                print(f"error: the walk ({what}) took longer than {a.minutes:g} minutes", flush=True)
                try:
                    p.wait(30)
                except subprocess.TimeoutExpired:
                    p.kill()
        for line in said.read_text("utf-8", "replace").splitlines():
            if line.startswith("WALK ") or "Test Case" in line or "error:" in line:
                print(line, flush=True)
        if not list(shots.glob("*.png")):
            subprocess.run(["xcrun", "xcresulttool", "export", "attachments", "--path", result, "--output-path", shots / "attachments"], check=False)
        time.sleep(8)  # the system writes crash reports a moment later
        return code

    def crashes(wanted: bool) -> int:
        new = sorted(set(reports.glob("Prism*.ips")) - old)
        old.update(new)
        for report in new:
            (shots / (("wanted-" if wanted else "") + report.name)).write_bytes(report.read_bytes())
            if not wanted:
                print(f"error: crash report {report.name}", flush=True)
        return len(new)

    only = [t for t in a.only if t != ENDS]
    bad = 0
    if only or not a.only:
        bad += walk("all", *([f"-only-testing:Walk/Walk/{t}" for t in only] or [f"-skip-testing:Walk/Walk/{ENDS}"]))
        bad += crashes(False)
    if ENDS in a.only or not a.only:
        bad += walk("ends", f"-only-testing:Walk/Walk/{ENDS}")
        print(f"ended on purpose: {crashes(True)} reports by the system", flush=True)
    log = simctl("spawn", udid, "log", "show", "--start", began, "--style", "compact", "--predicate",
                 'process == "Prism" OR process == "PrismShare" OR (process == "ReportCrash")', check=False)
    (shots / "app-log.txt").write_text(log[-6_000_000:], "utf-8")
    used = [int(n) for n in re.findall(r"stack used (\d+) KB", log)]
    for line in log.splitlines():
        if "stack used" in line or "stack has" in line:
            print(line[11:19], line[line.index("stack "):], flush=True)
    if used and max(used) > STACK:
        print(f"error: the main thread used {max(used)} KB of its stack; an iPhone has 1008", flush=True)
        bad += 1
    simctl("shutdown", udid, check=False)
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main()
