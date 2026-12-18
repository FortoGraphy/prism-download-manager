import { describe, expect, it } from "vitest";
import { isArchiveName, isExtractable } from "./archive";
import { fileType, mayOpen, NEVER_OPEN, neverOpens, normalizeType, opensByDefault } from "./openTypes";
import type { DownloadItem } from "./types";

declare const process: { getBuiltinModule(id: "node:fs"): { readFileSync(path: URL, encoding: "utf8"): string } };

describe("open when finished (#391)", () => {
  it("reads a file's type", () => {
    expect(fileType("Report.PDF")).toBe("pdf");
    expect(fileType("C:\\dl\\a.tar.gz")).toBe("gz");
    expect(fileType("README")).toBe("");
    expect(fileType(".bashrc")).toBe("");
    expect(fileType("setup.exe. ")).toBe("exe");
  });

  it("keeps types the way they're typed", () => {
    expect(normalizeType(" *.PDF ")).toBe("pdf");
    expect(normalizeType("..mp4")).toBe("mp4");
    expect(normalizeType("")).toBe("");
  });

  it("never opens programs, scripts or files without a type", () => {
    for (const t of ["exe", "msi", "bat", "cmd", "com", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "scr", "pif", "lnk", "reg", "hta", "cpl", "msc", "jar", "sh", "bash", "zsh", "command", "app", "dmg", "pkg", "deb", "rpm", "appimage", "apk", "run", "bin"]) {
      expect(NEVER_OPEN).toContain(t);
      expect(neverOpens(t)).toBe(true);
      expect(neverOpens(`.${t.toUpperCase()}`)).toBe(true);
    }
    expect(neverOpens("")).toBe(true);
    expect(neverOpens("pdf")).toBe(false);
    expect(mayOpen("setup.exe")).toBe(false);
    expect(mayOpen("photo.jpg")).toBe(true);
    expect(mayOpen("LICENSE")).toBe(false);
  });

  it("has the same list as the core, which checks it again", () => {
    const rust = process.getBuiltinModule("node:fs").readFileSync(new URL("../../../crates/prism-core/src/settings.rs", import.meta.url), "utf8");
    const block = rust.slice(rust.indexOf("pub const NEVER_OPEN"), rust.indexOf("];", rust.indexOf("pub const NEVER_OPEN")));
    const list = [...block.matchAll(/"([^"]+)"/g)].map((m) => m[1]);
    expect(list.length).toBeGreaterThan(50);
    expect([...NEVER_OPEN].sort()).toEqual(list.sort());
  });

  it("ticks the box when the setting covers the type", () => {
    const on = { openWhenFinished: true, openTypes: ["pdf", "MP4", "exe"] };
    expect(opensByDefault("a.pdf", on)).toBe(true);
    expect(opensByDefault("clip.mp4", on)).toBe(true);
    expect(opensByDefault("song.mp3", on)).toBe(false);
    // Listed by mistake, still never.
    expect(opensByDefault("setup.exe", on)).toBe(false);
    expect(opensByDefault("a.pdf", { ...on, openWhenFinished: false })).toBe(false);
    expect(opensByDefault("a.pdf", undefined)).toBe(false);
  });
});

describe("archives (#339)", () => {
  it("knows the names it extracts", () => {
    for (const n of ["a.zip", "a.7z", "a.rar", "a.part1.rar", "a.r00", "a.tar", "a.tar.gz", "a.TGZ", "a.tar.xz", "a.txz", "a.tar.bz2", "a.tbz2", "a.tar.zst", "a.7z.001", "a.zip.002"]) {
      expect(isArchiveName(n), n).toBe(true);
    }
    for (const n of ["a.gz", "a.mp4", "a.mkv.001", "zip", "a.rar.txt"]) expect(isArchiveName(n), n).toBe(false);
  });

  it("offers Extract only for a finished archive that isn't a video", () => {
    const item = { status: "completed", kind: "http", fileName: "a.zip" } as DownloadItem;
    expect(isExtractable(item)).toBe(true);
    expect(isExtractable({ ...item, status: "downloading" })).toBe(false);
    expect(isExtractable({ ...item, kind: "video" })).toBe(false);
    expect(isExtractable({ ...item, fileName: "a.pdf" })).toBe(false);
    expect(isExtractable(undefined)).toBe(false);
  });
});
