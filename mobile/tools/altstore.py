"""Makes the source that AltStore and SideStore read: `python -I altstore.py IPA URL OUT [options]`.

Whatever can be read from the IPA is taken from it: AltStore refuses an app whose permissions or
version differ from what the source says. An existing OUT keeps its older versions.
Format: https://faq.altstore.io/developers/make-a-source
"""

import argparse
import json
import pathlib
import plistlib
import re
import struct
import sys
import zipfile

APP = {
    "name": "Prism",
    "developerName": "FortoGraphy",
    "subtitle": "Fast downloads of files, videos and torrents",
    "localizedDescription": (
        "Prism downloads files, videos, music and torrents and keeps going when the connection drops.\n\n"
        "• Share a link to Prism from any app and the download starts\n"
        "• Prism Browser finds the files and videos on a page\n"
        "• Prism Tube plays and downloads videos\n"
        "• Prism Send moves files between your phone, tablet and computer\n\n"
        "Free and open source, without ads and without collecting data.\n\n"
        "This is a beta: please tell us what doesn't work on your device.\n\n"
        "Keep the app extensions when AltStore or SideStore asks, sharing to Prism needs them."
    ),
    "tintColor": "#635BFF",
    "category": "utilities",
}
# Entitlements that every signing adds by itself; AltStore doesn't want them listed.
OWN = {"application-identifier", "com.apple.developer.team-identifier", "get-task-allow", "keychain-access-groups"}


def entitlements(binary):
    """From the code signature of a thin or fat Mach-O file."""
    offsets = [0]
    if binary[:4] == b"\xca\xfe\xba\xbe":
        offsets = [struct.unpack_from(">I", binary, 8 + 20 * i + 8)[0] for i in range(struct.unpack_from(">I", binary, 4)[0])]
    found = {}
    for at in offsets:
        if binary[at : at + 4] != b"\xcf\xfa\xed\xfe":
            raise SystemExit("not a 64-bit iPhone program")
        step, commands = at + 32, struct.unpack_from("<I", binary, at + 16)[0]
        for _ in range(commands):
            kind, size = struct.unpack_from("<II", binary, step)
            if kind == 0x1D:  # LC_CODE_SIGNATURE
                blob = at + struct.unpack_from("<I", binary, step + 8)[0]
                for i in range(struct.unpack_from(">I", binary, blob + 8)[0]):
                    slot, off = struct.unpack_from(">II", binary, blob + 12 + 8 * i)
                    magic, length = struct.unpack_from(">II", binary, blob + off)
                    if slot == 5 and magic == 0xFADE7171:
                        found |= plistlib.loads(binary[blob + off + 8 : blob + off + length])
            step += size
    return found


def read(ipa):
    z = zipfile.ZipFile(ipa)
    roots = [m.group(1) for n in z.namelist() if (m := re.fullmatch(r"(Payload/[^/]+\.app/(?:PlugIns/[^/]+\.appex/)?)Info\.plist", n))]
    rights, privacy, main = set(), {}, None
    for root in sorted(roots, key=len):
        info = plistlib.loads(z.read(root + "Info.plist"))
        main = main or info
        rights |= entitlements(z.read(root + info["CFBundleExecutable"])).keys()
        privacy |= {k: v for k, v in info.items() if k.startswith("NS") and k.endswith("UsageDescription")}
    return main, sorted(rights - OWN), dict(sorted(privacy.items()))


def main():
    a = argparse.ArgumentParser()
    a.add_argument("ipa", type=pathlib.Path)
    a.add_argument("url", help="where the IPA can be downloaded")
    a.add_argument("out", type=pathlib.Path)
    a.add_argument("--date", required=True, help="2027-01-01")
    a.add_argument("--notes", default="")
    a.add_argument("--site", default="https://prismdl.site")
    a.add_argument("--icon", required=True)
    a.add_argument("--screenshot", action="append", default=[])
    o = a.parse_args()
    for link in [o.url, o.icon, o.site, *o.screenshot]:
        if not link.startswith("https://"):
            sys.exit(f"not an https address: {link}")

    info, rights, privacy = read(o.ipa)
    version = {
        "version": info["CFBundleShortVersionString"],
        "buildVersion": info["CFBundleVersion"],
        "date": o.date,
        "localizedDescription": o.notes,
        "downloadURL": o.url,
        "size": o.ipa.stat().st_size,
        "minOSVersion": info["MinimumOSVersion"],
    }
    old = json.loads(o.out.read_text(encoding="utf8"))["apps"][0]["versions"] if o.out.exists() else []
    app = {
        "bundleIdentifier": info["CFBundleIdentifier"],
        **APP,
        "iconURL": o.icon,
        "screenshots": o.screenshot,
        # The first one is the newest for AltStore, whatever the date says.
        "versions": [version, *(v for v in old if v["buildVersion"] != version["buildVersion"])],
        "appPermissions": {"entitlements": rights, "privacy": privacy},
    }
    source = {
        "name": "Prism",
        "subtitle": "Prism for iPhone and iPad",
        "description": "The beta of Prism Download Manager for phones and tablets.",
        "iconURL": o.icon,
        "website": o.site,
        "tintColor": APP["tintColor"],
        "featuredApps": [app["bundleIdentifier"]],
        "apps": [app],
        "news": [],
    }
    o.out.write_text(json.dumps(source, ensure_ascii=False, indent=2) + "\n", encoding="utf8", newline="\n")
    print(f"{o.out}: {version['version']} ({version['buildVersion']}), {version['size']} bytes, {rights}, {list(privacy)}")


if __name__ == "__main__":
    main()
