//! Binding a socket to one network interface.
//!
//! Binding the source address alone is not enough on Windows (and not guaranteed on Linux): the
//! route to the server is chosen from the destination, and a packet may leave through another
//! adapter with that source address. Each platform therefore has its own "send this socket out
//! of this interface" option.

use socket2::SockRef;

use super::NetworkInterface;

/// Pins `socket` to `iface`. `ipv4` selects the option family.
///
/// Returns an error when the platform refuses the option; callers fall back to binding the
/// interface's local address.
#[allow(unused_variables)]
pub(crate) fn bind_interface(
    socket: &SockRef<'_>,
    iface: &NetworkInterface,
    ipv4: bool,
) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;

        use windows_sys::Win32::Networking::WinSock::{
            IP_UNICAST_IF, IPPROTO_IP, IPPROTO_IPV6, IPV6_UNICAST_IF, SOCKET, setsockopt,
        };

        if iface.index == 0 {
            return Ok(());
        }
        // IPv4 takes the index in network byte order, IPv6 in host byte order.
        let value: u32 = if ipv4 {
            iface.index.to_be()
        } else {
            iface.index
        };
        let (level, name) = if ipv4 {
            (IPPROTO_IP, IP_UNICAST_IF)
        } else {
            (IPPROTO_IPV6, IPV6_UNICAST_IF)
        };
        let rc = unsafe {
            setsockopt(
                socket.as_raw_socket() as SOCKET,
                level,
                name,
                (&value as *const u32).cast::<u8>(),
                std::mem::size_of::<u32>() as i32,
            )
        };
        if rc != 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        socket.bind_device(Some(iface.name.as_bytes()))
    }

    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "tvos",
        target_os = "watchos",
        target_os = "visionos"
    ))]
    {
        let Some(index) = std::num::NonZeroU32::new(iface.index) else {
            return Ok(());
        };
        if ipv4 {
            socket.bind_device_by_index_v4(Some(index))
        } else {
            socket.bind_device_by_index_v6(Some(index))
        }
    }

    #[cfg(not(any(
        windows,
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "tvos",
        target_os = "watchos",
        target_os = "visionos"
    )))]
    {
        Ok(())
    }
}
