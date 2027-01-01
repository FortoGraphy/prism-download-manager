#!/usr/bin/env python3
"""Writes mobile/licences.json: every part of other people in both apps, with its licence.

    python mobile/tools/licences.py [--android-libraries deps.txt] [--check]

Rust crates come from `cargo metadata`, the tools from mobile/tools/*/BUILD-INFO.txt, fonts from
the files beside them. The libraries of the Android app come from
    gradlew :app:dependencies --configuration releaseRuntimeClasspath > deps.txt
with their .pom files in Gradle's cache; without --android-libraries the ones already in the file
stay. --check only says whether the file is up to date (for the crates and tools).

Nothing under the GPL may get in: such a part ends the script with an error.
"""

import argparse
import glob
import hashlib
import json
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as ET

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT = os.path.join(ROOT, "mobile", "licences.json")
TARGETS = {"android": "aarch64-linux-android", "ios": "aarch64-apple-ios"}

# The best licence to use of "A OR B": the shortest one that asks for the least.
LIKED = ["MIT", "ISC", "BSD-2-Clause", "BSD-3-Clause", "Zlib", "0BSD", "Unlicense", "Apache-2.0", "Unicode-3.0", "BSL-1.0", "CC0-1.0", "MIT-0", "bzip2-1.0.6", "MPL-2.0"]
FINE = set(LIKED) | {"LGPL-2.1-or-later", "LGPL-2.0-or-later", "PSF-2.0", "OFL-1.1", "UnRAR", "Apache-2.0 WITH LLVM-exception"}

MIT = """MIT License

Copyright (c) {who}

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
"""

UNRAR = """UnRAR source code may be used in any software to handle RAR archives without limitations free of charge, but cannot be used to develop RAR (WinRAR) compatible archiver and to re-create RAR compression algorithm, which is proprietary. Distribution of modified UnRAR source code in separate form or as a part of other software is permitted, provided that full text of this paragraph, starting from "UnRAR source code" words, is included in license, or in documentation if license is not available, and in source code comments of resulting package.

All copyrights to RAR and UnRAR are owned by Alexander Roshal. UnRAR is distributed "as is", without warranty of any kind.

Prism only extracts RAR archives with it, it can't make them. The source Prism uses has small changes.
"""


class Book:
    """The parts and their texts; a text many parts share is kept once."""

    def __init__(self):
        self.parts = {}
        self.texts = {}

    def text(self, s):
        s = "\n".join(line.rstrip() for line in s.replace("\r\n", "\n").replace("\f", "\n").strip("\n\ufeff").split("\n"))
        key = hashlib.sha256(re.sub(r"\s+", " ", s).encode()).hexdigest()[:12]
        self.texts.setdefault(key, s)
        return key

    def add(self, name, version, licence, url, platform, kind, text, note=""):
        known = self.parts.get((kind, name, version))
        if known:
            if platform not in known["platforms"]:
                known["platforms"] = sorted(known["platforms"] + [platform])
            return
        self.parts[kind, name, version] = {
            "name": name, "version": version, "licence": licence, "url": url, "platforms": [platform], "kind": kind, "text": self.text(text),
        }
        if note:
            self.parts[kind, name, version]["note"] = note


def choices(expression):
    """The licences of an SPDX expression as [[either, or], and, ...], good enough for crates."""
    s = expression.replace("/", " OR ").replace("  ", " ")
    out, depth, part = [], 0, ""
    for token in re.split(r"(\(|\)| AND )", s):
        depth += (token == "(") - (token == ")")
        if token == " AND " and depth == 0:
            out.append(part)
            part = ""
        else:
            part += token
    out.append(part)
    return [[x.strip() for x in re.sub(r"[()]", "", p).split(" OR ")] for p in out if p.strip()]


def allowed(licence):
    return all(any(x in FINE for x in either) for either in choices(licence))


# ----- Rust -------------------------------------------------------------------------------------

