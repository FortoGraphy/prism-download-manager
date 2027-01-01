#!/usr/bin/env python3
"""Generates what the iOS app takes from the desktop app: colours, icons and texts.

    python mobile/ios/tools/gen.py            tokens, icons and texts (run by every build)
    python mobile/ios/tools/gen.py check      the same, but only reports problems
    python mobile/ios/tools/gen.py fonts      Resources/Fonts from the desktop's woff2 files
                                              (needs `pip install fonttools brotli`)
    python mobile/ios/tools/gen.py appicon    Resources/AppIcon from assets/brand (needs Pillow)

Everything is written into folders that git ignores, except fonts and the app icon, which rarely
change. Only the standard library is needed for the first two.
"""
import json
import plistlib
import math
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

IOS = Path(__file__).resolve().parents[1]
REPO = IOS.parents[1]
SHARED = IOS / "Sources/PrismShared/Generated"
RES = IOS / "Resources"
LANGUAGES = ["en", "cs", "es", "id", "zh"]
# Must have every text the code uses. What another one lacks shows in English; `mobile/tools/i18n.py`
# and LanguageTests find it.
COMPLETE = "cs"
# What Apple calls a language, where its name differs from ours.
APPLE = {"zh": "zh-Hans"}

problems: list[str] = []
# Worth fixing, but the app can be built.
notes: list[str] = []


def problem(text: str) -> None:
    problems.append(text)


def write(path: Path, text: str) -> None:
    """Only when it changed, so nothing is compiled again for nothing."""
    path.parent.mkdir(parents=True, exist_ok=True)
    data = text.encode("utf-8")
    if not path.exists() or path.read_bytes() != data:
        path.write_bytes(data)


def camel(name: str) -> str:
    head, *rest = re.split(r"[-_]", name)
    return head + "".join(p[:1].upper() + p[1:] for p in rest)


# ----- colours -------------------------------------------------------------------------------

# Names in the app and the desktop's variables.
PALETTE = [
    ("canvas", "bg-canvas"), ("ambient2", "ambient-2"), ("ambient3", "ambient-3"),
    ("sunken", "surface-sunken"), ("base", "surface-base"), ("raised", "surface-raised"),
    ("overlay", "surface-overlay"), ("inverse", "surface-inverse"),
    ("hover", "state-hover"), ("pressed", "state-pressed"),
    ("text", "text-primary"), ("text2", "text-secondary"), ("text3", "text-tertiary"),
    ("textDisabled", "text-disabled"), ("textInverse", "text-inverse"),
    ("borderSubtle", "border-subtle"), ("border", "border-default"), ("borderStrong", "border-strong"),
    ("divider", "divider"),
    ("control", "control-bg"), ("controlPressed", "control-bg-pressed"), ("controlBorder", "control-border"),
    ("input", "input-bg"), ("inputBorder", "input-border"), ("track", "track-bg"),
    ("switchOff", "switch-off"), ("scrim", "scrim"),
    ("success", "success"), ("warning", "warning"), ("danger", "danger"), ("info", "info"), ("neutral", "neutral"),
    ("typeVideo", "type-video"), ("typeAudio", "type-audio"), ("typeImage", "type-image"),
    ("typeArchive", "type-archive"), ("typeDocument", "type-document"), ("typeProgram", "type-program"),
    ("typeOther", "type-other"),
    ("glassTint", "glass-tint"), ("glassTintStrong", "glass-tint-strong"),
    ("glassSolid", "glass-fallback"), ("glassSolidStrong", "glass-fallback-strong"),
    ("spectrum1", "spectrum-1"), ("spectrum2", "spectrum-2"), ("spectrum3", "spectrum-3"),
    ("spectrum4", "spectrum-4"), ("spectrum5", "spectrum-5"), ("spectrum6", "spectrum-6"),
    ("spectrum7", "spectrum-7"), ("spectrum8", "spectrum-8"),
]
ACCENTS = ["prism", "cyan", "emerald", "amber", "rose", "graphite"]
METRICS = [
    ("radiusXS", "radius-xs"), ("radiusS", "radius-sm"), ("radiusM", "radius-md"), ("radiusL", "radius-lg"),
    ("radiusXL", "radius-xl"), ("radius2XL", "radius-2xl"),
]
DURATIONS = [
    ("instant", "dur-instant"), ("fast", "dur-fast"), ("base", "dur-base"), ("slow", "dur-slow"),
    ("slower", "dur-slower"), ("progress", "dur-progress"),
]


