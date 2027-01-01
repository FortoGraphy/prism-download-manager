import { describe, expect, it } from "vitest";
import { directionLabel, pathName, selectedRoute, type NetInterface, type RouteStatus } from "./send";

const wifi: NetInterface = { name: "Wi-Fi", ip: "192.168.1.20", prefix: 24, kind: "wifi" };
const both: RouteStatus = { ethernet: "169.254.45.3", network: "192.168.1.30", incoming: true, incomingNetwork: null };

describe("Prism Send routes", () => {
  it("prefers a verified cable and respects explicit selections after a disconnect", () => {
    expect(selectedRoute(both)).toBe("ethernet");
    expect(selectedRoute(both, "network")).toBe("network");
    const unplugged = { ...both, ethernet: null, incoming: false };
    expect(selectedRoute(unplugged)).toBe("network");
    expect(unplugged[selectedRoute(unplugged, "ethernet")]).toBeNull();
  });

  it("distinguishes an inbound-only cable from an available destination", () => {
    const inbound = { ...both, ethernet: null };
    expect(selectedRoute(inbound)).toBe("network");
    expect(directionLabel(false, true)).toBe("Receive only");
    expect(directionLabel(true, false)).toBe("Send only");
    expect(directionLabel(true, true)).toBe("Send and receive");
  });

  it("labels the active endpoint conservatively", () => {
    expect(pathName("169.254.45.3", [wifi])).toBe("Ethernet");
    expect(pathName("192.168.1.30", [wifi])).toBe("Wi‑Fi");
    expect(pathName("192.168.2.30", [wifi])).toBe("Network");
    expect(pathName("192.168.1.30", [wifi, { ...wifi, kind: "wired" }])).toBe("Network");
  });
});