def crates(book, platform):
    run = subprocess.run(
        ["cargo", "metadata", "--offline", "--locked", "--format-version", "1", "--filter-platform", TARGETS[platform],
         "--manifest-path", os.path.join(ROOT, "crates", "prism-mobile", "Cargo.toml")],
        capture_output=True, encoding="utf-8")
    if run.returncode:
        sys.exit(run.stderr)
    meta = json.loads(run.stdout)
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    todo = [i for i, p in packages.items() if p["name"] == "prism-mobile" and not p["source"]]
    seen = set()
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        for d in nodes[i]["deps"]:
            p = packages[d["pkg"]]
            macro = any("proc-macro" in t["kind"] for t in p["targets"])
            # What only builds the app isn't in it.
            if not macro and any(k["kind"] is None for k in d["dep_kinds"]):
                todo.append(d["pkg"])
    for i in sorted(seen):
        p = packages[i]
        home = os.path.dirname(p["manifest_path"])
        own = not p["source"]
        if own and not os.path.normpath(home).startswith(os.path.join(ROOT, "vendor")):
            continue
        licence = (p["license"] or "").replace("/", " OR ").replace("  ", " ")
        url = p["repository"] or p["homepage"] or f"https://crates.io/crates/{p['name']}"
        book.add(p["name"], p["version"], licence, url, platform, "crate", crate_text(p, home, licence))
        if p["name"] == "unrar_sys":
            book.add("UnRAR", "", "UnRAR", "https://www.rarlab.com/rar_add.htm", platform, "library", UNRAR)
    std = os.path.join(subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, encoding="utf-8").stdout.strip(), "share", "doc", "rust")
    mit = next((f for f in glob.glob(os.path.join(std, "LICENSE-MIT")) + glob.glob(os.path.join(std, "licenses", "MIT.txt"))), None)
    book.add("Rust standard library", "", "MIT OR Apache-2.0", "https://github.com/rust-lang/rust", platform, "library",
             read(mit) if mit else MIT.format(who="The Rust Project Contributors"))


def read(path):
    with open(path, encoding="utf-8", errors="replace") as f:
        return f.read()


def crate_text(p, home, licence):
    files = [f for f in sorted(os.listdir(home)) if re.match(r"(?i)(un)?(licen[sc]e|copying|copyright|notice)", f) and os.path.isfile(os.path.join(home, f))]
    # Of two licences to choose from only the chosen one is shown; of "A AND B" all of them.
    if " AND " not in licence and len(files) > 1:
        for want in LIKED:
            if any(want in either for either in choices(licence)):
                word = {"Unlicense": "unlicense", "MIT-0": "mit-0"}.get(want, want.split("-")[0].lower())
                picked = [f for f in files if word in f.lower()]
                if picked:
                    files = picked[:1] + [f for f in files if f.lower().startswith("notice")]
                    break
    text = "\n\n".join(read(os.path.join(home, f)) for f in files)
    # Some packages carry only the path a link led to.
    if len(text) > 200 or "copyright" in text.lower():
        return text
    who = ", ".join(re.sub(r"\s*<.*?>", "", a) for a in p["authors"]) or f"the authors of {p['name']}"
    if any("MIT" in either for either in choices(licence)):
        return MIT.format(who=who)
    if licence == "Apache-2.0":
        return f"Copyright {who}\n\n" + apache_text()
    return f"{p['name']} by {who}\n\nLicence: {licence}\n" + STANDARD.get(licence, "")


