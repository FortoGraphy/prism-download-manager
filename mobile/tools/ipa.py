"""Builds the iPhone and iPad app: core, Swift code, extensions, and one .ipa in mobile/dist.

    python mobile/tools/ipa.py                 everything
    python mobile/tools/ipa.py --skip-core     with the core that is in mobile/ios/Core
    python mobile/tools/ipa.py --team ABCDE12345

On Windows the core is built in one WSL distribution (--core-distro) and the app in another that
has Swift with an iOS SDK (--distro); there the sources are copied to ~/work/PrismMobile. On a Mac
and in Linux it all runs where it is started. Several builds at once each need a folder of their own:
PRISM_IOS_WORK=<name>. PRISM_IOS_DISTRO says which distribution has Swift.

The signature is ad hoc: it holds the entitlements, and SideStore, AltStore, Sideloadly or xtool
replace it with one for the phone. They change the bundle ID too. `--team` adds the IDs that the
team would get to the list of background tasks (see bundle.task_ids).
"""

from __future__ import annotations

import argparse
import datetime
import os
import plistlib
import re
import shutil
import stat
import struct
import subprocess
import sys
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve()
MOBILE = HERE.parent.parent
IOS = MOBILE / "ios"
REPO = MOBILE.parent
WORK = os.environ.get("PRISM_IOS_WORK", "PrismMobile")
DISTRO = os.environ.get("PRISM_IOS_DISTRO", "PrismBuild")
sys.path.insert(0, str(IOS / "tools"))
import bundle  # noqa: E402

PROGRAMS = {"Prism": "PrismApp", "PrismShare": "PrismShareExtension", "PrismWidget": "PrismWidgetExtension"}


def say(text: str) -> None:
    print(f"== {text}", flush=True)


def fail(text: str):
    sys.exit(f"error: {text}")


def run(*cmd, **kw) -> None:
    r = subprocess.run([str(c) for c in cmd], **kw)
    if r.returncode:
        fail(f"{Path(str(cmd[0])).name} ended with {r.returncode}")


def output(*cmd) -> str:
    return subprocess.run([str(c) for c in cmd], check=True, capture_output=True, text=True).stdout.strip()


# ---- Windows: hand the work to WSL -------------------------------------------------------------


def wsl_path(p: Path) -> str:
    p = p.resolve()
    return f"/mnt/{p.drive[0].lower()}{p.as_posix()[2:]}"


def inside(distro: str, *cmd: str) -> list[str]:
    return ["wsl.exe", "-d", distro, "--cd", "/", "--exec", *cmd]


def wsl(distro: str, script: str) -> None:
    script = f"export PRISM_IOS_WORK='{WORK}'\n{script}"
    path = "/opt/swift/usr/bin:$HOME/.cargo/bin:$HOME/.local/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
    r = subprocess.run(inside(distro, "/bin/bash", "-c", f'set -euo pipefail; export PATH="{path}"\n{script}'))
    if r.returncode:
        fail(f"the build in {distro} ended with {r.returncode}")


def fetch(distro: str, script: str, to: Path) -> Path:
    """The file whose path `script` prints, out of the distribution into the folder `to`. Windows
    writes it: the distribution may see the repository only to read."""
    path = output(*inside(distro, "/bin/bash", "-c", script))
    size = int(output(*inside(distro, "/usr/bin/stat", "-c", "%s", path)))
    to.mkdir(parents=True, exist_ok=True)
    whole = to / path.rsplit("/", 1)[-1]
    part = whole.with_name(whole.name + ".part")
    with part.open("wb") as o:
        r = subprocess.run(inside(distro, "/bin/cat", path), stdout=o)
    if r.returncode or part.stat().st_size != size:
        fail(f"{path} didn't come out of {distro} whole")
    part.replace(whole)
    return whole


def stage(repo: str, *skip: str) -> str:
    """Copies mobile/ios into the distribution. Reading from the Windows disk can fail for a moment
    when WSL is short of memory, so it tries again. Old files of that copy go away; the script makes
    sure that it is that copy and nothing else, and never follows into another disk."""
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]*", WORK):
        fail(f"PRISM_IOS_WORK can't be {WORK!r}")
    skips = " ".join(f"--exclude '{x}'" for x in (".build", "xtool", *skip))
    return f"""
work=$HOME/work/{WORK}/mobile
case "$work" in /root/work/[A-Za-z0-9]*/mobile|/home/[a-z]*/work/[A-Za-z0-9]*/mobile) ;; *) echo "error: $work is no folder for work" >&2; exit 1 ;; esac
mkdir -p "$work/ios" "$work/tools"
for try in 1 2 3 4; do
  rsync -a --one-file-system --delete {skips} '{repo}/mobile/ios/' "${{work:?}}/ios/" && break
  [ $try = 4 ] && {{ echo "error: the sources couldn't be copied" >&2; exit 1; }}
  sleep 3
done
"""


