import { describe, expect, it } from "vitest";
import { type Announcement, eligible, iconName, markSeen, nextAnnouncement, safeColor, safeUrl, textOf } from "./announcements";

const ctx = { version: "1.4.0", language: "cs", platform: "windows" as const, today: "2026-12-20", seen: [] as string[] };
const a = (more: Partial<Announcement> = {}): Announcement => ({ id: "x", title: "Hello", ...more });

describe("announcements", () => {
  it("read texts in the user's language, then English", () => {
    expect(textOf("plain", "cs")).toBe("plain");
    expect(textOf({ en: "Hi", cs: "Ahoj" }, "cs")).toBe("Ahoj");
    expect(textOf({ en: "Hi", pt: "Olá" }, "pt-BR")).toBe("Olá");
    expect(textOf({ en: "Hi", cs: "Ahoj" }, "ja")).toBe("Hi");
    expect(textOf({ de: "Hallo" }, "ja")).toBe("Hallo");
    expect(textOf(undefined, "cs")).toBe("");
  });

  it("show each one once, in its dates, versions, systems and languages", () => {
    expect(eligible(a(), ctx)).toBe(true);
    expect(eligible(a(), { ...ctx, seen: ["x"] })).toBe(false);
    expect(eligible(a({ title: "" }), ctx)).toBe(false);
    expect(eligible(a({ from: "2026-12-21" }), ctx)).toBe(false);
    expect(eligible(a({ from: "2026-12-20", until: "2026-12-20" }), ctx)).toBe(true);
    expect(eligible(a({ until: "2026-12-19" }), ctx)).toBe(false);
    expect(eligible(a({ minVersion: "1.4.1" }), ctx)).toBe(false);
    expect(eligible(a({ minVersion: "1.4.0", maxVersion: "1.4.9" }), ctx)).toBe(true);
    expect(eligible(a({ maxVersion: "1.3.9" }), ctx)).toBe(false);
    expect(eligible(a({ platforms: ["macos", "linux"] }), ctx)).toBe(false);
    expect(eligible(a({ platforms: ["windows"] }), ctx)).toBe(true);
    expect(eligible(a({ languages: ["en"] }), ctx)).toBe(false);
    expect(eligible(a({ languages: ["cs"] }), ctx)).toBe(true);
    expect(eligible(a({ languages: ["pt"] }), { ...ctx, language: "pt-BR" })).toBe(true);
  });

  it("take the first one for the user from a feed, and nothing from a broken one", () => {
    const feed = { announcements: [a({ id: "old" }), a({ id: "new" })] };
    expect(nextAnnouncement(feed, { ...ctx, seen: ["old"] })?.id).toBe("new");
    expect(nextAnnouncement(feed, ctx)?.id).toBe("old");
    expect(nextAnnouncement({ announcements: "nope" }, ctx)).toBeNull();
    expect(nextAnnouncement(null, ctx)).toBeNull();
    expect(nextAnnouncement({ announcements: [null, 3, { title: "no id" }] }, ctx)).toBeNull();
  });

  it("open only https addresses and use only real colours and icons", () => {
    expect(safeUrl("https://discord.gg/abc")).toBe("https://discord.gg/abc");
    expect(safeUrl("http://example.com")).toBeNull();
    expect(safeUrl("javascript:alert(1)")).toBeNull();
    expect(safeUrl("file:///C:/x")).toBeNull();
    expect(safeUrl(42)).toBeNull();
    expect(safeColor("#5865F2")).toBe("#5865F2");
    expect(safeColor("red; background: url(x)")).toBeNull();
    expect(iconName("message")).toBe("message");
    expect(iconName("💬")).toBeNull();
  });

  it("keep the newest 200 seen ids", () => {
    const many = Array.from({ length: 250 }, (_, i) => `a${i}`);
    const out = markSeen(many, "new");
    expect(out).toHaveLength(200);
    expect(out.at(-1)).toBe("new");
    expect(markSeen(["x", "y"], "x")).toEqual(["y", "x"]);
  });
});