STANDARD = {
    "MPL-2.0": "\nThis Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. A copy of it is at https://mozilla.org/MPL/2.0/. The source of this part is at the address above; Prism uses it without changes.",
    "Apache-2.0": "\nLicensed under the Apache License, Version 2.0. A copy of it is at https://www.apache.org/licenses/LICENSE-2.0.",
    "Apache-2.0 WITH LLVM-exception": "\nLicensed under the Apache License, Version 2.0, with the LLVM exception. Copies are at https://www.apache.org/licenses/LICENSE-2.0 and https://llvm.org/LICENSE.txt.",
    "ISC": "\nPermission to use, copy, modify, and/or distribute this software for any purpose with or without fee is hereby granted, provided that the above copyright notice and this permission notice appear in all copies.\n\nTHE SOFTWARE IS PROVIDED \"AS IS\" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.",
    "Zlib": "\nThis software is provided 'as-is', without any express or implied warranty. In no event will the authors be held liable for any damages arising from the use of this software.\n\nPermission is granted to anyone to use this software for any purpose, including commercial applications, and to alter it and redistribute it freely, subject to the following restrictions:\n\n1. The origin of this software must not be misrepresented; you must not claim that you wrote the original software. If you use this software in a product, an acknowledgment in the product documentation would be appreciated but is not required.\n2. Altered source versions must be plainly marked as such, and must not be misrepresented as being the original software.\n3. This notice may not be removed or altered from any source distribution.",
    "CC0-1.0": "\nThe authors gave up their rights to this work: https://creativecommons.org/publicdomain/zero/1.0/",
}

# ----- ffmpeg, Python, yt-dlp and what they carry -------------------------------------------------

NAMES = {
    "ffmpeg": ("FFmpeg", "https://ffmpeg.org"), "lame": ("LAME", "https://lame.sourceforge.io"), "dav1d": ("dav1d", "https://code.videolan.org/videolan/dav1d"),
    "libvpx": ("libvpx", "https://chromium.googlesource.com/webm/libvpx"), "opus": ("Opus", "https://opus-codec.org"), "libwebp": ("libwebp", "https://chromium.googlesource.com/webm/libwebp"),
    "quickjs": ("QuickJS-ng", "https://github.com/quickjs-ng/quickjs"), "python": ("Python", "https://www.python.org"), "yt_dlp": ("yt-dlp", "https://github.com/yt-dlp/yt-dlp"),
    "yt_dlp_ejs": ("yt-dlp-ejs", "https://github.com/yt-dlp/ejs"), "certifi": ("certifi", "https://github.com/certifi/python-certifi"), "requests": ("Requests", "https://github.com/psf/requests"),
    "urllib3": ("urllib3", "https://github.com/urllib3/urllib3"), "idna": ("idna", "https://github.com/kjd/idna"), "charset_normalizer": ("charset-normalizer", "https://github.com/jawah/charset_normalizer"),
    "websockets": ("websockets", "https://github.com/python-websockets/websockets"), "pycryptodomex": ("PyCryptodome", "https://www.pycryptodome.org"), "brotli": ("Brotli", "https://github.com/google/brotli"),
    "libffi": ("libffi", "https://github.com/libffi/libffi"), "openssl": ("OpenSSL", "https://www.openssl.org"),
}
FILES = {"quickjs": "quickjs-ng", "yt_dlp": "yt-dlp", "yt_dlp_ejs": "yt-dlp-ejs", "charset_normalizer": "charset-normalizer"}
PROGRAMS = {"ffmpeg", "python", "yt_dlp", "quickjs"}

# Inside Python's official builds; only named there, so named here too.
INSIDE = {
    "bzip2": ("1.0.8", "bzip2-1.0.6", "https://sourceware.org/bzip2/"), "liblzma (XZ Utils)": ("", "0BSD", "https://tukaani.org/xz/"),
    "mpdecimal": ("", "BSD-2-Clause", "https://www.bytereef.org/mpdecimal/"), "Expat": ("", "MIT", "https://libexpat.github.io"), "HACL*": ("", "MIT", "https://github.com/hacl-star/hacl-star"),
}


def configuration(info, platform):
    """What FFmpeg was built with, one option on each line, without the names of the compiler's programs."""
    # Android's file has them indented, one on a line; the one of iOS as one text under its own heading.
    part = re.search(rf"^FFmpeg for {platform}\n-+\n(.*?)(?:\n\s*\n|\Z)", info, re.M | re.S)
    lines = part.group(1).split() if part else [line.strip() for line in info.splitlines() if re.match(r"\s+--", line)]
    out = [o for o in lines if not re.match(r"--(cc|cxx|ar|nm|ranlib|strip|prefix)=", o)]
    if not any(o.startswith("--enable-") for o in out):
        sys.exit(f"BUILD-INFO.txt of {platform} doesn't say how FFmpeg was built")
    return "\n".join(out)


