import type { ProxyProfile, Settings } from "./types";

type ProxySettings = Settings["proxy"];
type ProxyProtocol = "http" | "socks5";

function makeProfileId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `proxy-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
}

/** The active saved profile, if the current mode is HTTP(S) or SOCKS5 and the ID matches. */
export function activeProfileOf(proxy: ProxySettings): ProxyProfile | null {
  if (proxy.mode !== "http" && proxy.mode !== "socks5") return null;
  const id = proxy.activeProfile;
  if (!id) return null;
  return (proxy.profiles ?? []).find((p) => p.id === id) ?? null;
}

/** Saved profiles matching a protocol (`http` or `socks5`). */
export function profilesByMode(proxy: ProxySettings, mode: ProxyProtocol): ProxyProfile[] {
  return (proxy.profiles ?? []).filter((p) => p.mode === mode);
}

/** Settings patch that activates a saved profile by copying all of its fields to top-level proxy. */
export function applyProfilePatch(profile: ProxyProfile): Partial<ProxySettings> {
  return {
    mode: profile.mode,
    address: profile.address,
    username: profile.username,
    password: profile.password,
    bypass: [...profile.bypass],
    onlyListed: !!profile.onlyListed,
    onlyFor: [...(profile.onlyFor ?? [])],
    torrents: profile.mode === "socks5" ? !!profile.torrents : false,
    activeProfile: profile.id,
  };
}

/** Create a new blank profile (or clone the current manual proxy settings) and activate it. */
export function createProfile(
  proxy: ProxySettings,
  opts: { mode?: ProxyProtocol; name?: string; fromCurrent?: boolean } = {},
): { profile: ProxyProfile; patch: Partial<ProxySettings> } {
  const mode: ProxyProtocol =
    opts.fromCurrent && (proxy.mode === "http" || proxy.mode === "socks5")
      ? proxy.mode
      : (opts.mode ?? "socks5");
  const profile: ProxyProfile = opts.fromCurrent
    ? {
        id: makeProfileId(),
        name: opts.name ?? "",
        mode,
        address: proxy.address,
        username: proxy.username,
        password: proxy.password,
        bypass: [...proxy.bypass],
        onlyListed: !!proxy.onlyListed,
        onlyFor: [...(proxy.onlyFor ?? [])],
        torrents: mode === "socks5" ? !!proxy.torrents : false,
      }
    : {
        id: makeProfileId(),
        name: opts.name ?? "",
        mode,
        address: "",
        username: "",
        password: "",
        bypass: [],
        onlyListed: false,
        onlyFor: [],
        torrents: false,
      };
  const profiles = [...(proxy.profiles ?? []), profile];
  return {
    profile,
    patch: {
      ...applyProfilePatch(profile),
      profiles,
    },
  };
}

/** Duplicate an existing profile right after it and activate the clone. */
export function duplicateProfile(proxy: ProxySettings, id: string, copyWord: string): Partial<ProxySettings> | null {
  const list = proxy.profiles ?? [];
  const idx = list.findIndex((p) => p.id === id);
  if (idx === -1) return null;
  const src = list[idx];
  const baseName = src.name.trim() || (src.mode === "http" ? "HTTP(S)" : "SOCKS5");
  const clone: ProxyProfile = {
    ...src,
    id: makeProfileId(),
    name: `${baseName} (${copyWord})`,
    bypass: [...src.bypass],
    onlyFor: [...(src.onlyFor ?? [])],
  };
  const profiles = [...list.slice(0, idx + 1), clone, ...list.slice(idx + 1)];
  return {
    ...applyProfilePatch(clone),
    profiles,
  };
}

/** Update a profile in place; mirror connection fields to top-level proxy when it is active. */
export function updateProfilePatch(
  proxy: ProxySettings,
  id: string,
  changes: Partial<Omit<ProxyProfile, "id">>,
): Partial<ProxySettings> | null {
  const list = proxy.profiles ?? [];
  const idx = list.findIndex((p) => p.id === id);
  if (idx === -1) return null;
  const updated: ProxyProfile = { ...list[idx], ...changes };
  if (updated.mode === "http") updated.torrents = false;
  const profiles = list.map((p, i) => (i === idx ? updated : p));
  const isActive = proxy.activeProfile === id && (proxy.mode === "http" || proxy.mode === "socks5");
  if (!isActive) {
    return { profiles };
  }
  return {
    ...applyProfilePatch(updated),
    profiles,
  };
}

/** Delete a profile; clear `activeProfile` if the deleted profile was active. */
export function deleteProfilePatch(proxy: ProxySettings, id: string): Partial<ProxySettings> {
  const profiles = (proxy.profiles ?? []).filter((p) => p.id !== id);
  const patch: Partial<ProxySettings> = { profiles };
  if (proxy.activeProfile === id) {
    patch.activeProfile = "";
  }
  return patch;
}