def css_blocks(text: str) -> list[tuple[list[str], dict[str, str]]]:
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    out = []
    for m in re.finditer(r"([^{}]+)\{([^{}]*)\}", text):
        selectors = [s.strip() for s in m[1].split(",")]
        values = {}
        for d in m[2].split(";"):
            if ":" in d and d.strip().startswith("--"):
                k, v = d.split(":", 1)
                values[k.strip()[2:]] = " ".join(v.split())
        out.append((selectors, values))
    return out


def colour(value: str, scope: dict[str, str]) -> tuple[float, float, float, float]:
    value = re.sub(r"var\(--([\w-]+)\)", lambda m: scope[m[1]], value).strip()
    if m := re.fullmatch(r"#([0-9a-fA-F]{6})", value):
        h = m[1]
        return tuple(int(h[i:i + 2], 16) / 255 for i in (0, 2, 4)) + (1.0,)
    if m := re.fullmatch(r"rgb\(\s*(\d+)[ ,]+(\d+)[ ,]+(\d+)(?:\s*/\s*([\d.]+))?\s*\)", value):
        return (int(m[1]) / 255, int(m[2]) / 255, int(m[3]) / 255, float(m[4] or 1))
    raise ValueError(f"not a colour: {value}")


def swift_colour(c: tuple[float, float, float, float]) -> str:
    r, g, b, a = (f"{round(v, 4):g}" for v in c)
    return f"RGBA({r}, {g}, {b}, {a})"


def tokens() -> None:
    blocks = css_blocks((REPO / "app/src/design/tokens.css").read_text(encoding="utf-8"))
    base, dark, light = {}, {}, {}
    accents: dict[tuple[str, str], dict[str, str]] = {}
    for selectors, values in blocks:
        for s in selectors:
            if s == ":root":
                base.update(values)
            elif s == '[data-theme="dark"]':
                dark.update(values)
            elif s == '[data-theme="light"]':
                light.update(values)
            elif m := re.fullmatch(r'(?:\[data-theme="(light)"\])?\[data-accent="(\w+)"\]', s):
                accents[(m[1] or "dark", m[2])] = values
    out = [
        "// Generated by tools/gen.py from app/src/design/tokens.css. Do not edit.",
        "",
        "/// The colours of one theme.",
        "public struct Palette: Equatable, Sendable {",
        "    public var " + ", ".join(f for f, _ in PALETTE) + ": RGBA",
        "}",
        "",
        "extension Palette {",
    ]
    for name, own in (("dark", {**base, **dark}), ("light", {**base, **dark, **light})):
        out.append(f"    public static let {name} = Palette(")
        rows = []
        for field, var in PALETTE:
            try:
                rows.append(f"        {field}: {swift_colour(colour(own[var], own))}")
            except (KeyError, ValueError) as e:
                problem(f"tokens.css: --{var} ({name}): {e}")
        out.append(",\n".join(rows))
        out.append("    )")
    out += ["}", "", "extension AccentColors {", "    static let all: [String: (dark: AccentColors, light: AccentColors)] = ["]
    for a in ACCENTS:
        pair = []
        for theme in ("dark", "light"):
            v = accents.get((theme, a)) or accents.get(("dark", a)) or {}
            try:
                parts = [swift_colour(colour(v[k], v)) for k in ("accent", "accent-solid", "accent-contrast", "accent-2")]
                rgb = v["accent-rgb"].split()
                parts.insert(1, swift_colour(tuple(int(x) / 255 for x in rgb) + (1.0,)))
                pair.append(f"{theme}: AccentColors(text: {parts[0]}, tint: {parts[1]}, solid: {parts[2]}, onSolid: {parts[3]}, second: {parts[4]})")
            except (KeyError, ValueError) as e:
                problem(f"tokens.css: accent {a} ({theme}): {e}")
        out.append(f'        "{a}": ({", ".join(pair)}),')
    out += ["    ]", "}", "", "public enum Metric {"]
    for field, var in METRICS:
        out.append(f"    public static let {field}: Double = {base[var].removesuffix('px')}")
    out += ["}", "", "/// Durations in seconds.", "public enum Pace {"]
    for field, var in DURATIONS:
        v = base[var]
        secs = float(v[:-2]) / 1000 if v.endswith("ms") else float(v[:-1])
        out.append(f"    public static let {field}: Double = {secs:g}")
    out += ["}", ""]
    write(SHARED / "Tokens.swift", "\n".join(out))