def tools(book, platform):
    home = os.path.join(ROOT, "mobile", "tools", platform)
    info = read(os.path.join(home, "BUILD-INFO.txt"))
    found = re.findall(r"^(\S+?)-(\d[\w.]*?)(?:-\S+)?(?:\.tar\.\w+|\.whl|\.zip)\s+(\S+(?: AND \S+)*)\s+(https://\S+)", info, re.M)
    config = configuration(info, platform)
    python = None
    for name, version, licence, _ in found:
        key = name.lower()
        if key not in NAMES:
            sys.exit(f"{name} from BUILD-INFO.txt of {platform} isn't in NAMES")
        title, url = NAMES[key]
        file = os.path.join(home, "licences", FILES.get(key, key) + ".txt")
        text = read(file) if os.path.exists(file) else standard_tool(title, licence)
        if key == "python":
            python = text
        note = ""
        if key == "ffmpeg":
            note = (
                "Prism uses FFmpeg under the GNU Lesser General Public License, version 2.1 or later, without any part under the GPL or a non-free licence. FFmpeg stands in files of its own that can be replaced: "
                "Prism's source has the script that makes them (mobile/tools/" + platform + "/build.sh), the changes made to it (patches) and where the unchanged source comes from.\n\n"
                "Source: https://ffmpeg.org/releases/ffmpeg-" + version + ".tar.xz\n\nConfiguration:\n" + config)
        kind = "program" if key in PROGRAMS else "library"
        # The way it is built differs, so FFmpeg stands in the list once for each system.
        book.add(title, version, licence.replace("+", " AND "), url, platform, kind + ("" if key != "ffmpeg" else "-" + platform), text, note)
    if platform == "android":
        book.add("OpenSSL", "3.5.10", "Apache-2.0", NAMES["openssl"][1], platform, "library", standard_tool("OpenSSL", "Apache-2.0"))
        book.add("libffi", "", "MIT", NAMES["libffi"][1], platform, "library", standard_tool("libffi", "MIT"))
        ndk = re.search(r"Android NDK ([\d.]+)", info)
        book.add("LLVM libc++", "NDK " + ndk.group(1) if ndk else "", "Apache-2.0 WITH LLVM-exception", "https://libcxx.llvm.org", platform, "library", standard_tool("LLVM libc++", "Apache-2.0 WITH LLVM-exception"))
    for name, (version, licence, url) in INSIDE.items():
        # Python's own text has the licences of the others too, under their names.
        text = {"bzip2-1.0.6": BZIP2, "0BSD": BSD0}.get(licence, python)
        book.add(name, version, licence, url, platform, "library", text, "Inside Python. Its licence is in this text under its name." if text is python else "Inside Python.")


def standard_tool(name, licence):
    if licence == "MIT":
        return MIT.format(who={"libffi": "1996-2025 Anthony Green, Red Hat, Inc and others", "HACL*": "2016-2025 INRIA, CMU and Microsoft Corporation", "Expat": "1998-2000 Thai Open Source Software Center Ltd and Clark Cooper, 2001-2025 Expat maintainers"}.get(name, f"the authors of {name}"))
    if licence.startswith("Apache-2.0"):
        return apache_text() + (LLVM if "LLVM" in licence else "")
    sys.exit(f"no text of the licence of {name}: {licence}")


BZIP2 = """This program, "bzip2", the associated library "libbzip2", and all documentation, are copyright (C) 1996-2019 Julian R Seward. All rights reserved.

Redistribution and use in source and binary forms, with or without modification, are permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this list of conditions and the following disclaimer.

2. The origin of this software must not be misrepresented; you must not claim that you wrote the original software. If you use this software in a product, an acknowledgment in the product documentation would be appreciated but is not required.

3. Altered source versions must be plainly marked as such, and must not be misrepresented as being the original software.

4. The name of the author may not be used to endorse or promote products derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE AUTHOR ``AS IS'' AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
"""

