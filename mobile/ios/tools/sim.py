"""Builds the app for the isim simulator (in WSL) and runs it there.

    python mobile/ios/tools/sim.py build
    python mobile/ios/tools/sim.py run --device iphone16pro --os 26 --script "wait 4; shot a; quit"
    python mobile/ios/tools/sim.py build run ... --keep
    python mobile/ios/tools/sim.py test                      Tests/PrismTests
    python mobile/ios/tools/sim.py walk --only test6Links    the walk of Apple's simulator (Walk/Walk.swift), after build

`shot a` in a script lands as a.png in --shots. The simulator has its own data (~/work/isim-<name>);
nothing else on the computer is touched. Several at once: PRISM_IOS_WORK=<name>, see mobile/tools/ipa.py. isim isn't Apple's: what works here can still behave
differently on a phone.
"""

from __future__ import annotations

import argparse
import os
import plistlib
import re
import shlex
import shutil
import signal
import subprocess
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve()
IOS = HERE.parent.parent
MOBILE = IOS.parent
sys.path.insert(0, str(HERE.parent))
import bundle  # noqa: E402

OUT = IOS / ".build/isim"
SDK = Path.home() / ".local/lib/isim"
WORK = os.environ.get("PRISM_IOS_WORK", "PrismMobile")
DATA = Path.home() / f"work/isim-{WORK}"
CLANG = os.environ.get("CLANG", "/usr/lib/llvm-21/bin/clang")


def fail(text: str):
    sys.exit(f"error: {text}")


def isim(*args, **kw) -> subprocess.CompletedProcess:
    run = Path(f"/tmp/isim-{WORK}-run")
    run.mkdir(mode=0o700, exist_ok=True)
    env = {
        **os.environ, "ISIM_DATA": str(DATA), "ISIM_HEADLESS": "1", "ISIM_SHOT_SCALE": "2", "ISIM_NO_DESKTOP": "1",
        "SDL_AUDIO_DRIVER": "dummy", "XDG_RUNTIME_DIR": str(run), "CLANG": CLANG,
    }
    return subprocess.run(["isim", *map(str, args)], env=env, **kw)


def swift(module: str, *flags: str, sources: Path | None = None) -> None:
    files = sorted((sources or IOS / "Sources" / module).rglob("*.swift"))
    if not files:
        fail(f"no sources of {module}")
    r = isim(
        "swiftc", "-parse-as-library", "-wmo", "-Onone", "-gnone", "-I", OUT, "-I", IOS / "Core/FFI/include",
        "-I", IOS / "Sources/PrismTools/include", "-swift-version", "5", "-D", "ISIM", *flags, "-module-name", module,
        "-emit-module", "-emit-module-path", OUT / f"{module}.swiftmodule", "-c", *files, "-o", OUT / f"{module}.o",
        capture_output=True, text=True,
    )
    errors = [l for l in (r.stdout + r.stderr).splitlines() if re.search(r"\berror:", l) and not l.startswith(" ")]
    if r.returncode or errors:
        seen = list(dict.fromkeys(errors)) or (r.stdout + r.stderr).splitlines()[-40:]
        print("\n".join(l.replace(str(IOS) + "/", "") for l in seen[:80]))
        fail(f"{module} doesn't compile ({len(seen)} errors)")


def link(to: Path, *args) -> None:
    r = isim("cc", *args, "-o", to, capture_output=True, text=True)
    if r.returncode or not to.is_file():
        fail(f"linking {to.name}:\n{(r.stdout + r.stderr)[-4000:]}")


def apple(source: Path, std: str) -> None:
    """Compiles C with Apple's headers; isim's own have gaps in the same places as its library."""
    sdks = sorted(Path.home().glob(".swiftpm/swift-sdks/darwin.artifactbundle/Developer/Platforms/iPhoneSimulator.platform/Developer/SDKs/iPhoneSimulator*.sdk"))
    if not sdks:
        fail("no Swift SDK with the iPhone simulator")
    out = OUT / f"{source.stem}.o"
    r = subprocess.run(
        [CLANG, "-target", "x86_64-apple-ios17.0-simulator", "-isysroot", sdks[-1], f"-std={std}", "-O1", "-w", "-c", source, "-o", out],
        capture_output=True, text=True,
    )
    if r.returncode:
        fail(f"{source.name}:\n{r.stderr[-4000:]}")