def generate() -> None:
    """Colours, icons and texts from the desktop app. The copy in WSL gets them ready."""
    if (REPO / "app/src/locales").is_dir():
        run(sys.executable, IOS / "tools/gen.py")


def on_windows(a: argparse.Namespace, rest: list[str]) -> None:
    repo = wsl_path(REPO)
    generate()
    if not a.skip_core:
        say(f"core in {a.core_distro}")
        kind = "simulator" if a.simulator else "device"
        made = f"$HOME/work/{WORK}/core"
        wsl(a.core_distro, f"cd '{repo}'; tr -d '\\r' < mobile/tools/core-ios.sh > /tmp/prism-core-ios.sh; PRISM_REPO='{repo}' PRISM_CORE_OUT=\"{made}\" bash /tmp/prism-core-ios.sh {kind} bindings")
        for f in (f"lib/{kind}/libprism_mobile.a", "Swift/prism_mobile.swift", "FFI/include/prism_mobileFFI.h", "FFI/include/module.modulemap"):
            fetch(a.core_distro, f'echo "{made}/{f}"', IOS / "Core" / Path(f).parent)
    say(f"app in {a.distro}")
    args = " ".join(f"'{r}'" for r in rest)
    others = [f"Core/lib/{k}" for k in ("isim", "device" if a.simulator else "simulator")]
    wsl(a.distro, stage(repo, *others) + f"""
cp '{repo}/mobile/tools/ipa.py' "$work/tools/"
cp '{repo}/mobile/licences.json' "$work/" 2>/dev/null || true
python3 "$work/tools/ipa.py" --skip-core --out "$work/dist" {args}""")
    if not a.simulator:
        ipa = fetch(a.distro, f'ls -t "$HOME/work/{WORK}/mobile/dist"/*.ipa | head -1', a.out)
        say(f"{ipa} ({ipa.stat().st_size / 1e6:.1f} MB)")


# ---- the build ---------------------------------------------------------------------------------

MAC = sys.platform == "darwin"


def swift_build(debug: bool, simulator: bool) -> Path:
    """Compiles the package and returns the folder with the programs."""
    conf = "debug" if debug else "release"
    if MAC:
        sdk = output("xcrun", "--sdk", "iphonesimulator" if simulator else "iphoneos", "--show-sdk-path")
        base = ["xcrun", "swift", "build", "--sdk", sdk, "--triple", "arm64-apple-ios17.0" + ("-simulator" if simulator else "")]
    else:
        # The newer build system of SwiftPM doesn't know Apple's platforms outside a Mac.
        base = ["swift", "build", "--build-system", "native", "--swift-sdk", "arm64-apple-ios" + ("-simulator" if simulator else "")]
    base += ["--package-path", IOS, "-c", conf, "-Xswiftc", "-gnone"]
    env = {**os.environ, "PRISM_PROGRAMS": "1", "PRISM_CORE": "simulator" if simulator else "device"}
    for program in PROGRAMS.values():
        run(*base, "--product", program, env=env)
    r = subprocess.run([str(c) for c in [*base, "--show-bin-path"]], env=env, capture_output=True, text=True, check=True)
    return Path(r.stdout.strip().splitlines()[-1])


def sdk_keys(simulator: bool) -> dict:
    """What Xcode writes about the SDK. Stores and signing tools read some of it."""
    name = "iphonesimulator" if simulator else "iphoneos"
    if MAC:
        root = Path(output("xcrun", "--sdk", name, "--show-sdk-path"))
    else:
        folder = "iPhoneSimulator" if simulator else "iPhoneOS"
        found = sorted(Path.home().glob(f".swiftpm/swift-sdks/darwin.artifactbundle/Developer/Platforms/{folder}.platform/Developer/SDKs/{folder}*.sdk/SDKSettings.plist"))
        root = found[-1].parent if found else None
    keys = {"DTPlatformName": name}
    settings = root and root / "SDKSettings.plist"
    if settings and settings.is_file():
        v = plistlib.loads(settings.read_bytes())["Version"]
        keys |= {"DTPlatformVersion": v, "DTSDKName": f"{name}{v}"}
    return keys


