"""Small Inter and JetBrains Mono for the app (needs fonttools).

python fonts.py <folder with Inter.ttf and JetBrainsMono.ttf> <mobile/android>

The sources are the variable fonts of Google Fonts (github.com/google/fonts, commit
ba5b6e57f9ba58c967fbe54dafb5eaa12fcc77c9, ofl/inter and ofl/jetbrainsmono). Kept: the weight axis,
Latin with all accents, Vietnamese, Greek, Cyrillic and the punctuation the app uses. Names of
files in other scripts are drawn with the system's fonts.
"""
import io
import sys
from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

RANGES = [(0x20, 0x7E), (0xA0, 0x24F), (0x250, 0x2AF), (0x2B0, 0x2FF), (0x300, 0x36F), (0x370, 0x3FF),
          (0x400, 0x4FF), (0x1E00, 0x1EFF), (0x2000, 0x206F), (0x2070, 0x209F), (0x20A0, 0x20C0),
          (0x2100, 0x214F), (0x2190, 0x21FF), (0x2200, 0x22FF), (0x2318, 0x2318), (0x25A0, 0x25FF),
          (0x2713, 0x2717), (0xFB00, 0xFB06), (0xFEFF, 0xFEFF), (0xFFFD, 0xFFFD)]
MONO = [(0x20, 0x7E), (0xA0, 0x17F), (0x2010, 0x2027), (0x2030, 0x203A), (0x20AC, 0x20AC),
        (0x2190, 0x2193), (0x2212, 0x2212), (0x2248, 0x2248), (0x2264, 0x2265)]


def make(src, out, ranges, features, wght, drop):
    f = TTFont(src)
    f = instancer.instantiateVariableFont(f, {**drop, "wght": wght})
    # Read again: the subsetter needs the tables as they are in a file.
    b = io.BytesIO()
    f.save(b)
    f = TTFont(io.BytesIO(b.getvalue()))
    o = subset.Options()
    o.layout_features = features
    o.hinting = False
    o.name_IDs = ["*"]
    o.notdef_outline = True
    s = subset.Subsetter(o)
    s.populate(unicodes=[c for a, b in ranges for c in range(a, b + 1)])
    s.subset(f)
    f.save(out)
    print(out, len(f.getGlyphOrder()), "glyphs", [(a.axisTag, a.minValue, a.maxValue) for a in f["fvar"].axes])


src, app = sys.argv[1:3]
base = ["kern", "liga", "calt", "ccmp", "locl", "mark", "mkmk"]
# cv05: l with a tail, cv08: I with serifs, ss03: round quotes, tnum: digits of one width.
make(src + "/Inter.ttf", app + "/app/src/main/res/font/inter.ttf", RANGES,
     base + ["cv05", "cv08", "ss03", "tnum", "case"], (400, 700), {"opsz": 14})
make(src + "/JetBrainsMono.ttf", app + "/app/src/main/res/font/jetbrains_mono.ttf", MONO,
     ["kern", "ccmp", "locl", "mark"], (400, 700), {})
