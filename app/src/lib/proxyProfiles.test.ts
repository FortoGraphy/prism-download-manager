import { describe, expect, it } from "vitest";
import {
  activeProfileOf,
  applyProfilePatch,
  createProfile,
  deleteProfilePatch,
  duplicateProfile,
  profilesByMode,
  updateProfilePatch,
} from "./proxyProfiles";
import type { Settings } from "./types";

function baseProxy(overrides: Partial<Settings["proxy"]> = {}): Settings["proxy"] {
  return {
    mode: "system",
    address: "",
    username: "",
    password: "",
    bypass: [],
    onlyListed: false,
    onlyFor: [],
    torrents: false,
    profiles: [],
    activeProfile: "",
    ...overrides,
  };
}

describe("proxyProfiles", () => {
  it("creates blank and cloned profiles and activates them", () => {
    const empty = baseProxy();
    const { profile, patch } = createProfile(empty, { mode: "http", name: "Office" });
    expect(profile.mode).toBe("http");
    expect(profile.name).toBe("Office");
    expect(patch.activeProfile).toBe(profile.id);
    expect(patch.profiles).toHaveLength(1);
    expect(patch.mode).toBe("http");

    const manual = baseProxy({
      mode: "socks5",
      address: "127.0.0.1:10808",
      username: "alice",
      password: "pw",
      bypass: ["localhost"],
      onlyListed: true,
      onlyFor: ["example.com"],
      torrents: true,
    });
    const cloned = createProfile(manual, { fromCurrent: true, name: "V2Ray" });
    expect(cloned.profile.mode).toBe("socks5");
    expect(cloned.profile.address).toBe("127.0.0.1:10808");
    expect(cloned.profile.username).toBe("alice");
    expect(cloned.profile.password).toBe("pw");
    expect(cloned.profile.bypass).toEqual(["localhost"]);
    expect(cloned.profile.onlyListed).toBe(true);
    expect(cloned.profile.onlyFor).toEqual(["example.com"]);
    expect(cloned.profile.torrents).toBe(true);
  });

  it("duplicates a profile right after the source and activates the copy", () => {
    const p1 = {
      id: "a",
      name: "Work",
      mode: "http" as const,
      address: "10.0.0.1:3128",
      username: "",
      password: "",
      bypass: ["*.lan"],
      onlyListed: false,
      onlyFor: [],
      torrents: false,
    };
    const p2 = { ...p1, id: "b", name: "Home", mode: "socks5" as const, address: "127.0.0.1:1080" };
    const proxy = baseProxy({ mode: "http", profiles: [p1, p2], activeProfile: "a" });
    const patch = duplicateProfile(proxy, "a", "copy");
    expect(patch).not.toBeNull();
    expect(patch!.profiles).toHaveLength(3);
    expect(patch!.profiles![1].name).toBe("Work (copy)");
    expect(patch!.profiles![1].id).not.toBe("a");
    expect(patch!.activeProfile).toBe(patch!.profiles![1].id);
    expect(patch!.address).toBe("10.0.0.1:3128");
    expect(patch!.profiles![2].id).toBe("b");
  });

  it("mirrors active profile edits onto top-level proxy settings", () => {
    const p1 = {
      id: "p1",
      name: "Local",
      mode: "socks5" as const,
      address: "127.0.0.1:1080",
      username: "",
      password: "",
      bypass: [],
      onlyListed: false,
      onlyFor: [],
      torrents: true,
    };
    const proxy = baseProxy({ mode: "socks5", address: "127.0.0.1:1080", torrents: true, profiles: [p1], activeProfile: "p1" });
    const patch = updateProfilePatch(proxy, "p1", { mode: "http", address: "127.0.0.1:8080" });
    expect(patch!.mode).toBe("http");
    expect(patch!.address).toBe("127.0.0.1:8080");
    expect(patch!.torrents).toBe(false);
    expect(patch!.profiles![0].torrents).toBe(false);
  });

  it("filters by mode, resolves active profile, applies and deletes cleanly", () => {
    const p1 = {
      id: "h1",
      name: "HTTP 1",
      mode: "http" as const,
      address: "1.2.3.4:8080",
      username: "",
      password: "",
      bypass: [],
      torrents: false,
    };
    const p2 = {
      id: "s1",
      name: "SOCKS 1",
      mode: "socks5" as const,
      address: "127.0.0.1:9050",
      username: "",
      password: "",
      bypass: [],
      torrents: true,
    };
    const proxy = baseProxy({ mode: "socks5", profiles: [p1, p2], activeProfile: "s1" });
    expect(activeProfileOf(proxy)?.id).toBe("s1");
    expect(activeProfileOf({ ...proxy, mode: "system" })).toBeNull();
    expect(profilesByMode(proxy, "http").map((p) => p.id)).toEqual(["h1"]);
    expect(profilesByMode(proxy, "socks5").map((p) => p.id)).toEqual(["s1"]);

    const applied = applyProfilePatch(p1);
    expect(applied.mode).toBe("http");
    expect(applied.activeProfile).toBe("h1");
    expect(applied.torrents).toBe(false);

    const deleted = deleteProfilePatch(proxy, "s1");
    expect(deleted.profiles!.map((p) => p.id)).toEqual(["h1"]);
    expect(deleted.activeProfile).toBe("");
  });
});
