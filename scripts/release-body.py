"""The text of a GitHub release: the top of docs/RELEASE_NOTES.md and only this version's
"What's new", so the files to download aren't buried under every earlier version (#211).

    python scripts/release-body.py docs/RELEASE_NOTES.md v1.2.14 > release-body.md
"""
import pathlib
import sys

NOTES_URL = "https://github.com/FortoGraphy/prism-download-manager/blob/main/docs/RELEASE_NOTES.md"

notes = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8").replace("\r\n", "\n")
version = sys.argv[2].lstrip("v")
intro, *sections = notes.split("\n## ")
heading = f"What's new in {version}"
section = next((s for s in sections if s.splitlines()[0].strip() == heading), None)
if section is None:
    sys.exit(f'docs/RELEASE_NOTES.md has no "## {heading}" section')
body = (
    f"{intro.rstrip()}\n\n## {section.rstrip()}\n\n"
    f"Earlier versions: [all release notes]({NOTES_URL}).\n"
)
sys.stdout.buffer.write(body.encode("utf-8"))
