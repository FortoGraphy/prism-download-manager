//! The computer's own network addresses: where to announce, what to scan, and whether there is a
//! network at all.

use serde::Serialize;
use std::net::Ipv4Addr;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum LinkKind {
    Wifi,
    Wired,
    Vpn,
    Virtual,
    Other,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Interface {
    pub name: String,
    pub ip: Ipv4Addr,
    /// Prefix length (24 for 255.255.255.0).
    pub prefix: u8,
    pub kind: LinkKind,
}

impl Interface {
    /// Real networks first: Wi-Fi and cable, then VPNs, then virtual adapters.
    fn rank(&self) -> u8 {
        let private = is_private(self.ip) as u8;
        let kind = match self.kind {
            LinkKind::Wifi | LinkKind::Wired => 4,
            LinkKind::Other => 3,
            LinkKind::Vpn => 2,
            LinkKind::Virtual => 1,
        };
        kind * 2 + private
    }
}

fn is_private(ip: Ipv4Addr) -> bool {
    ip.is_private()
}

/// What a name says about an adapter (Windows' friendly names, Linux and macOS device names).
pub fn kind_of(name: &str) -> LinkKind {
    let n = name.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if has(&[
        "vethernet",
        "virtualbox",
        "vmware",
        "vmnet",
        "docker",
        "veth",
        "br-",
        "virbr",
        "wsl",
        "hyper-v",
        "lxc",
        "lxd",
        "podman",
        "utun",
        "awdl",
        "llw",
        "bridge",
    ]) {
        LinkKind::Virtual
    } else if has(&[
        "tailscale",
        "zerotier",
        "wireguard",
        "wg",
        "tun",
        "tap",
        "vpn",
        "openvpn",
        "nordlynx",
        "proton",
        "mullvad",
        "ppp",
    ]) {
        LinkKind::Vpn
    } else if has(&["wi-fi", "wifi", "wlan", "wireless", "wl", "airport"]) {
        LinkKind::Wifi
    } else if has(&["ethernet", "eth", "enp", "eno", "ens", "lan"])
        || n == "en0"
        || n.starts_with("en")
    {
        LinkKind::Wired
    } else {
        LinkKind::Other
    }
}

/// The computer's IPv4 addresses on real networks, best first. Loopback and self-assigned
/// (169.254.x.x, no network found) addresses are left out.
pub fn interfaces() -> Vec<Interface> {
    use network_interface::{Addr, NetworkInterface, NetworkInterfaceConfig};
    let mut out: Vec<Interface> = Vec::new();
    let Ok(list) = NetworkInterface::show() else {
        return out;
    };
    for nic in list {
        for addr in &nic.addr {
            let Addr::V4(v4) = addr else { continue };
            let ip = v4.ip;
            if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || ip.is_multicast() {
                continue;
            }
            let prefix = v4
                .netmask
                .map(|m| u32::from(m).count_ones() as u8)
                .unwrap_or(24);
            if out.iter().any(|i| i.ip == ip) {
                continue;
            }
            out.push(Interface {
                kind: kind_of(&nic.name),
                name: nic.name.clone(),
                ip,
                prefix,
            });
        }
    }
    out.sort_by(|a, b| b.rank().cmp(&a.rank()).then(a.name.cmp(&b.name)));
    out
}

/// The other addresses of the /24 (at most) around `ip`, for the fallback scan.
pub fn neighbours(ip: Ipv4Addr, prefix: u8) -> Vec<Ipv4Addr> {
    // Wider networks are scanned only in our own /24: 65 000 requests would be too many.
    let prefix = prefix.clamp(24, 30);
    let mask = u32::MAX << (32 - prefix as u32);
    let base = u32::from(ip) & mask;
    let size = 1u32 << (32 - prefix as u32);
    (1..size.saturating_sub(1))
        .map(|i| Ipv4Addr::from(base + i))
        .filter(|a| *a != ip)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_say_what_an_adapter_is() {
        assert_eq!(kind_of("Wi-Fi"), LinkKind::Wifi);
        assert_eq!(kind_of("wlp3s0"), LinkKind::Wifi);
        assert_eq!(kind_of("Ethernet 2"), LinkKind::Wired);
        assert_eq!(kind_of("enp0s31f6"), LinkKind::Wired);
        assert_eq!(kind_of("vEthernet (WSL)"), LinkKind::Virtual);
        assert_eq!(kind_of("docker0"), LinkKind::Virtual);
        assert_eq!(kind_of("Tailscale"), LinkKind::Vpn);
    }

    #[test]
    fn scans_only_the_own_slash_24() {
        let n = neighbours(Ipv4Addr::new(192, 168, 1, 23), 24);
        assert_eq!(n.len(), 253);
        assert!(!n.contains(&Ipv4Addr::new(192, 168, 1, 23)));
        assert!(n.contains(&Ipv4Addr::new(192, 168, 1, 1)));
        assert!(!n.contains(&Ipv4Addr::new(192, 168, 1, 255)));
        let wide = neighbours(Ipv4Addr::new(10, 1, 2, 3), 8);
        assert_eq!(wide.len(), 253);
        assert!(wide.iter().all(|a| a.octets()[..3] == [10, 1, 2]));
    }

    #[test]
    fn real_networks_come_first() {
        let mut v = [
            Interface {
                name: "vEthernet (WSL)".into(),
                ip: Ipv4Addr::new(172, 20, 0, 1),
                prefix: 20,
                kind: LinkKind::Virtual,
            },
            Interface {
                name: "Wi-Fi".into(),
                ip: Ipv4Addr::new(192, 168, 0, 5),
                prefix: 24,
                kind: LinkKind::Wifi,
            },
        ];
        v.sort_by_key(|i| std::cmp::Reverse(i.rank()));
        assert_eq!(v[0].name, "Wi-Fi");
    }
}