# ----- icons ---------------------------------------------------------------------------------

NUMBER = re.compile(r"[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?")


def path_tokens(d: str) -> list[str]:
    out, i = [], 0
    arc_at = None  # flags of an arc may be written without spaces ("0 01.5.5")
    while i < len(d):
        ch = d[i]
        if ch in " ,\t\r\n":
            i += 1
        elif ch.isalpha():
            out.append(ch)
            arc_at = 0 if ch in "aA" else None
            i += 1
        else:
            if arc_at is not None and arc_at % 7 in (3, 4):
                out.append(d[i])
                i += 1
            else:
                m = NUMBER.match(d, i)
                if not m:
                    raise ValueError(f"path: {d[i:i + 12]!r}")
                out.append(m[0])
                i = m.end()
            if arc_at is not None:
                arc_at += 1
    return out


def arc(x1, y1, rx, ry, phi, large, sweep, x2, y2) -> list[tuple]:
    """An SVG arc as cubic curves (SVG 2, appendix B.2.4)."""
    if rx == 0 or ry == 0:
        return [("L", x2, y2)]
    if (x1, y1) == (x2, y2):
        return []
    rx, ry, phi = abs(rx), abs(ry), math.radians(phi)
    cos, sin = math.cos(phi), math.sin(phi)
    dx, dy = (x1 - x2) / 2, (y1 - y2) / 2
    xp, yp = cos * dx + sin * dy, -sin * dx + cos * dy
    lam = xp * xp / (rx * rx) + yp * yp / (ry * ry)
    if lam > 1:
        rx, ry = rx * math.sqrt(lam), ry * math.sqrt(lam)
    num = rx * rx * ry * ry - rx * rx * yp * yp - ry * ry * xp * xp
    den = rx * rx * yp * yp + ry * ry * xp * xp
    k = math.sqrt(max(0.0, num / den)) * (-1 if large == sweep else 1)
    cxp, cyp = k * rx * yp / ry, -k * ry * xp / rx
    cx, cy = cos * cxp - sin * cyp + (x1 + x2) / 2, sin * cxp + cos * cyp + (y1 + y2) / 2
    a1 = math.atan2((yp - cyp) / ry, (xp - cxp) / rx)
    a2 = math.atan2((-yp - cyp) / ry, (-xp - cxp) / rx)
    da = a2 - a1
    if sweep and da < 0:
        da += 2 * math.pi
    if not sweep and da > 0:
        da -= 2 * math.pi
    n = max(1, math.ceil(abs(da) / (math.pi / 2) - 1e-9))
    step = da / n
    t = 4 / 3 * math.tan(step / 4)
    out = []
    for i in range(n):
        s, e = a1 + i * step, a1 + (i + 1) * step

        def at(ang, off):
            px = rx * (math.cos(ang) - off * math.sin(ang))
            py = ry * (math.sin(ang) + off * math.cos(ang))
            return cos * px - sin * py + cx, sin * px + cos * py + cy

        out.append(("C", *at(s, t), *at(e, -t), *at(e, 0)))
    x, y = out[-1][5], out[-1][6]
    if abs(x - x2) < 1e-6 and abs(y - y2) < 1e-6:
        out[-1] = (*out[-1][:5], x2, y2)
    return out


