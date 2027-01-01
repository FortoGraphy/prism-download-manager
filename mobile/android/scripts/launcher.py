"""Launcher icon, themed icon and splash picture from marketing/logo-pack/svg/prism-app-icon.svg.

python launcher.py <mobile/android>

Android has no dashes or blur in vector drawables, so every dash is its own line and the glow is
left to the background. The icon's tile (896 of 1024) becomes the 72 dp the launcher shows.
"""
import math
import sys

RES = sys.argv[1] + "/app/src/main/res/"
K = 72 / 896
X = lambda v: round(18 + (v * 11 + 149 - 64) * K, 3)
Y = lambda v: round(18 + (v * 11 + 176.5 - 64) * K, 3)
W = lambda v: round(v * 11 * K, 3)
# start, end, colour, the first dashes (the last one runs to the edge)
RAYS = [((41, 31.5), (78, 2.8), "#ff7f8f", (9, 3.5, 6, 3.5)), ((41.6, 32.6), (82, 17.6), "#f2c14e", (6, 3.5, 10, 3.5)),
        ((42, 34), (84, 34), "#2ed3a9", (11, 3.5, 5, 3.5)), ((42.2, 35.4), (82, 50.7), "#46a8ff", (7, 3.5, 9, 3.5)),
        ((42, 36.6), (78, 64.8), "#8b7bff", (10, 3.5, 7, 3.5))]
HEAD = ('<vector xmlns:android="http://schemas.android.com/apk/res/android" xmlns:aapt="http://schemas.android.com/aapt"\n'
        '    android:width="108dp" android:height="108dp" android:viewportWidth="108" android:viewportHeight="108">\n')


def dashes(a, b, pattern):
    length = math.dist(a, b)
    at, out = 0.0, []
    for i in range(0, len(pattern), 2):
        out.append((at, at + pattern[i]))
        at += pattern[i] + pattern[i + 1]
    out.append((at, length))
    p = lambda t: (a[0] + (b[0] - a[0]) * t / length, a[1] + (b[1] - a[1]) * t / length)
    return "".join("M%s %sL%s %s" % (X(p(s)[0]), Y(p(s)[1]), X(p(e)[0]), Y(p(e)[1])) for s, e in out)


def triangle():
    """The logo's "M24.4 9.6a3 3 0 0 1 5.2 0l20.3 37.3a3 3 0 0 1-2.6 4.4H6.7a3 3 0 0 1-2.6-4.4z"."""
    r = W(3)
    pt = lambda x, y: f"{X(x)} {Y(y)}"
    return (f"M{pt(24.4, 9.6)}A{r} {r} 0 0 1 {pt(29.6, 9.6)}L{pt(49.9, 46.9)}A{r} {r} 0 0 1 {pt(47.3, 51.3)}"
            f"L{pt(6.7, 51.3)}A{r} {r} 0 0 1 {pt(4.1, 46.9)}z")


def gradient(attr, x1, y1, x2, y2, stops):
    items = "".join(f'<item android:offset="{o}" android:color="{c}"/>' for o, c in stops)
    return (f'<aapt:attr name="android:{attr}"><gradient android:type="linear" android:startX="{X(x1)}" android:startY="{Y(y1)}" '
            f'android:endX="{X(x2)}" android:endY="{Y(y2)}">{items}</gradient></aapt:attr>')


def line(d, width, colour, alpha=None):
    a = f' android:strokeAlpha="{alpha}"' if alpha else ""
    return f'    <path android:pathData="{d}" android:strokeColor="{colour}"{a} android:strokeWidth="{W(width)}" android:strokeLineCap="round"/>\n'


def write(name, text):
    with open(RES + name, "w", encoding="utf-8", newline="\n") as f:
        f.write(text)


L = lambda x1, y1, x2, y2: f"M{X(x1)} {Y(y1)}L{X(x2)} {Y(y2)}"
fg = HEAD
fg += (f'    <path android:pathData="{L(-14, 47.7, 10.6, 34.7)}" android:strokeWidth="{W(3.2)}" android:strokeLineCap="round">'
       + gradient("strokeColor", -10, 0, 11, 0, [(0, "#00ffffff"), (1, "#ffffffff")]) + "</path>\n")
