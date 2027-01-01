"""Puts the Android packages next to the F-Droid list before the website is published.

site/fdroid/packages.json (made by mobile/tools/fdroid.py) says which files belong to
site/fdroid/repo and from which release they come. A package that can't be fetched or differs
from the list is left out with a warning: the website still gets published.
Run from the repository's root; needs gh with GH_TOKEN. Used by .github/workflows/pages.yml.
"""

import hashlib
import json
import os
import pathlib
import re
import shutil
import subprocess

LISTED = pathlib.Path("site/fdroid/packages.json")
KEPT = pathlib.Path("fdroid-packages")


def right(path, package):
    if not path.is_file() or path.stat().st_size != package["size"]:
        return False
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest() == package["sha256"]


def main():
    KEPT.mkdir(exist_ok=True)
    for package in json.loads(LISTED.read_text(encoding="utf8")) if LISTED.exists() else []:
        name = package["name"]
        if not re.fullmatch(r"[\w.+-]+\.apk", name):
            raise SystemExit(f"not a package name: {name}")
        kept = KEPT / name
        if not right(kept, package):
            subprocess.run(
                ["gh", "release", "download", package["tag"], "--repo", os.environ["GITHUB_REPOSITORY"],
                 "--pattern", name, "--dir", KEPT, "--clobber"],
                check=False,
            )
        if right(kept, package):
            shutil.copyfile(kept, pathlib.Path("site/fdroid/repo") / name)
            print("added", name)
        else:
            print(f"::warning::{name} is missing in {package['tag']} or isn't the file from the list")


if __name__ == "__main__":
    main()