def path_ops(d: str) -> list[tuple]:
    """Any SVG path as absolute M, L, C and Z."""
    t = path_tokens(d)
    out: list[tuple] = []
    i = 0
    x = y = sx = sy = 0.0
    cmd = ""
    last = None  # the control point for S and T

    def num() -> float:
        nonlocal i
        i += 1
        return float(t[i - 1])

    while i < len(t):
        if t[i].isalpha() and len(t[i]) == 1:
            cmd = t[i]
            i += 1
        rel = cmd.islower()
        c = cmd.upper()
        ox, oy = (x, y) if rel else (0.0, 0.0)
        ctrl = None
        if c == "Z":
            out.append(("Z",))
            x, y = sx, sy
        elif c == "M":
            x, y = ox + num(), oy + num()
            sx, sy = x, y
            out.append(("M", x, y))
            cmd = "l" if rel else "L"
        elif c == "L":
            x, y = ox + num(), oy + num()
            out.append(("L", x, y))
        elif c == "H":
            x = ox + num()
            out.append(("L", x, y))
        elif c == "V":
            y = oy + num()
            out.append(("L", x, y))
        elif c in "CS":
            if c == "C":
                x1, y1 = ox + num(), oy + num()
            else:
                x1, y1 = (2 * x - last[1], 2 * y - last[2]) if last and last[0] == "C" else (x, y)
            x2, y2 = ox + num(), oy + num()
            x, y = ox + num(), oy + num()
            out.append(("C", x1, y1, x2, y2, x, y))
            ctrl = ("C", x2, y2)
        elif c in "QT":
            if c == "Q":
                qx, qy = ox + num(), oy + num()
            else:
                qx, qy = (2 * x - last[1], 2 * y - last[2]) if last and last[0] == "Q" else (x, y)
            nx, ny = ox + num(), oy + num()
            out.append(("C", x + 2 / 3 * (qx - x), y + 2 / 3 * (qy - y), nx + 2 / 3 * (qx - nx), ny + 2 / 3 * (qy - ny), nx, ny))
            x, y = nx, ny
            ctrl = ("Q", qx, qy)
        elif c == "A":
            rx, ry, phi, large, sweep = num(), num(), num(), num(), num()
            nx, ny = ox + num(), oy + num()
            out += arc(x, y, rx, ry, phi, bool(large), bool(sweep), nx, ny)
            x, y = nx, ny
        else:
            raise ValueError(f"unknown path command {cmd}")
        last = ctrl
    return out


def shape_ops(el: ET.Element) -> list[tuple]:
    tag = el.tag.split("}")[-1]

    def f(name: str, default: float = 0) -> float:
        return float(el.get(name, default))

    if tag == "path":
        return path_ops(el.get("d", ""))
    if tag in ("circle", "ellipse"):
        rx = f("r") if tag == "circle" else f("rx")
        ry = f("r") if tag == "circle" else f("ry")
        cx, cy = f("cx"), f("cy")
        return path_ops(f"M{cx - rx} {cy}A{rx} {ry} 0 1 1 {cx + rx} {cy}A{rx} {ry} 0 1 1 {cx - rx} {cy}Z")
    if tag == "rect":
        x, y, w, h = f("x"), f("y"), f("width"), f("height")
        r = min(float(el.get("rx") or el.get("ry") or 0), w / 2, h / 2)
        if r <= 0:
            return path_ops(f"M{x} {y}h{w}v{h}h{-w}Z")
        return path_ops(
            f"M{x + r} {y}H{x + w - r}A{r} {r} 0 0 1 {x + w} {y + r}V{y + h - r}A{r} {r} 0 0 1 {x + w - r} {y + h}"
            f"H{x + r}A{r} {r} 0 0 1 {x} {y + h - r}V{y + r}A{r} {r} 0 0 1 {x + r} {y}Z"
        )
    if tag == "line":
        return path_ops(f"M{f('x1')} {f('y1')}L{f('x2')} {f('y2')}")
    if tag in ("polyline", "polygon"):
        return path_ops("M" + el.get("points", "").strip() + ("Z" if tag == "polygon" else ""))
    raise ValueError(f"<{tag}> isn't supported")