def frameworks(app: Path, simulator: bool) -> list[Path]:
    """The right slice of each XCFramework."""
    out = []
    for x in sorted((IOS / "Frameworks").glob("*.xcframework")):
        info = plistlib.loads((x / "Info.plist").read_bytes())
        lib = next(
            (l for l in info["AvailableLibraries"] if l["SupportedPlatform"] == "ios" and ("SupportedPlatformVariant" in l) == simulator),
            None,
        )
        if not lib:
            fail(f"{x.name} has nothing for a {'simulator' if simulator else 'device'}")
        to = app / "Frameworks" / lib["LibraryPath"]
        to.parent.mkdir(exist_ok=True)
        shutil.copytree(x / lib["LibraryIdentifier"] / lib["LibraryPath"], to, ignore=shutil.ignore_patterns("Headers", "Modules", "_CodeSignature"))
        out.append(to)
    return out


def strip(program: Path) -> None:
    """Names for a debugger: a third of the program, and with folders of this computer."""
    if MAC:
        run("xcrun", "strip", "-S", "-x", program)
        return
    # The Swift toolchain has only the second one.
    tool = shutil.which("llvm-strip") or shutil.which("llvm-objcopy")
    if not tool:
        fail("no llvm-strip or llvm-objcopy")
    run(tool, "--strip-debug", "--discard-all", program)


def sign(path: Path, entitlements: Path | None) -> None:
    if MAC:
        cmd = ["codesign", "--force", "--sign", "-", "--generate-entitlement-der"]
        run(*cmd, *(["--entitlements", entitlements] if entitlements else []), path)
        return
    cmd = ["rcodesign", "sign", "--shallow"]
    r = subprocess.run([str(c) for c in [*cmd, *(["--entitlements-xml-file", entitlements] if entitlements else []), path]], capture_output=True, text=True)
    if r.returncode:
        fail(f"rcodesign: {r.stderr[-2000:]}")


def make_app(programs: Path, to: Path, a: argparse.Namespace) -> Path:
    app = to / "Payload" / "Prism.app"
    shutil.rmtree(to, ignore_errors=True)
    app.mkdir(parents=True)
    bundle.fill(app)
    build = a.build or datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%d.%H%M")
    keys = sdk_keys(a.simulator)
    for name, program in PROGRAMS.items():
        folder = app if name == "Prism" else app / "PlugIns" / f"{name}.appex"
        shutil.copy2(programs / program, folder / name)
        (folder / name).chmod(0o755)
        d = bundle.plist(name, a.bundle_id, "iPhoneSimulator" if a.simulator else "iPhoneOS", keys, a.version, build)
        if name == "Prism":
            others = [i for t in a.team for i in (f"{a.bundle_id}.{t}", f"XTL-{t}.{a.bundle_id}")]
            bundle.task_ids(d, a.bundle_id, others)
        bundle.write_plist(d, folder / "Info.plist")
        strip(folder / name)
    inner = frameworks(app, a.simulator)
    say("signature")
    for f in inner:
        sign(f, None)
    for name in (*bundle.EXTENSIONS, "Prism"):
        ent = to / f"{name}.entitlements"
        ent.write_bytes(plistlib.dumps(bundle.ids(plistlib.loads((IOS / "Config" / f"{name}.entitlements").read_bytes()), a.bundle_id)))
        sign(app if name == "Prism" else app / "PlugIns" / f"{name}.appex", ent)
        ent.unlink()
    return app