def compile_all(*flags: str) -> Path:
    """Every module; returns the core. `flags`: for our own code."""
    OUT.mkdir(parents=True, exist_ok=True)
    core = IOS / "Core/lib/isim/libprism_mobile.a"
    if not core.is_file():
        fail("no core for isim; run mobile/tools/core-ios.sh isim bindings")
    for c, name in ((IOS / "Sources/PrismTools/tools.c", "tools"), (IOS / "Core/FFI/ffi.c", "ffi")):
        link_flags = ["-c", c, "-I", IOS / "Core/FFI/include", "-I", c.parent / "include"]
        link(OUT / f"{name}.o", *link_flags)
    # What isim itself lacks.
    for f, std in (("libc.c", "c17"), ("wstring.cpp", "c++20")):
        apple(HERE.parent / "isim" / f, std)
    with ThreadPoolExecutor() as pool:
        first = [pool.submit(swift, "PrismShared", *flags), pool.submit(swift, "PrismCore", sources=IOS / "Core/Swift")]
        for f in first:
            f.result()
        rest = [pool.submit(swift, "Prism", "-default-isolation", "MainActor", *flags), *(pool.submit(swift, e) for e in bundle.EXTENSIONS)]
        for f in rest:
            f.result()
    return core


def linked(core: Path) -> list:
    """What the app is linked from, apart from its own code."""
    return [
        *(OUT / f"{o}.o" for o in ("PrismShared", "PrismCore", "ffi", "tools", "libc", "wstring")), core, "-Wl,-dead_strip",
        "-lc++", "-framework", "Foundation", "-framework", "Security", "-framework", "SystemConfiguration",
    ]


def test(a: argparse.Namespace) -> None:
    """The tests in one bundle with the app's code, run by isim's xctest. The app itself doesn't start."""
    # isim's xctest reads an error after every async test. One that can't throw leaves nothing there: a crash now and then.
    if quiet := [m for f in (IOS / "Tests/PrismTests").glob("*.swift") for m in re.findall(r"func (test\w+)\(\) async \{", f.read_text("utf-8"))]:
        fail(f"these tests need `async throws`: {', '.join(quiet)}")
    core = compile_all("-enable-testing", "-D", "DEBUG")
    swift("PrismTests", "-default-isolation", "MainActor", sources=IOS / "Tests/PrismTests")
    apple(HERE.parent / "isim/tests.c", "c17")
    box = OUT / "PrismTests.xctest"
    shutil.rmtree(box, ignore_errors=True)
    box.mkdir()
    link(box / "PrismTests", OUT / "PrismTests.o", OUT / "tests.o", OUT / "Prism.o", *linked(core), "-framework", "XCTest", "-bundle", "-Wl,-no_exported_symbols")
    bundle.fill(box)
    info = {"CFBundleExecutable": "PrismTests", "CFBundleIdentifier": "app.prism.tests", "CFBundlePackageType": "BNDL", "CFBundleName": "PrismTests"}
    bundle.write_plist(info, box / "Info.plist", text=True)
    versions = sorted(d for d in SDK.iterdir() if (d / "sdk/usr/bin/xctest").is_file())
    if not versions:
        fail("isim has no xctest")
    root = versions[-1]
    env = {**os.environ, "ISIM_HEADLESS": "1", "ISIM_DATA": str(DATA) + "-tests", "ISIM_DEVICE": a.device, "PRISM_RESOURCES": str(box)}
    r = subprocess.run([root / "bin/isim-runtime", "--root", root / "sdk", root / "sdk/usr/bin/xctest", box], env=env, timeout=a.timeout, capture_output=True, text=True)
    out = (r.stdout + r.stderr).splitlines()
    print("\n".join(l for l in out if re.search(r"error:|failed|Executed|crash|SUCCEEDED|fatal", l, re.I)) or "\n".join(out[-a.log :]))
    if r.returncode:
        fail(f"the tests ended with {r.returncode}")