def ops_text(ops: list[tuple]) -> str:
    return "".join(o[0] + " ".join(f"{round(v, 3):g}" for v in o[1:]) for o in ops)


def icon_files() -> dict[str, Path]:
    out = {p.stem: p for p in sorted((REPO / "app/src/design/icons/svg").glob("*.svg"))}
    # What both phones have, and what only iOS knows (its sign for sharing).
    for d in (REPO / "mobile/icons", IOS / "Icons"):
        for p in sorted(d.glob("*.svg")):
            out[p.stem] = p
    return out


def icons() -> set[str]:
    rows, names = [], set()
    for name, path in icon_files().items():
        # "s" + path: a line, "f" + path: a filled shape, "d<a>,<b>" before a path: a dashed line.
        parts: dict[str, str] = {}
        try:
            root = ET.fromstring(path.read_text(encoding="utf-8"))
            if root.get("viewBox") != "0 0 24 24":
                raise ValueError("the grid isn't 24 × 24")
            for el in root:
                ops = ops_text(shape_ops(el))
                filled = el.get("fill", root.get("fill")) not in (None, "none")
                stroked = el.get("stroke", root.get("stroke")) not in (None, "none")
                dash = el.get("stroke-dasharray")
                if filled:
                    parts["f"] = parts.get("f", "") + ops
                if stroked:
                    key = "s" if not dash else "d" + ",".join(re.split(r"[ ,]+", dash.strip())) + ":"
                    parts[key] = parts.get(key, "") + ops
        except (ET.ParseError, ValueError) as e:
            problem(f"{path.name}: {e}")
            continue
        names.add(name)
        rows.append(f'        "{name}": "{"|".join(k + v for k, v in parts.items())}",')
    write(SHARED / "IconData.swift", "\n".join([
        "// Generated by tools/gen.py from app/src/design/icons/svg, mobile/icons and mobile/ios/Icons. Do not edit.",
        "",
        "enum IconData {",
        "    static let paths: [String: String] = [",
        *rows,
        "    ]",
        *logo(),
        "}",
        "",
    ]))
    return names


def logo() -> list[str]:
    """The mark on its 64 × 64 grid, from the desktop's LogoMark.tsx."""
    src = (REPO / "app/src/components/LogoMark.tsx").read_text(encoding="utf-8")
    prism = re.search(r'const PRISM = "([^"]+)"', src)
    rays = re.findall(r'\["(#[0-9a-f]{6})", "([^"]+)", "([\d. ]+)"\]', src)
    if not prism or len(rays) != 5:
        problem("LogoMark.tsx: the logo isn't written as it used to be")
        return []
    out = [f'    static let logoPrism = "{ops_text(path_ops(prism[1]))}"',
           "    static let logoRays: [(color: String, path: String, dash: [Double])] = ["]
    out += [f'        ("{c}", "{ops_text(path_ops(d))}", [{", ".join(dash.split())}]),' for c, d, dash in rays]
    return out + ["    ]"]


