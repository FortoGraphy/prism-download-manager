"""Prints the labels of a new issue, separated by commas: where it happens (computer or phone, which
system) and what it is about. It reads only what was picked or written under the headings of the
issue forms (.github/ISSUE_TEMPLATE), and prints nothing but the labels written here.

  python3 scripts/issue-labels.py            the issue of the workflow's event (GITHUB_EVENT_PATH)
  python3 scripts/issue-labels.py --test     checks itself
"""

import json
import os
import re
import sys

SYSTEMS = {"windows": "windows", "macos": "macos", "ubuntu": "linux", "fedora": "linux", "arch": "linux", "linux": "linux"}
PARTS = {
    "Downloading files": "downloads",
    "Videos and music": "videos",
    "Torrents": "torrents",
    "Speed and connection": "network",
    "Browser extension": "extension",
    "The window and how it looks": "interface",
    "Installing and updating": "install",
    "Prism Send": "prism send",
}
WHERE = {"On the computer": ["desktop"], "On a phone or tablet": ["mobile"], "In the browser extension": ["desktop", "extension"], "Everywhere": ["desktop", "mobile"]}
INSTALLED = {"APK file": "android", "F-Droid repository": "android", "Obtainium": "android", "AltStore": "ios", "SideStore": "ios", "Sideloadly": "ios", "iloader": "ios"}
WRONG = {"Something doesn't work", "Prism crashed or froze", "I couldn't install it"}


def answers(body):
    """What stands under each heading of the form; an empty answer is left out."""
    parts = re.split(r"^### (.+?)\s*$", (body or "").replace("\r\n", "\n"), flags=re.M)
    found = {}
    for heading, text in zip(parts[1::2], parts[2::2]):
        text = text.strip()
        if text and text != "_No response_":
            found.setdefault(heading.strip(), text)
    return found


def labels(body):
    a = answers(body)
    out = []
    if "Phone or tablet" in a:
        out.append("mobile")
        system = INSTALLED.get(a.get("How did you install it?"))
        words = f"{a['Phone or tablet']} {a.get('System version', '')}".lower()
        if re.search(r"\b(iphone|ipad|ipados|ios)\b", words):
            system = "ios"
        elif re.search(r"\bandroid\b", words):
            system = "android"
        out += [system] if system else []
        result = a.get("How did it go?")
        out += ["bug"] if result in WRONG else ["works"] if result == "Everything I tried works" else []
    if "Operating system" in a:
        out.append("desktop")
        first = re.match(r"[a-z]+", a["Operating system"].lower())
        out += [SYSTEMS[first[0]]] if first and first[0] in SYSTEMS else []
    out += WHERE.get(a.get("Where would it help?"), [])
    part = PARTS.get(a.get("What is it about?"))
    out += [part] if part else []
    return list(dict.fromkeys(out))


def test():
    def form(**a):
        return "\r\n\r\n".join(f"### {k}\r\n\r\n{v}" for k, v in a.items())

    def check(body, want):
        assert labels(body) == want, (labels(body), want)

    bug = {"What happened?": "It stops.", "Prism version": "1.4.6", "Operating system": "Windows 11"}
    check(form(**bug), ["desktop", "windows"])
    check(form(**bug, **{"What is it about?": "Torrents"}), ["desktop", "windows", "torrents"])
    check(form(**{**bug, "Operating system": "Arch / other Linux"}), ["desktop", "linux"])
    check(form(**{**bug, "Operating system": "macOS (Intel)"}), ["desktop", "macos"])
    phone = {"How did it go?": "Something doesn't work", "Phone or tablet": "Pixel 9", "System version": "16", "How did you install it?": "APK file"}
    check(form(**phone), ["mobile", "android", "bug"])
    check(form(**{**phone, "Phone or tablet": "iPad Air 5", "How did you install it?": "Other"}), ["mobile", "ios", "bug"])
    check(form(**{**phone, "How did it go?": "Everything I tried works"}), ["mobile", "android", "works"])
    check(form(**{**phone, "How did you install it?": "Other"}), ["mobile", "bug"])
    check(form(**{"What would you like to do?": "Dark icons", "Where would it help?": "Everywhere"}), ["desktop", "mobile"])
    check(form(**{"What would you like to do?": "More", "Where would it help?": "In the browser extension"}), ["desktop", "extension"])
    check("no form at all, Operating system Windows", [])
    check(None, [])
    check(form(**{"Operating system": "_No response_", "What is it about?": "x,bug $(id)"}), [])
    print("ok")


if __name__ == "__main__":
    if "--test" in sys.argv:
        test()
    else:
        with open(os.environ["GITHUB_EVENT_PATH"], encoding="utf-8") as f:
            print(",".join(labels(json.load(f)["issue"]["body"])))
