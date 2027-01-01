"""Makes Prism's own F-Droid repository: `python -I fdroid.py --keys DIR --work DIR --out DIR --apk FILE...`.

Runs on Linux with fdroidserver and apksigner. What it leaves in --out belongs in site/fdroid;
the APKs aren't there, the website takes them from the release on GitHub when it is published (see pages.yml).
The repository's key lives in --keys (fdroid.p12, fdroid.properties) and never in git: phones
that added the repository trust only this key.
"""

import argparse
import json
import os
import pathlib
import re
import secrets
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
RELEASE = json.loads((ROOT / "mobile/release.json").read_text(encoding="utf8"))
APP = "app.prism.mobile"
ALIAS = "prism-fdroid"
DESCRIPTION = """Prism downloads files, videos, music and torrents and keeps going when the connection drops.

* Share a link to Prism from any app and the download starts
* Several connections per file, pause, resume and a queue
* Prism Browser finds the files and videos on a page
* Prism Tube plays and downloads videos
* Prism Send moves files between your phone, tablet and computer
* Torrents and magnet links, with the files you pick

No ads, no account and no collecting of data.

This is a beta. Please tell us what doesn't work on your device."""


def key(keys):
    """The key and its password; makes them the first time."""
    store, props = keys / "fdroid.p12", keys / "fdroid.properties"
    if store.exists() != props.exists():
        sys.exit(f"only one of {store.name} and {props.name} exists in {keys}; look for the other one")
    if not store.exists():
        password = secrets.token_urlsafe(24)
        env = {**os.environ, "PASS": password}
        subprocess.run(
            ["keytool", "-genkeypair", "-storetype", "PKCS12", "-keystore", store, "-alias", ALIAS, "-keyalg", "RSA",
             "-keysize", "4096", "-validity", "10000", "-dname", "CN=Prism F-Droid repository", "-storepass:env", "PASS"],
            env=env, check=True, capture_output=True,
        )
        props.write_text(f"# The key of Prism's F-Droid repository. Never commit it, never lose it.\npassword={password}\n")
        print("made a new key")
    password = re.search(r"^password=(.+)$", props.read_text(), re.M).group(1).strip()
    out = subprocess.run(
        ["keytool", "-list", "-v", "-keystore", store, "-alias", ALIAS, "-storepass:env", "PASS"],
        env={**os.environ, "PASS": password}, check=True, capture_output=True, text=True,
    ).stdout
    return store, password, re.search(r"SHA256: ([0-9A-F:]+)", out).group(1).replace(":", "")


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--keys", type=pathlib.Path, required=True)
    a.add_argument("--work", type=pathlib.Path, required=True, help="on a Linux disk; keeps the packages of older versions")
    a.add_argument("--apk", type=pathlib.Path, action="append", default=[])
    a.add_argument("--out", type=pathlib.Path)
    a.add_argument("--notes", type=pathlib.Path, help="what is new, plain text up to 500 characters")
    a.add_argument("--key-only", action="store_true")
    a.add_argument("--fdroid", default="fdroid")
    o = a.parse_args()
    store, password, fingerprint = key(o.keys)
    print("fingerprint", fingerprint)
    if o.key_only:
        return
    if RELEASE["fdroid"] not in ("", fingerprint):
        sys.exit("this isn't the key that phones already trust (fdroid in mobile/release.json)")

    repo, meta = o.work / "repo", o.work / "metadata"
    repo.mkdir(parents=True, exist_ok=True)
    texts = meta / APP / "en-US"
    texts.mkdir(parents=True, exist_ok=True)
    for apk in o.apk:
        shutil.copyfile(apk, repo / apk.name)
    icon = ROOT / "site/assets/icons/icon-512.png"
    shutil.copyfile(icon, o.work / "icon.png")
    (texts / "images").mkdir(exist_ok=True)
    shutil.copyfile(icon, texts / "images/icon.png")
    shots = sorted((ROOT / "mobile/store/phone").glob("*.png"))
    (texts / "images/phoneScreenshots").mkdir(exist_ok=True)
    for shot in shots:
        shutil.copyfile(shot, texts / "images/phoneScreenshots" / shot.name)
    (texts / "summary.txt").write_text("Fast downloads of files, videos and torrents\n", encoding="utf8")
    (texts / "full_description.txt").write_text(DESCRIPTION + "\n", encoding="utf8")
    (meta / f"{APP}.yml").write_text(
        "Name: Prism\nCategories:\n  - Internet\nLicense: MIT\nAuthorName: FortoGraphy\n"
        f"WebSite: {RELEASE['site']}\nSourceCode: {RELEASE['repository']}\n"
        f"IssueTracker: {RELEASE['repository']}/issues\n"
        "AntiFeatures:\n  NonFreeNet:\n    en-US: Prism Tube shows and downloads videos from YouTube.\n",
        encoding="utf8",
    )
    config = o.work / "config.yml"
    config.write_text(
        f"repo_url: {RELEASE['site']}/fdroid/repo\nrepo_name: Prism\nrepo_icon: icon.png\n"
        "repo_description: Prism Download Manager for Android, straight from its author.\n"
        f"archive_older: 0\nkeystore: {store}\nrepo_keyalias: {ALIAS}\n"
        "keystorepass: {env: PRISM_FDROID}\nkeypass: {env: PRISM_FDROID}\n",
        encoding="utf8",
    )
    config.chmod(0o600)
    env = {**os.environ, "PRISM_FDROID": password}
    subprocess.run([o.fdroid, "update", "--pretty"], cwd=o.work, env=env, check=True)

    index = json.loads((repo / "index-v2.json").read_text(encoding="utf8"))
    versions = index["packages"][APP]["versions"].values()
    if o.notes:
        text = o.notes.read_text(encoding="utf8").strip()
        if len(text) > 500:
            sys.exit(f"the notes have {len(text)} characters, F-Droid shows 500")
        code = max(v["manifest"]["versionCode"] for v in versions)
        at = texts / "changelogs" / f"{code}.txt"
        at.parent.mkdir(exist_ok=True)
        at.write_text(text + "\n", encoding="utf8")
        # The notes are shown only for versions named here.
        with (meta / f"{APP}.yml").open("a", encoding="utf8") as f:
            f.write("Builds:\n")
            for m in sorted((v["manifest"] for v in versions), key=lambda m: m["versionCode"]):
                f.write(f"  - versionName: {m['versionName']}\n    versionCode: {m['versionCode']}\n    commit: v{m['versionCode']}\n")
            f.write(f"CurrentVersionCode: {code}\n")
        subprocess.run([o.fdroid, "update", "--pretty"], cwd=o.work, env=env, check=True)
        index = json.loads((repo / "index-v2.json").read_text(encoding="utf8"))
        versions = index["packages"][APP]["versions"].values()

    out = o.out / "repo"
    out.mkdir(parents=True, exist_ok=True)
    names = {v["file"]["name"].lstrip("/") for v in versions}
    for f in repo.rglob("*"):
        if f.is_file() and f.suffix != ".apk" and "status" not in f.parts:
            to = out / f.relative_to(repo)
            to.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(f, to)
    # Where the website finds the packages: name, tag of the release, size and checksum.
    listed = out.parent / "packages.json"
    before = ROOT / "site/fdroid/packages.json"
    old = {p["name"]: p for p in json.loads(before.read_text(encoding="utf8"))} if before.exists() else {}
    packages = [
        {
            "name": v["file"]["name"].lstrip("/"),
            "tag": old.get(v["file"]["name"].lstrip("/"), {}).get("tag", RELEASE["tag"]),
            "size": v["file"]["size"],
            "sha256": v["file"]["sha256"],
        }
        for v in versions
    ]
    listed.write_text(json.dumps(packages, indent=2) + "\n", encoding="utf8")
    print(f"{out}:", *sorted(names))


if __name__ == "__main__":
    main()