def rust_icon_names() -> dict[str, str]:
    """Icon names the core gives to the apps, with where they come from."""
    out: dict[str, str] = {}
    src = REPO / "crates/prism-mobile/src"

    def add(names, where):
        for n in names:
            out.setdefault(n, where)

    texts = (src / "texts.rs").read_text(encoding="utf-8")
    body = texts[texts.find("pub fn file_visual"):]
    add((m[1] for m in re.finditer(r'\(\s*"([a-z0-9-]+)",\s*"type-[a-z]+"\s*\)', body[:body.find("#[cfg(test)]")])), "texts.rs")
    schema = (src / "schema.rs").read_text(encoding="utf-8")
    add((m[1] for m in re.finditer(r'section\(\s*"[^"]+",\s*"[^"]+",\s*"([a-z0-9-]+)"', schema)), "schema.rs")
    types = (src / "types.rs").read_text(encoding="utf-8")
    block = types[types.find("let builtin_icon"):]
    add(re.findall(r'"([a-z0-9-]+)"', block[:block.find("];" if "];" in block[:600] else ".contains")]), "types.rs")
    for f in src.glob("*.rs"):
        code = f.read_text(encoding="utf-8").split("#[cfg(test)]")[0]
        add((m[1] for m in re.finditer(r'\bicon:\s*"([a-z0-9-]+)"', code)), f.name)
    # Categories keep icons picked on the desktop.
    present = (REPO / "app/src/lib/present.ts").read_text(encoding="utf-8")
    pick = present[present.find("CATEGORY_ICON_CHOICES"):]
    add(re.findall(r'"([a-z0-9-]+)"', pick[:pick.find("];")]), "present.ts")
    return out


# ----- texts ---------------------------------------------------------------------------------

STRING = r'"((?:[^"\\\n]|\\.)*)"'
KEY = re.compile(r"(?<![\w.])(?:t|tk|LText|Phrase)\(\s*" + STRING)
KEY_ARG = re.compile(r"\b(?:key):\s*" + STRING)
ICON = re.compile(r"(?<![\w.])(?:Icon)\(\s*" + STRING + r"|\bicon:\s*" + STRING)


def unescape(s: str) -> str:
    s = re.sub(r"\\u\{([0-9a-fA-F]+)\}", lambda m: chr(int(m[1], 16)), s)
    return re.sub(r"\\(.)", lambda m: {"n": "\n", "t": "\t", "0": "\0"}.get(m[1], m[1]), s)


def swift_files(*targets: str) -> list[Path]:
    out = []
    for t in targets:
        out += [p for p in sorted((IOS / "Sources" / t).rglob("*.swift")) if "Generated" not in p.parts]
    return out


def used(pattern: re.Pattern, files: list[Path]) -> dict[str, str]:
    out: dict[str, str] = {}
    for p in files:
        text = p.read_text(encoding="utf-8")
        for m in pattern.finditer(text):
            raw = next(g for g in m.groups() if g is not None)
            line = text.count("\n", 0, m.start()) + 1
            start = text.rfind("\n", 0, m.start()) + 1
            if "//" in text[start:m.start()] and "://" not in text[start:m.start()]:
                continue
            if "\\(" in raw:
                if pattern is KEY:
                    problem(f"{p.relative_to(IOS)}:{line}: a key can't have \\(…) in it: {raw}")
                continue
            out.setdefault(unescape(raw), f"{p.relative_to(IOS).as_posix()}:{line}")
    return out


def catalog(lang: str, parts=("app", "ios")) -> dict:
    out: dict = {}
    files = [REPO / f"app/src/locales/{lang}.json", REPO / f"mobile/i18n/{lang}.json"]
    for part in parts:
        files += sorted((REPO / f"mobile/i18n/{part}").glob(f"*.{lang}.json"))
    for f in files:
        if not f.exists():
            continue
        try:
            own = json.loads(f.read_text(encoding="utf-8"))
        except ValueError as e:
            problem(f"{f.relative_to(REPO)}: {e}")
            continue
        for k, v in own.items():
            if lang == COMPLETE and k in out and out[k] != v:
                # Each phone may say a word its own way; ours win.
                (notes if f.parent.name in ("app", "ios") else problems).append(
                    f"{f.relative_to(REPO).as_posix()}: “{k}” already has another translation: {out[k]!r} ≠ {v!r}"
                )
            out[k] = v
    return out


def placeholders(entry) -> set[str]:
    forms = [entry] if isinstance(entry, str) else list(entry.values())
    return set(re.findall(r"\{(\w+)\}", " ".join(forms)))


