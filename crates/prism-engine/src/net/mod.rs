//! Multiple internet connections.
//!
//! A download normally leaves through whatever route the operating system picks. When the user
//! selects several networks, the engine spreads its connections over them instead: every worker
//! gets its own loopback SOCKS5 bridge, and the bridge dials the server through the chosen
//! interface ([`bridge`]). Each bridge counts the bytes that crossed its network, which is what
//! the progress snapshot reports per network.
//!
//! The socket-level binding is the part that has to be platform-specific: `SO_BINDTODEVICE` on
//! Linux, `IP_BOUND_IF` on macOS, `IP_UNICAST_IF` on Windows ([`bind`]). A local address of the
//! interface is bound too, which is enough on macOS and a useful fallback elsewhere.

mod bind;
mod bridge;
mod platform;
mod pool;

use std::net::IpAddr;

use serde::{Deserialize, Serialize};

pub(crate) use pool::NetworkPool;
#[cfg(test)]
pub(crate) use pool::set_test_interfaces;

/// What kind of connection an interface is, as far as the UI cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkKind {
    /// Wi-Fi.
    Wifi,
    /// Wired Ethernet.
    Ethernet,
    /// A USB adapter, such as a tethered phone.
    Usb,
    /// A virtual bridge or tunnel (VPN, hypervisor, container).
    Bridge,
    /// Anything else the OS reports.
    #[default]
    Other,
}

/// One address of an interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkAddress {
    /// The address.
    pub address: IpAddr,
    /// Prefix length, when the OS reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<u8>,
}

/// An active network interface that downloads can be bound to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkInterface {
    /// Stable identifier (the OS device name or adapter name).
    pub id: String,
    /// Name the OS uses for the interface, as the socket binding expects it.
    pub name: String,
    /// Human-readable name ("Wi-Fi", "Ethernet 2", "en0").
    pub display_name: String,
    /// What kind of connection it is.
    pub kind: NetworkKind,
    /// Interface index (`IP_BOUND_IF`, `IP_UNICAST_IF`); 0 when the platform has no index.
    pub index: u32,
    /// Every usable address on the interface.
    pub addresses: Vec<NetworkAddress>,
}

impl NetworkInterface {
    /// The first address of the given family, if any.
    pub(crate) fn address_for(&self, ipv4: bool) -> Option<IpAddr> {
        self.addresses
            .iter()
            .map(|a| a.address)
            .find(|ip| ip.is_ipv4() == ipv4)
    }
}

/// Per-network progress, reported with the download's snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkView {
    /// The interface's id.
    pub id: String,
    /// Its display name.
    pub name: String,
    /// What kind of connection it is.
    pub kind: NetworkKind,
    /// Bytes it has delivered in this run.
    pub downloaded: u64,
    /// Smoothed speed in bytes/s.
    pub speed: u64,
}

/// Lists the active, non-loopback interfaces that have a usable address.
pub fn list_interfaces() -> std::io::Result<Vec<NetworkInterface>> {
    platform::list()
}

/// Whether an address is worth showing: not loopback, link-local or unspecified.
fn usable_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => !v4.is_loopback() && !v4.is_link_local() && !v4.is_unspecified(),
        IpAddr::V6(v6) => !v6.is_loopback() && !v6.is_unicast_link_local() && !v6.is_unspecified(),
    }
}

/// How an interface name is classified when the OS has no better description.
pub(crate) fn classify_name(name: &str) -> NetworkKind {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("wl")
        || lower.contains("wi-fi")
        || lower.contains("wifi")
        || lower.contains("wireless")
        || lower.contains("802.11")
    {
        NetworkKind::Wifi
    } else if lower.starts_with("usb")
        || lower.starts_with("enx")
        || has_usb_port(&lower)
        || lower.contains("usb")
        || lower.contains("ndis")
        || lower.contains("tether")
        || lower.contains("internet sharing")
    {
        NetworkKind::Usb
    } else if lower.starts_with("br")
        || lower.starts_with("bridge")
        || lower.starts_with("virbr")
        || lower.starts_with("utun")
        || lower.starts_with("tun")
        || lower.starts_with("tap")
    {
        NetworkKind::Bridge
    } else if lower.starts_with("en") || lower.starts_with("eth") || lower.contains("ethernet") {
        NetworkKind::Ethernet
    } else {
        NetworkKind::Other
    }
}

/// Linux names a tethered phone after the USB port it is plugged into (`enp0s20f0u1`).
fn has_usb_port(name: &str) -> bool {
    name.starts_with("en")
        && name
            .as_bytes()
            .windows(2)
            .any(|w| w[0] == b'u' && w[1].is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_classify() {
        assert_eq!(classify_name("wlp2s0"), NetworkKind::Wifi);
        assert_eq!(classify_name("enp0s20f0u1"), NetworkKind::Usb);
        assert_eq!(classify_name("enx3a5b0c1d2e4f"), NetworkKind::Usb);
        assert_eq!(classify_name("eth0"), NetworkKind::Ethernet);
        assert_eq!(classify_name("en0"), NetworkKind::Ethernet);
        assert_eq!(classify_name("bridge0"), NetworkKind::Bridge);
        assert_eq!(classify_name("utun3"), NetworkKind::Bridge);
        assert_eq!(
            classify_name("Remote NDIS based Internet Sharing Device"),
            NetworkKind::Usb
        );
        assert_eq!(
            classify_name("Intel(R) Ethernet Connection I219-V"),
            NetworkKind::Ethernet
        );
        assert_eq!(
            classify_name("Intel(R) Wi-Fi 6 AX201 160MHz"),
            NetworkKind::Wifi
        );
    }

    #[test]
    fn only_routable_addresses_are_usable() {
        assert!(usable_address("192.168.1.10".parse().unwrap()));
        assert!(!usable_address("127.0.0.1".parse().unwrap()));
        assert!(!usable_address("169.254.10.1".parse().unwrap()));
        assert!(!usable_address("::1".parse().unwrap()));
        assert!(!usable_address("fe80::1".parse().unwrap()));
        assert!(usable_address("2a00:1450::1".parse().unwrap()));
    }
}