BSD0 = """BSD Zero Clause License (0BSD)

Permission to use, copy, modify, and/or distribute this software for any purpose with or without fee is hereby granted.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.
"""

LLVM = """
---- LLVM Exceptions to the Apache 2.0 License ----

As an exception, if, as a result of your compiling your source code, portions of this Software are embedded into an Object form of such source code, you may redistribute such embedded portions in such Object form without complying with the conditions of Sections 4(a), 4(b) and 4(d) of the License.

In addition, if you combine or link compiled forms of this Software with software that is licensed under the GPLv2 ("Combined Software") and if a court of competent jurisdiction determines that the patent provision (Section 3), the indemnity provision (Section 9) or other Section of the License conflicts with the conditions of the GPLv2, you may retroactively and prospectively choose to deem waived or otherwise exclude such Section(s) of the License, but only in their entirety and only with respect to the Combined Software.
"""


def fonts(book):
    for name, file, url in (("Inter", "OFL-Inter.txt", "https://rsms.me/inter/"), ("JetBrains Mono", "OFL-JetBrainsMono.txt", "https://www.jetbrains.com/lp/mono/")):
        for platform in TARGETS:
            book.add(name, "", "OFL-1.1", url, platform, "font", read(os.path.join(ROOT, "app", "src", "design", "fonts", file)))


# ----- libraries of the Android app ---------------------------------------------------------------

SPDX = [
    (r"apache", "Apache-2.0"), (r"\bmit\b", "MIT"), (r"lgpl|lesser", "LGPL-2.1-or-later"), (r"bsd.*2|2.*bsd", "BSD-2-Clause"), (r"bsd", "BSD-3-Clause"),
]
KNOWN_GROUPS = {"net.java.dev.jna": ("Java Native Access (JNA)", "https://github.com/java-native-access/jna"), "io.coil-kt.coil3": ("Coil", "https://github.com/coil-kt/coil"), "androidx.media3": ("androidx.media3", "https://github.com/androidx/media"), "com.squareup.okio": ("Okio", "https://github.com/square/okio"), "com.squareup.okhttp3": ("OkHttp", "https://github.com/square/okhttp"), "org.jetbrains.kotlin": ("Kotlin", "https://github.com/JetBrains/kotlin"), "org.jetbrains.kotlinx": ("kotlinx", "https://github.com/Kotlin")}


# Their .pom says nothing: the licence of the crate the library is made from.
SAID = {"org.rustls:rustls-platform-verifier": (["MIT OR Apache-2.0"], "https://github.com/rustls/rustls-platform-verifier")}


def pom(cache, group, artifact, version):
    files = glob.glob(os.path.join(glob.escape(os.path.join(cache, group, artifact, version)), "*", "*.pom"))
    if not files:
        return None
    tree = ET.fromstring(re.sub(r'\sxmlns="[^"]+"', "", read(files[0]), count=1))
    names = [n.text.strip() for n in tree.findall("./licenses/license/name") if n.text]
    url = (tree.findtext("./url") or "").strip()
    parent = tree.find("./parent")
    if not names and parent is not None:
        up = pom(cache, parent.findtext("groupId").strip(), parent.findtext("artifactId").strip(), parent.findtext("version").strip())
        if up:
            return up[0], url or up[1]
    return names, url


