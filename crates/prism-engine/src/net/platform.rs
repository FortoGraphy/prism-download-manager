//! Platform interface discovery.

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
    use std::ptr;

    use windows_sys::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
        GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    use windows_sys::Win32::Networking::WinSock::{
        AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6,
    };

    use crate::net::{
        NetworkAddress, NetworkInterface, NetworkKind, classify_name, usable_address,
    };

    /// `IF_TYPE_ETHERNET_CSMACD` (`ipifcons.h`).
    const IF_TYPE_ETHERNET_CSMACD: u32 = 6;
    /// `IF_TYPE_SOFTWARE_LOOPBACK`.
    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
    /// `IF_TYPE_IEEE80211`.
    const IF_TYPE_IEEE80211: u32 = 71;
    /// `IF_TYPE_TUNNEL`.
    const IF_TYPE_TUNNEL: u32 = 131;
    /// `IF_TYPE_WWANPP` / `IF_TYPE_WWANPP2` (mobile broadband).
    const IF_TYPE_WWANPP: u32 = 243;
    const IF_TYPE_WWANPP2: u32 = 244;

    unsafe fn wide(ptr: *const u16) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        while unsafe { *ptr.add(len) } != 0 {
            len += 1;
        }
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(ptr, len) })
    }

    unsafe fn addresses(
        first: *mut windows_sys::Win32::NetworkManagement::IpHelper::IP_ADAPTER_UNICAST_ADDRESS_LH,
    ) -> Vec<NetworkAddress> {
        let mut out = Vec::new();
        let mut cur = first;
        while !cur.is_null() {
            let u = unsafe { &*cur };
            cur = u.Next;
            let sa = u.Address.lpSockaddr;
            if sa.is_null() {
                continue;
            }
            let family = unsafe { (*sa).sa_family };
            let (ip, prefix) = if family == AF_INET {
                let sin = unsafe { &*(sa as *const SOCKADDR_IN) };
                // `S_addr` holds the address in network byte order.
                let ip = IpAddr::V4(Ipv4Addr::from(u32::from_be(unsafe {
                    sin.sin_addr.S_un.S_addr
                })));
                (ip, Some(u.OnLinkPrefixLength))
            } else if family == AF_INET6 {
                let sin6 = unsafe { &*(sa as *const SOCKADDR_IN6) };
                let octets = unsafe { sin6.sin6_addr.u.Byte };
                (
                    IpAddr::V6(Ipv6Addr::from(octets)),
                    Some(u.OnLinkPrefixLength),
                )
            } else {
                continue;
            };
            if usable_address(ip) {
                out.push(NetworkAddress {
                    address: ip,
                    prefix,
                });
            }
        }
        out
    }

    pub(crate) fn list() -> std::io::Result<Vec<NetworkInterface>> {
        let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        let mut size: u32 = 16 * 1024;
        // `Vec<u64>` keeps the buffer 8-byte aligned, as the adapter structures require.
        let mut buf: Vec<u64> = vec![0; (size as usize).div_ceil(8)];
        loop {
            let rc = unsafe {
                GetAdaptersAddresses(
                    AF_UNSPEC as u32,
                    flags,
                    ptr::null::<c_void>(),
                    buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>(),
                    &mut size,
                )
            };
            if rc == ERROR_BUFFER_OVERFLOW {
                buf.resize((size as usize).div_ceil(8), 0);
                continue;
            }
            if rc != 0 {
                return Err(std::io::Error::from_raw_os_error(rc as i32));
            }
            break;
        }

        let mut out = Vec::new();
        let mut cur = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        while !cur.is_null() {
            let a = unsafe { &*cur };
            cur = a.Next;
            if a.OperStatus != IfOperStatusUp || a.IfType == IF_TYPE_SOFTWARE_LOOPBACK {
                continue;
            }
            let addresses = unsafe { addresses(a.FirstUnicastAddress) };
            if addresses.is_empty() {
                continue;
            }
            let name = unsafe { wide(a.FriendlyName) };
            if name.is_empty() {
                continue;
            }
            let description = unsafe { wide(a.Description) };
            let kind = if a.IfType == IF_TYPE_IEEE80211 {
                NetworkKind::Wifi
            } else if a.IfType == IF_TYPE_WWANPP || a.IfType == IF_TYPE_WWANPP2 {
                NetworkKind::Usb
            } else if a.IfType == IF_TYPE_TUNNEL {
                NetworkKind::Bridge
            } else if a.IfType == IF_TYPE_ETHERNET_CSMACD {
                classify_name(&description)
            } else {
                classify_name(&name)
            };
            out.push(NetworkInterface {
                id: name.clone(),
                name: name.clone(),
                display_name: name,
                kind,
                index: unsafe { a.Anonymous1.Anonymous.IfIndex },
                addresses,
            });
        }
        out.sort_by(|a, b| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
        });
        out.dedup_by(|a, b| a.id == b.id);
        Ok(out)
    }
}