def texts() -> None:
    app = used(KEY, swift_files("PrismShared", "Prism")) | used(KEY_ARG, swift_files("Prism"))
    extensions = used(KEY, swift_files("PrismShared", "PrismShare", "PrismWidget"))
    for lang in LANGUAGES:
        full = catalog(lang)
        if lang == COMPLETE:
            for k, where in sorted({**extensions, **app}.items(), key=lambda x: x[1]):
                if k not in full:
                    problem(f"{where}: no {lang} text for “{k}”")
                elif placeholders(k) - placeholders(full[k]) - {"count"}:
                    problem(f"{where}: the {lang} text for “{k}” lost a placeholder")
            for k in sorted({**extensions, **app}.keys() & full.keys() - catalog(lang, ("ios",)).keys()):
                notes.append(f"“{k}” is only in Android's mobile/i18n/app; copy it to mobile/i18n/ios")
        compact = lambda d: json.dumps(d, ensure_ascii=False, separators=(",", ":"), sort_keys=True)
        write(RES / f"Texts/{lang}.json", compact(full))
        # Extensions are small processes: only what they say.
        write(RES / f"ExtensionTexts/{lang}.json", compact({k: full[k] for k in extensions if k in full}))


def plist_texts() -> None:
    """What the system says for the app (why it wants the camera…), in the phone's language. The
    English is in the property list itself and is the key, as everywhere."""
    info = plistlib.loads((IOS / "Config/Prism-Info.plist").read_bytes())
    asked = {k: v for k, v in info.items() if k.endswith("UsageDescription")}
    asked |= {d["CFBundleTypeName"]: d["CFBundleTypeName"] for d in info["CFBundleDocumentTypes"]}
    for lang in LANGUAGES:
        full = catalog(lang)
        for v in asked.values():
            if lang == COMPLETE and v not in full:
                problem(f"Config/Prism-Info.plist: no {lang} text for “{v}”")
        # The apostrophe as `Language` shows it.
        said = {k: full.get(v, v).replace("'", "’") for k, v in asked.items()}
        lines = [f"{json.dumps(k, ensure_ascii=False)} = {json.dumps(v, ensure_ascii=False)};" for k, v in said.items()]
        write(RES / f"{APPLE.get(lang, lang)}.lproj/InfoPlist.strings", "\n".join(lines) + "\n")


def sounds() -> None:
    """The same sounds as on the PC."""
    src, out = REPO / "app/public/sounds", RES / "Sounds"
    out.mkdir(parents=True, exist_ok=True)
    for old in out.iterdir():
        if not (src / old.name).is_file():
            old.unlink()
    for f in src.glob("*.wav"):
        data = f.read_bytes()
        if not (out / f.name).is_file() or (out / f.name).read_bytes() != data:
            (out / f.name).write_bytes(data)


def check_icons(names: set[str]) -> None:
    for n, where in rust_icon_names().items():
        if n not in names:
            problem(f"{where}: the core uses the icon “{n}”, which doesn't exist")
    for n, where in used(ICON, swift_files("PrismShared", "Prism", "PrismShare", "PrismWidget")).items():
        if n not in names:
            problem(f"{where}: no icon “{n}”")


# ----- fonts and the app icon ----------------------------------------------------------------

FONTS = [
    # source, axes, family, style, PostScript name, weight class
    ("InterVariable", {"wght": 400, "opsz": 14}, "Inter", "Regular", 400),
    ("InterVariable", {"wght": 500, "opsz": 14}, "Inter", "Medium", 500),
    ("InterVariable", {"wght": 600, "opsz": 14}, "Inter", "SemiBold", 600),
    ("InterVariable", {"wght": 680, "opsz": 14}, "Inter", "Bold", 700),
    ("InterVariable", {"wght": 640, "opsz": 28}, "Inter Display", "SemiBold", 600),
    ("InterVariable", {"wght": 680, "opsz": 32}, "Inter Display", "Bold", 700),
    ("JetBrainsMonoVariable", {"wght": 400}, "JetBrains Mono", "Regular", 400),
    ("JetBrainsMonoVariable", {"wght": 500}, "JetBrains Mono", "Medium", 500),
    ("JetBrainsMonoVariable", {"wght": 600}, "JetBrains Mono", "SemiBold", 600),
]