def libraries(book, deps):
    cache = os.path.join(os.environ.get("GRADLE_USER_HOME") or os.path.join(os.path.expanduser("~"), ".gradle"), "caches", "modules-2", "files-2.1")
    found = set()
    for line in read(deps).splitlines():
        m = re.search(r"[+\\]--- ([\w.-]+):([\w.-]+)(?::([\w.-]+))?(?: -> (?:([\w.-]+):([\w.-]+):)?([\w.-]+))?(.*)$", line)
        # "(c)" is only a wish of a version, a BOM isn't in the app.
        if m and "(c)" not in m.group(7) and not m.group(2).endswith("bom"):
            found.add((m.group(4) or m.group(1), m.group(5) or m.group(2), m.group(6) or m.group(3)))
    groups = {}
    for group, artifact, version in sorted(found):
        info = pom(cache, group, artifact, version)
        if info is None:
            sys.exit(f"{group}:{artifact}:{version} has no .pom in Gradle's cache")
        names, info = SAID.get(f"{group}:{artifact}", (sorted({next((s for r, s in SPDX if re.search(r, n, re.I)), n) for n in info[0]}), info[1]))
        if not names:
            sys.exit(f"{group}:{artifact}:{version} doesn't say its licence")
        groups.setdefault((group, " OR ".join(names)), []).append((artifact, version, info))
    apache = apache_text()
    for (group, licence), all_ in sorted(groups.items()):
        title, url = KNOWN_GROUPS.get(group, (group, next((u for _, _, u in all_ if u), "")))
        versions = sorted({v for _, v, _ in all_})
        note = "\n".join(f"{group}:{a}:{v}" for a, v, _ in all_)
        text = apache if "Apache-2.0" in licence else standard_tool(title, licence)
        book.add(title, versions[0] if len(versions) == 1 else "", licence, url.replace("http://", "https://"), "android", "library", text, note)


def apache_text():
    for f in glob.glob(os.path.join(os.path.expanduser("~"), ".cargo", "registry", "src", "*", "*", "LICENSE-APACHE")) + [os.path.join(ROOT, "vendor", "unrar", "LICENSE-APACHE")]:
        s = read(f)
        # The licence itself, not one with somebody's name filled in at its end.
        if "END OF TERMS AND CONDITIONS" in s:
            return s.split("APPENDIX")[0].rstrip() + "\n" if "APPENDIX" in s else s
    sys.exit("no text of the Apache licence")


# ----- all together -------------------------------------------------------------------------------

def main():
    a = argparse.ArgumentParser()
    a.add_argument("--android-libraries")
    a.add_argument("--check", action="store_true")
    a = a.parse_args()
    book = Book()
    fonts(book)
    for platform in TARGETS:
        crates(book, platform)
        tools(book, platform)
    old = json.load(open(OUT, encoding="utf-8")) if os.path.exists(OUT) else {"parts": [], "texts": {}}
    if a.android_libraries:
        libraries(book, a.android_libraries)
    else:
        have = {(p["name"]) for p in book.parts.values() if p["kind"] == "library"}
        for p in old["parts"]:
            if p["kind"] == "library" and p["name"] not in have and p.get("note", "").split("\n")[0].count(":") == 2:
                book.add(p["name"], p["version"], p["licence"], p["url"], "android", "library", old["texts"][p["text"]], p["note"])
    parts = list(book.parts.values())
    for p in parts:
        p["kind"] = p["kind"].split("-")[0]
    bad = [f"{p['name']}: {p['licence'] or 'no licence'}" for p in parts if not p["licence"] or not allowed(p["licence"])]
    if bad:
        sys.exit("These licences can't be in Prism:\n" + "\n".join(bad))
    order = {"program": 0, "library": 1, "font": 2, "crate": 3}
    parts.sort(key=lambda p: (order[p["kind"]], p["name"].lower(), p["version"]))
    # One part a line, so a change is easy to read.
    lines = ",\n".join("  " + json.dumps(p, ensure_ascii=False) for p in parts)
    texts = ",\n".join("  " + json.dumps(k) + ": " + json.dumps(book.texts[k], ensure_ascii=False) for k in sorted({p["text"] for p in parts}))
    new = '{"parts": [\n' + lines + '\n], "texts": {\n' + texts + "\n}}\n"
    if a.check:
        if json.loads(new) != old:
            sys.exit("mobile/licences.json is out of date: run mobile/tools/licences.py")
        return
    with open(OUT, "w", encoding="utf-8", newline="\n") as f:
        f.write(new)
    print(f"{len(parts)} parts, {len(book.texts)} texts, {os.path.getsize(OUT) // 1024} KB")


main()