for a, b, colour, pattern in RAYS:
    fg += line(L(*a, *b), 7.5, colour, 0.16)
for a, b, colour, pattern in RAYS:
    fg += line(dashes(a, b, pattern), 3.4, colour)
fg += f'    <path android:pathData="{triangle()}" android:fillColor="#0c0d16" android:fillAlpha="0.35"/>\n'
fg += (f'    <path android:pathData="{triangle()}" android:strokeWidth="{W(1.8)}" android:strokeLineJoin="round">'
       + gradient("fillColor", 10, 8, 46, 54, [(0, "#94ffffff"), (.45, "#38c9c8ff"), (1, "#52ffffff")])
       + gradient("strokeColor", 8, 8, 48, 54, [(0, "#ffffffff"), (.5, "#66ffffff"), (1, "#d9ffffff")]) + "</path>\n")
fg += line(L(11.5, 34.6, 41.2, 33.8), 1.8, "#ffffff", 0.6)
fg += line(L(22.6, 14.2, 9.4, 38.6), 1.2, "#ffffff", 0.75)
write("drawable/ic_launcher_foreground.xml", fg + "</vector>\n")

mono = HEAD + line(L(-14, 47.7, 10.6, 34.7), 3.2, "#ffffff")
for a, b, colour, pattern in RAYS:
    mono += line(dashes(a, b, pattern), 3.4, "#ffffff")
mono += f'    <path android:pathData="{triangle()}" android:strokeColor="#ffffff" android:strokeWidth="{W(3)}" android:strokeLineJoin="round"/>\n'
write("drawable/ic_launcher_monochrome.xml", mono + "</vector>\n")

bg = (HEAD + '    <path android:pathData="M0 0h108v108H0z"><aapt:attr name="android:fillColor"><gradient android:type="linear" android:startX="54" android:startY="18" '
      'android:endX="54" android:endY="90"><item android:offset="0" android:color="#262741"/><item android:offset="0.55" android:color="#11121c"/>'
      '<item android:offset="1" android:color="#08090e"/></gradient></aapt:attr></path>\n')
for x, y, r, c in [(33, 31, 42, "7c78ff"), (85, 79, 40, "2fcbe6")]:
    a = "8c" if c == "7c78ff" else "38"
    bg += (f'    <path android:pathData="M0 0h108v108H0z"><aapt:attr name="android:fillColor"><gradient android:type="radial" android:centerX="{x}" android:centerY="{y}" '
           f'android:gradientRadius="{r}"><item android:offset="0" android:color="#{a}{c}"/><item android:offset="1" android:color="#00{c}"/></gradient></aapt:attr></path>\n')
write("drawable/ic_launcher_background.xml", bg + "</vector>\n")
write("mipmap-anydpi/ic_launcher.xml", '<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n'
      '    <background android:drawable="@drawable/ic_launcher_background"/>\n    <foreground android:drawable="@drawable/ic_launcher_foreground"/>\n'
      '    <monochrome android:drawable="@drawable/ic_launcher_monochrome"/>\n</adaptive-icon>\n')

# The status bar's icon: only the shape, on the 24 grid with the prism filled to stay readable.
S = lambda v: round(v * 24 / 64, 3)
stat = '<vector xmlns:android="http://schemas.android.com/apk/res/android" android:width="24dp" android:height="24dp" android:viewportWidth="24" android:viewportHeight="24">\n'
ln = lambda x1, y1, x2, y2, w: f'    <path android:pathData="M{S(x1)} {S(y1)}L{S(x2)} {S(y2)}" android:strokeColor="#ffffff" android:strokeWidth="{w}" android:strokeLineCap="round"/>\n'
stat += ln(2.5, 39.5, 9, 36, 1.8) + ln(45, 28, 60, 16.5, 1.8) + ln(47, 36, 61.5, 36, 1.8) + ln(50, 44.5, 60, 52, 1.8)
stat += '    <path android:pathData="M10.1 4.1L17.6 17.8a1 1 0 0 1-0.9 1.5H3.3a1 1 0 0 1-0.9-1.5z" android:fillColor="#ffffff" android:strokeColor="#ffffff" android:strokeWidth="0.8" android:strokeLineJoin="round"/>\n'
write("drawable/ic_stat_prism.xml", stat + "</vector>\n")