#[cfg(unix)]
mod imp {
    use std::ffi::{CStr, CString};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use crate::net::{NetworkAddress, NetworkInterface, classify_name, usable_address};

    fn prefix_from_mask(mask: IpAddr) -> Option<u8> {
        match mask {
            IpAddr::V4(m) => Some(u32::from(m).count_ones() as u8),
            IpAddr::V6(m) => Some(u128::from(m).count_ones() as u8),
        }
    }

    pub(crate) fn list() -> std::io::Result<Vec<NetworkInterface>> {
        let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
        if unsafe { libc::getifaddrs(&mut ifap) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut out: Vec<NetworkInterface> = Vec::new();
        let mut cur = ifap;
        while !cur.is_null() {
            let ifa = unsafe { &*cur };
            cur = ifa.ifa_next;
            if ifa.ifa_addr.is_null() || ifa.ifa_name.is_null() {
                continue;
            }
            let flags = ifa.ifa_flags;
            if flags & (libc::IFF_UP as u32) == 0 || flags & (libc::IFF_LOOPBACK as u32) != 0 {
                continue;
            }
            let name = unsafe { CStr::from_ptr(ifa.ifa_name) }
                .to_string_lossy()
                .into_owned();
            if name.starts_with("docker") || name.starts_with("veth") || name.starts_with("br-") {
                continue;
            }
            let family = unsafe { (*ifa.ifa_addr).sa_family as i32 };
            let (ip, prefix) = match family {
                libc::AF_INET => {
                    let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
                    // `s_addr` is stored in network byte order.
                    let ip = IpAddr::V4(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)));
                    let prefix = if ifa.ifa_netmask.is_null() {
                        None
                    } else {
                        let mask = unsafe { &*(ifa.ifa_netmask as *const libc::sockaddr_in) };
                        Some(u32::from_be(mask.sin_addr.s_addr).count_ones() as u8)
                    };
                    (ip, prefix)
                }
                libc::AF_INET6 => {
                    let sin6 = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in6) };
                    let ip = IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr));
                    let prefix = if ifa.ifa_netmask.is_null() {
                        None
                    } else {
                        let mask = unsafe { &*(ifa.ifa_netmask as *const libc::sockaddr_in6) };
                        prefix_from_mask(IpAddr::V6(Ipv6Addr::from(mask.sin6_addr.s6_addr)))
                    };
                    (ip, prefix)
                }
                _ => continue,
            };
            if !usable_address(ip) {
                continue;
            }
            if let Some(iface) = out.iter_mut().find(|i| i.name == name) {
                iface.addresses.push(NetworkAddress {
                    address: ip,
                    prefix,
                });
                continue;
            }
            let index = CString::new(name.as_str())
                .ok()
                .map(|c| unsafe { libc::if_nametoindex(c.as_ptr()) })
                .unwrap_or(0);
            out.push(NetworkInterface {
                id: name.clone(),
                name: name.clone(),
                display_name: name.clone(),
                kind: classify_name(&name),
                index,
                addresses: vec![NetworkAddress {
                    address: ip,
                    prefix,
                }],
            });
        }
        unsafe { libc::freeifaddrs(ifap) };
        out.sort_by(|a, b| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
        });
        Ok(out)
    }
}

pub(crate) use imp::list;
