"""What makes a folder an iPhone app: property lists, icons, fonts, texts, extensions.
Used by mobile/tools/ipa.py (real devices) and sim.py (the simulator)."""

from __future__ import annotations

import plistlib
import shutil
from pathlib import Path

IOS = Path(__file__).resolve().parent.parent
BUNDLE_ID = "app.prism.mobile"
EXTENSIONS = ("PrismShare", "PrismWidget")
# The icon in light, dark and tinted. Apple's actool makes it (.github/workflows/mobile-icon.yml);
# without it the loose files are the icon, always the same one.
ICONS = IOS / "Resources/AppIcon/Assets.car"


def ids(value, new: str):
    """Our bundle ID everywhere in a property list, replaced by another."""
    if isinstance(value, dict):
        return {k: ids(v, new) for k, v in value.items()}
    if isinstance(value, list):
        return [ids(v, new) for v in value]
    return value.replace(BUNDLE_ID, new) if isinstance(value, str) else value


def plist(name: str, bundle_id: str, platform: str, extra: dict, version: str | None = None, build: str | None = None) -> dict:
    d = ids(plistlib.loads((IOS / "Config" / f"{name}-Info.plist").read_bytes()), bundle_id)
    d["CFBundleIdentifier"] = bundle_id if name == "Prism" else f"{bundle_id}.{name}"
    d["CFBundleExecutable"] = name
    d["CFBundleSupportedPlatforms"] = [platform]
    if version:
        d["CFBundleShortVersionString"] = version
    if build:
        d["CFBundleVersion"] = build
    d.update(extra)
    if name == "Prism":
        icon_name(d)
    return d


def icon_name(d: dict) -> None:
    if ICONS.is_file():
        for key in ("CFBundleIcons", "CFBundleIcons~ipad"):
            d[key]["CFBundlePrimaryIcon"]["CFBundleIconName"] = "AppIcon"


def task_ids(d: dict, bundle_id: str, others: list[str]) -> None:
    """Background tasks must be listed under the ID the app really has. AltStore and xtool change
    the ID when they sign but not this list, so the names it would get can be added before."""
    key = "BGTaskSchedulerPermittedIdentifiers"
    own = d[key]
    d[key] = own + [t.replace(bundle_id, o, 1) for o in others for t in own]


def fill(app: Path) -> None:
    """Everything but the programs, property lists and frameworks."""
    res = IOS / "Resources"
    for name in ("Fonts", "Texts", "Sounds"):
        shutil.copytree(res / name, app / name)
    # The system looks for icons only at the top of the bundle.
    for icon in sorted((res / "AppIcon").iterdir()):
        shutil.copy2(icon, app / icon.name)
    for lproj in sorted(res.glob("*.lproj")):
        shutil.copytree(lproj, app / lproj.name)
    if (res / "python").is_dir():
        shutil.copytree(res / "python", app / "python", symlinks=False)
    licences = IOS.parent / "licences.json"
    if licences.is_file():
        shutil.copy2(licences, app / "licences.json")
    for ext in EXTENSIONS:
        folder = app / "PlugIns" / f"{ext}.appex"
        folder.mkdir(parents=True)
        shutil.copytree(res / "ExtensionTexts", folder / "ExtensionTexts")


def write_plist(d: dict, to: Path, text: bool = False) -> None:
    to.write_bytes(plistlib.dumps(d, fmt=plistlib.FMT_XML if text else plistlib.FMT_BINARY))
