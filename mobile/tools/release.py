"""Puts a beta together for publishing: `python -X utf8 mobile/tools/release.py --arm64 APK --universal APK --ipa IPA`.

Publishes nothing. It names the files as mobile/release.json says, writes their checksums, makes the
source for AltStore and SideStore (site/altstore.json) and Prism's F-Droid repository (site/fdroid),
and says what is left to do by hand. Run on Windows; the F-Droid part runs in WSL.
"""

import argparse
import hashlib
import json
import os
import pathlib
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
RELEASE = json.loads((ROOT / "mobile/release.json").read_text(encoding="utf8"))


def linux(path):
    path = pathlib.Path(path).resolve()
    return f"/mnt/{path.drive[0].lower()}{path.as_posix()[2:]}"


def main():
    a = argparse.ArgumentParser()
    for name in ("arm64", "universal", "ipa"):
        a.add_argument(f"--{name}", type=pathlib.Path, required=True)
    a.add_argument("--keys", type=pathlib.Path, default=ROOT.parent / "PrismBuild/keys")
    a.add_argument("--out", type=pathlib.Path, default=ROOT.parent / "PrismBuild/beta/out")
    a.add_argument("--distro", default="PrismBuild")
    o = a.parse_args()
    notes = (ROOT / "mobile/store/notes.txt").read_text(encoding="utf8").strip()
    o.out.mkdir(parents=True, exist_ok=True)

    sums = []
    for name in ("arm64", "universal", "ipa"):
        to = o.out / RELEASE[name]
        shutil.copyfile(getattr(o, name), to)
        with to.open("rb") as f:
            sums.append(f"{hashlib.file_digest(f, 'sha256').hexdigest()}  {to.name}")
    (o.out / "SHA256SUMS.txt").write_text("\n".join(sums) + "\n", encoding="utf8", newline="\n")

    files = f"{RELEASE['repository']}/releases/download/{RELEASE['tag']}"
    shots = sorted((ROOT / "site/assets/img/iphone").glob("*.png"))
    subprocess.run(
        [sys.executable, "-X", "utf8", "-I", ROOT / "mobile/tools/altstore.py", o.out / RELEASE["ipa"], f"{files}/{RELEASE['ipa']}",
         ROOT / "site/altstore.json", "--date", RELEASE["date"], "--notes", notes, "--icon", f"{RELEASE['site']}/assets/icons/icon-512.png",
         *(x for s in shots for x in ("--screenshot", f"{RELEASE['site']}/assets/img/iphone/{s.name}"))],
        check=True,
    )

    fdroid = o.out.parent / "fdroid"
    tool = [
        "python3", "-I", linux(ROOT / "mobile/tools/fdroid.py"), "--keys", linux(o.keys), "--work", "/root/fdroid-repo",
        "--out", linux(fdroid), "--notes", linux(ROOT / "mobile/store/notes.txt"), "--fdroid", "/root/fdroid-venv/bin/fdroid",
        "--apk", linux(o.out / RELEASE["arm64"]),
    ]
    done = subprocess.run(
        ["wsl.exe", "-d", o.distro, "--cd", "/", "--exec", *tool], env={**os.environ, "MSYS_NO_PATHCONV": "1"},
        capture_output=True, text=True, encoding="utf8", errors="replace",
    )
    if done.returncode:
        sys.exit(done.stdout[-2000:] + done.stderr[-2000:])
    shutil.copytree(fdroid, ROOT / "site/fdroid", dirs_exist_ok=True)

    print(*sums, sep="\n")
    print(f"""
Ready in {o.out}. Left to do, in this order:
1. site: python -X utf8 site/tools/build-pages.py, commit, and take it to main
2. GitHub: a PRE-release {RELEASE['tag']} with the four files, never marked as the latest
3. only then publish the website: it takes the APK for F-Droid out of that release""")


if __name__ == "__main__":
    main()