def pack(app: Path, ipa: Path) -> None:
    """A zip as Apple's tools make it: programs keep their executable bit."""
    ipa.parent.mkdir(parents=True, exist_ok=True)
    part = ipa.with_name(ipa.name + ".part")
    root = app.parent.parent
    with zipfile.ZipFile(part, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
        for f in sorted(app.parent.rglob("*")):
            name = f.relative_to(root).as_posix()
            if f.is_symlink():
                fail(f"{name} is a link; an .ipa for sideloading can't hold one")
            if f.is_dir():
                i = zipfile.ZipInfo(name + "/", (2026, 1, 1, 0, 0, 0))
                i.external_attr = (stat.S_IFDIR | 0o755) << 16 | 0x10
                z.writestr(i, b"")
                continue
            i = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
            i.create_system = 3
            i.compress_type = zipfile.ZIP_DEFLATED
            i.external_attr = (stat.S_IFREG | (0o755 if is_macho(f) else 0o644)) << 16
            z.writestr(i, f.read_bytes())
    part.replace(ipa)


# ---- checks ------------------------------------------------------------------------------------


def is_macho(f: Path) -> bool:
    with f.open("rb") as h:
        return h.read(4) in (b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe")


def macho(f: Path) -> dict:
    """The parts of a Mach-O file that decide whether a phone takes it."""
    b = f.read_bytes()
    magic, cpu, _, kind, count, _, _, _ = struct.unpack_from("<8I", b)
    if magic != 0xFEEDFACF:
        fail(f"{f.name} isn't a program for one processor")
    out = {"cpu": cpu, "kind": kind, "libs": [], "rpaths": [], "min": None, "platform": None, "entitlements": None}
    at = 32
    for _ in range(count):
        cmd, size = struct.unpack_from("<2I", b, at)
        if cmd in (0xC, 0x80000018, 0x8000001F):  # LC_LOAD_DYLIB, weak, reexport
            o = struct.unpack_from("<I", b, at + 8)[0]
            out["libs"].append((b[at + o : at + size].split(b"\0")[0].decode(), cmd == 0x80000018))
        elif cmd == 0x8000001C:
            o = struct.unpack_from("<I", b, at + 8)[0]
            out["rpaths"].append(b[at + o : at + size].split(b"\0")[0].decode())
        elif cmd == 0x32:  # LC_BUILD_VERSION
            p, low = struct.unpack_from("<2I", b, at + 8)
            out["platform"], out["min"] = p, (low >> 16, low >> 8 & 255)
        elif cmd == 0x1D:  # LC_CODE_SIGNATURE
            off = struct.unpack_from("<I", b, at + 8)[0]
            m = re.search(rb"<\?xml.*?</plist>", b[off:], re.S)
            out["signed"] = True
            out["entitlements"] = plistlib.loads(m[0]) if m else None
        at += size
    return out


def check(app: Path, simulator: bool) -> None:
    """Everything known to stop an install or a feature on a phone."""
    bad = []
    main = plistlib.loads((app / "Info.plist").read_bytes())
    bid = main["CFBundleIdentifier"]
    parts = [app, *sorted((app / "PlugIns").iterdir())]
    for p in parts:
        d = plistlib.loads((p / "Info.plist").read_bytes())
        n = p.name
        if p != app and not d["CFBundleIdentifier"].startswith(bid + "."):
            bad.append(f"{n}: its ID doesn't start with the app's")
        for k in ("CFBundleVersion", "CFBundleShortVersionString"):
            if d[k] != main[k]:
                bad.append(f"{n}: {k} differs from the app's")
        if d.get("UIDeviceFamily") != [1, 2]:
            bad.append(f"{n}: not for both iPhone and iPad")
        m = macho(p / d["CFBundleExecutable"])
        if m["kind"] != 2:
            bad.append(f"{n}: not a program")
        groups = (m["entitlements"] or {}).get("com.apple.security.application-groups")
        if groups != [f"group.{bid}"]:
            bad.append(f"{n}: the signature has no App Group ({groups})")
        if not (p / "_CodeSignature/CodeResources").is_file():
            bad.append(f"{n}: resources aren't signed")
    for f in (f for f in app.rglob("*") if f.is_file() and is_macho(f)):
        m, n = macho(f), f.relative_to(app).as_posix()
        if m["cpu"] != 0x0100000C or m["platform"] != (7 if simulator else 2):
            bad.append(f"{n}: not for an arm64 {'simulator' if simulator else 'iPhone'}")
        if m["min"] and m["min"] > (17, 0):
            bad.append(f"{n}: needs iOS {m['min']}")
        if not m.get("signed"):
            bad.append(f"{n}: not signed")
        # The app for the simulator is a debug build that never leaves the computer.
        if not simulator and str(Path.home()).encode() + b"/" in f.read_bytes():
            bad.append(f"{n}: has folders of this computer inside")
        for lib, weak in m["libs"]:
            if lib.startswith("@rpath/"):
                inside = any((app / where / lib[7:]).is_file() for where in ("Frameworks",))
                system = lib.startswith("@rpath/libswift")
                if not inside and not weak and not system:
                    bad.append(f"{n}: {lib} isn't in the app")
            elif not lib.startswith(("/usr/lib/", "/System/Library/", "@executable_path", "@loader_path")):
                bad.append(f"{n}: {lib} is a path on the computer that built it")
            if lib.startswith("/System/Library/PrivateFrameworks/"):
                bad.append(f"{n}: uses the private {lib}")
    for icon in main["CFBundleIcons"]["CFBundlePrimaryIcon"]["CFBundleIconFiles"]:
        if not list(app.glob(icon + "*.png")):
            bad.append(f"the icon {icon} is missing")
    for font in main["UIAppFonts"]:
        if not (app / font).is_file():
            bad.append(f"{font} is missing")
    task = "BGTaskSchedulerPermittedIdentifiers"
    if not any(t.startswith(bid + ".") for t in main[task]):
        bad.append(f"{task} has other names than the app")
    for b in bad:
        print(f"error: {b}", file=sys.stderr)
    if bad:
        sys.exit(1)
    # Neither half is in the repo; without them the app builds and no video downloads.
    tools = ("Frameworks/PrismTools.framework", "Frameworks/Python.framework", "python/app.zip", "python/stdlib.zip", "python/cacert.pem")
    missing = [t for t in tools if not (app / t).exists()]
    if missing and os.environ.get("PRISM_WITHOUT_VIDEO_TOOLS"):
        print(f"note: without the video tools, only to look at the app: {missing}")
    elif missing:
        sys.exit(f"error: the video tools are missing (mobile/tools/ios/build.sh makes them): {missing}")


def main() -> None:
    sys.stdout.reconfigure(encoding="utf-8")
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--skip-core", action="store_true", help="use the core in mobile/ios/Core")
    p.add_argument("--debug", action="store_true", help="faster to build, slower to run")
    p.add_argument("--simulator", action="store_true", help="the app for Xcode's simulator (ios/.build/bundle/Payload/Prism.app), no .ipa")
    p.add_argument("--team", action="append", default=[], help="Apple team that will sign it (may repeat)")
    p.add_argument("--bundle-id", default=bundle.BUNDLE_ID)
    p.add_argument("--version")
    p.add_argument("--build")
    p.add_argument("--out", type=Path, default=MOBILE / "dist")
    p.add_argument("--distro", default=DISTRO, help="WSL distribution with Swift and the iOS SDK")
    p.add_argument("--core-distro", default="PrismBuild", help="WSL distribution with Rust")
    a = p.parse_args()
    for t in a.team:
        if not re.fullmatch(r"[A-Z0-9]{10}", t):
            fail(f"{t} isn't a team ID")
    if not re.fullmatch(r"[A-Za-z0-9.-]+", a.bundle_id):
        fail(f"{a.bundle_id} isn't a bundle ID")

    if os.name == "nt":
        rest = [x for t in a.team for x in ("--team", t)]
        for name in ("version", "build", "bundle_id"):
            if getattr(a, name):
                rest += [f"--{name.replace('_', '-')}", getattr(a, name)]
        rest += [f"--{n}" for n in ("debug", "simulator") if getattr(a, n)]
        on_windows(a, rest)
        return

    generate()
    if not a.skip_core:
        say("core")
        run("bash", MOBILE / "tools/core-ios.sh", "simulator" if a.simulator else "device", "bindings")
    kind = "simulator" if a.simulator else "device"
    if not (IOS / f"Core/lib/{kind}/libprism_mobile.a").is_file():
        fail(f"mobile/ios/Core has no core for a {kind}; run mobile/tools/core-ios.sh {kind} bindings")
    say("app")
    programs = swift_build(a.debug, a.simulator)
    say("bundle")
    app = make_app(programs, IOS / ".build/bundle", a)
    check(app, a.simulator)
    if a.simulator:
        say(str(app))
        return
    version = plistlib.loads((app / "Info.plist").read_bytes())
    ipa = a.out / f"Prism-{version['CFBundleShortVersionString']}.ipa"
    pack(app, ipa)
    say(f"{ipa} ({ipa.stat().st_size / 1e6:.1f} MB, build {version['CFBundleVersion']})")


if __name__ == "__main__":
    main()