# What of the walk can go in isim: it has no Safari and its web pages and video tools are not Apple's.
WALKS = ("test1File", "test4Places", "test6Links", "test7Looks")


def walk(a: argparse.Namespace) -> None:
    """The same walk as on a Mac, over the app that `build` has made. Pictures and what is wrong in --shots."""
    app = OUT / "Prism.app"
    if not app.is_dir():
        fail("build it first")
    r = isim("swiftc", "-parse-as-library", "-wmo", "-Onone", "-gnone", "-swift-version", "5", "-D", "ISIM", "-module-name", "Walk",
             "-c", IOS / "Walk/Walk.swift", "-o", OUT / "Walk.o", capture_output=True, text=True)
    if r.returncode:
        fail("the walk doesn't compile:\n" + "\n".join(l for l in (r.stdout + r.stderr).splitlines() if "error:" in l))
    box = OUT / "Walk.xctest"
    shutil.rmtree(box, ignore_errors=True)
    box.mkdir()
    link(box / "Walk", OUT / "Walk.o", "-bundle", "-framework", "XCTest", "-framework", "Foundation")
    bundle.write_plist({"CFBundleExecutable": "Walk", "CFBundleIdentifier": "app.prism.walk", "CFBundlePackageType": "BNDL", "CFBundleName": "Walk"}, box / "Info.plist", text=True)
    data = Path(str(DATA) + "-walk")
    if not a.keep:
        shutil.rmtree(data, ignore_errors=True)
    a.shots.mkdir(parents=True, exist_ok=True)
    asked = OUT / "walk.link"
    asked.unlink(missing_ok=True)
    root = max(d for d in SDK.iterdir() if (d / "sdk/usr/bin/xctest").is_file())
    env = {
        **os.environ, "ISIM_HEADLESS": "1", "ISIM_SHOT_SCALE": "2", "ISIM_NO_DESKTOP": "1", "SDL_AUDIO_DRIVER": "dummy", "ISIM_DATA": str(data),
        "ISIM_DEVICE": a.device, "ISIM_OS_VERSION": a.os, "ISIM_LANGUAGES": "cs", "ISIM_LOCALE": "cs_CZ", "ISIM_XCUI_TARGET_APP": str(app), "ISIM_XCUI_APPS": str(app),
        "ISIM_XCTEST_ONLY": ",".join(f"Walk/Walk/{t}" for t in a.only or WALKS), "SHOTS": str(a.shots), "ISIM_LINK": str(asked),
    }
    old = set(Path("/tmp").glob("isim-xcui-*"))
    p = subprocess.Popen([root / "bin/isim-runtime", "--root", root / "sdk", root / "sdk/usr/bin/xctest", box], env=env, stdin=subprocess.DEVNULL,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace", start_new_session=True)

    def links() -> None:
        """The walk asks for a step of isim's script; the way into the running app is the pipe isim drives it by."""
        while p.poll() is None:
            if asked.is_file():
                step = asked.read_text("utf-8")
                asked.unlink()
                for pipe in (f for d in set(Path("/tmp").glob("isim-xcui-*")) - old for f in d.iterdir() if f.is_fifo()):
                    pipe.write_text(f"{step}\n", "utf-8")
            time.sleep(0.1)

    threading.Thread(target=links, daemon=True).start()

    def stop() -> None:
        # The app as well: it would go on alone and hold the pipe that is read here.
        print(f"error: the walk took longer than {a.timeout} s", flush=True)
        os.killpg(p.pid, signal.SIGTERM)

    late = threading.Timer(a.timeout, stop)
    late.start()
    for line in p.stdout:
        if re.search(r"^WALK|Test Case|error:|Executed", line):
            print(line.rstrip(), flush=True)
    late.cancel()
    if p.wait():
        fail(f"the walk ended with {p.returncode}")


def build(gallery: bool) -> Path:
    core = compile_all(*(["-D", "PRISM_GALLERY"] if gallery else []))
    app = OUT / "Prism.app"
    shutil.rmtree(app, ignore_errors=True)
    app.mkdir()
    bundle.fill(app)
    parts = [("Prism", app), *((e, app / "PlugIns" / f"{e}.appex") for e in bundle.EXTENSIONS)]
    for name, folder in parts:
        ent = IOS / "Config" / f"{name}.entitlements"
        flags = [OUT / f"{name}.o", f"-Wl,-sectcreate,__TEXT,__entitlements,{ent}"]
        flags += linked(core) if name == "Prism" else [OUT / "PrismShared.o", "-Wl,-e,_NSExtensionMain", "-framework", "Foundation"]
        link(folder / name, *flags)
        bundle.write_plist(bundle.plist(name, bundle.BUNDLE_ID, "iPhoneSimulator", {"DTPlatformName": "iphonesimulator"}), folder / "Info.plist", text=True)
        # Where isim looks for the App Groups.
        shutil.copy2(ent, folder / "archived-expanded-entitlements.xcent")
    print(f"built {app}")
    return app


def run(a: argparse.Namespace) -> None:
    app = OUT / "Prism.app"
    if not app.is_dir():
        fail("build it first")
    if not a.keep:
        shutil.rmtree(DATA, ignore_errors=True)
    a.shots.mkdir(parents=True, exist_ok=True)
    script = re.sub(r"\bshot ([\w.-]+)", lambda m: f"shot {a.shots}/{m[1]}.png", a.script)
    args = ["run", app, "--device", a.device, "--os", a.os, "--headless", "--script", script, *shlex.split(a.isim)]
    try:
        r = isim(*args, timeout=a.timeout, capture_output=True, text=True)
        out = r.stdout + r.stderr
    except subprocess.TimeoutExpired as e:
        out = "".join(x.decode(errors="replace") if isinstance(x, bytes) else x or "" for x in (e.stdout, e.stderr)) + "\n(stopped: too long)"
    print("\n".join(out.splitlines()[-a.log :]))


def main() -> None:
    sys.stdout.reconfigure(encoding="utf-8")
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("what", nargs="+", choices=["build", "run", "test", "walk"])
    p.add_argument("--gallery", action="store_true", help="every component on one screen instead of the app")
    p.add_argument("--device", default="iphone16pro")
    p.add_argument("--os", default="26")
    p.add_argument("--script", default="wait 5; shot start; quit")
    p.add_argument("--shots", type=Path, default=MOBILE / "dist/shots")
    p.add_argument("--only", action="append", default=[], help="one test of the walk, may repeat")
    p.add_argument("--keep", action="store_true", help="keep the data of the last run")
    p.add_argument("--isim", default="", help="more arguments for isim run")
    p.add_argument("--timeout", type=int, default=180)
    p.add_argument("--log", type=int, default=40, help="lines of the log to show")
    p.add_argument("--distro", default=os.environ.get("PRISM_IOS_DISTRO", "PrismBuild"))
    a = p.parse_args()
    if os.name != "nt":
        if "test" in a.what:
            test(a)
        if "build" in a.what:
            build(a.gallery)
        if "run" in a.what:
            run(a)
        if "walk" in a.what:
            walk(a)
        return
    sys.path.insert(0, str(MOBILE / "tools"))
    import ipa

    ipa.generate()
    repo = ipa.wsl_path(ipa.REPO)
    a.shots.mkdir(parents=True, exist_ok=True)
    rest = list(sys.argv[1:])
    if "--shots" in rest:
        i = rest.index("--shots")
        del rest[i : i + 2]
    args = " ".join(shlex.quote(r) for r in [*rest, "--shots", ipa.wsl_path(a.shots)])
    ipa.wsl(a.distro, ipa.stage(repo, "Core/lib/device", "Core/lib/simulator") + f"""
python3 "$work/ios/tools/sim.py" {args}""")


if __name__ == "__main__":
    main()
