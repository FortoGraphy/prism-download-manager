"""Check an official Prism release file without running it. Python 3.9+."""
import argparse
import hashlib
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

REPO = "FortoGraphy/prism-download-manager"


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def verify(path, tag, expected=None, commit=None):
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", tag):
        raise ValueError("Expected a stable tag such as v1.4.4")
    if commit and not re.fullmatch("[0-9a-f]{40}", commit):
        raise ValueError("Expected the full lowercase Git commit ID")
    if not path.is_file() or path.is_symlink() or not path.stat().st_size:
        raise ValueError("Expected a non-empty regular release file")
    path = path.resolve(strict=True)
    before = digest(path)
    print("SHA-256", before, flush=True)
    if expected is not None and before != expected.lower():
        raise ValueError("SHA-256 mismatch")
    gh = shutil.which("gh.exe" if sys.platform == "win32" else "gh")
    if not gh or Path(gh).resolve().parent in (Path.cwd(), path.parent):
        raise ValueError("Install current GitHub CLI on PATH outside the working and download folders")
    args = [str(Path(gh).resolve()), "attestation", "verify", str(path),
            "--repo", REPO, "--signer-workflow", REPO + "/.github/workflows/release.yml",
            "--source-ref", "refs/tags/" + tag]
    if commit:
        args.extend(["--source-digest", commit])
    with tempfile.TemporaryDirectory() as clean:
        subprocess.run(args, cwd=clean, check=True, timeout=120, stdin=subprocess.DEVNULL)
    if digest(path) != before:
        raise ValueError("File changed during verification")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("file", type=Path)
    parser.add_argument("tag")
    parser.add_argument("--sha256")
    parser.add_argument("--commit")
    args = parser.parse_args()
    try:
        verify(args.file, args.tag, args.sha256, args.commit)
    except (ValueError, OSError, subprocess.SubprocessError) as error:
        print("Provenance unverified.", error, file=sys.stderr)
        return 1
    print("Build provenance verified. This is not a malware scan.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