def fonts() -> None:
    import tempfile
    from fontTools.merge import Merger
    from fontTools.ttLib import TTFont
    from fontTools.varLib.instancer import instantiateVariableFont

    src = REPO / "app/src/design/fonts"
    out = RES / "Fonts"
    out.mkdir(parents=True, exist_ok=True)
    for source, axes, family, style, weight in FONTS:
        ps = f"{family.replace(' ', '')}-{style}"
        with tempfile.TemporaryDirectory() as tmp:
            parts = []
            for subset in ("latin", "latin-ext", "vietnamese"):
                f = instantiateVariableFont(TTFont(src / f"{source}-{subset}.woff2"), axes, inplace=True)
                f.flavor = None
                for tag in ("STAT", "MVAR", "HVAR", "avar", "GDEF"):
                    if tag in f:
                        del f[tag]
                part = Path(tmp) / f"{subset}.ttf"
                f.save(part)
                parts.append(str(part))
            font = Merger().merge(parts)
        name = font["name"]
        name.names = [n for n in name.names if n.nameID in (0, 13, 14)]
        for nid, value in {1: f"{family} {style}", 2: "Regular", 3: f"Prism {ps}", 4: f"{family} {style}",
                           5: "Version 1.0", 6: ps, 16: family, 17: style}.items():
            name.setName(value, nid, 3, 1, 0x409)
            name.setName(value, nid, 1, 0, 0)
        font["OS/2"].usWeightClass = weight
        font.save(out / f"{ps}.ttf")
        print(f"{ps}.ttf  {(out / f'{ps}.ttf').stat().st_size // 1024} KB, {len(font.getBestCmap())} characters")
    for lic in ("OFL-Inter.txt", "OFL-JetBrainsMono.txt"):
        (out / lic).write_bytes((src / lic).read_bytes())


# iOS reads loose icon files named in Info.plist, so no asset catalog (Xcode's actool) is needed.
APP_ICONS = [
    ("AppIcon60x60@2x.png", 120), ("AppIcon60x60@3x.png", 180),
    ("AppIcon76x76@2x~ipad.png", 152), ("AppIcon83.5x83.5@2x~ipad.png", 167),
    ("AppIcon40x40@2x.png", 80), ("AppIcon40x40@3x.png", 120), ("AppIcon40x40@2x~ipad.png", 80),
    ("AppIcon29x29@2x.png", 58), ("AppIcon29x29@3x.png", 87), ("AppIcon29x29@2x~ipad.png", 58),
    ("AppIcon20x20@2x.png", 40), ("AppIcon20x20@3x.png", 60), ("AppIcon20x20@2x~ipad.png", 40),
]


def appicon(source: str | None = None) -> None:
    from PIL import Image

    im = Image.open(source or IOS / "tools/appicon-1024.png").convert("RGB")
    out = RES / "AppIcon"
    out.mkdir(parents=True, exist_ok=True)
    for name, px in APP_ICONS:
        im.resize((px, px), Image.LANCZOS).save(out / name, optimize=True)
    print(f"{len(APP_ICONS)} icon files in {out}")


def main() -> int:
    what = sys.argv[1] if len(sys.argv) > 1 else "all"
    if what == "fonts":
        fonts()
        return 0
    if what == "appicon":
        appicon(*sys.argv[2:3])
        return 0
    if what not in ("all", "check"):
        print(__doc__)
        return 2
    tokens()
    names = icons()
    texts()
    plist_texts()
    sounds()
    check_icons(names)
    for n in sorted(set(notes)):
        print(f"note: {n}")
    for p in problems:
        print(f"error: {p}", file=sys.stderr)
    if not problems:
        print(f"tokens, {len(names)} icons and texts are up to date")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.stderr.reconfigure(encoding="utf-8")
    sys.exit(main())
