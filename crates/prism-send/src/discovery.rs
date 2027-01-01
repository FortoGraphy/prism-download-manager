//! Finding devices: announcements on the local network (multicast), answering other devices'
//! announcements, and, when nothing answers, asking every address of the own network.

use crate::client;
use crate::model::Device;
use crate::net::{self, Interface, LinkKind};
use crate::proto::*;
use crate::service::{Inner, device_from};
use futures_util::StreamExt;
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio_util::sync::CancellationToken;

// These callbacks can run on arbitrary Windows threads. They only wake discovery.
// There are no pointers into the service that can outlive its Send window.
#[cfg(windows)]
mod notifications {
    use std::ffi::c_void;
    use windows_sys::Win32::{NetworkManagement::IpHelper::*, Networking::WinSock::AF_INET};

    static CHANGED: tokio::sync::Notify = tokio::sync::Notify::const_new();

    unsafe extern "system" fn interface(
        _: *const c_void,
        _: *const MIB_IPINTERFACE_ROW,
        _: MIB_NOTIFICATION_TYPE,
    ) {
        CHANGED.notify_one();
    }

    unsafe extern "system" fn address(
        _: *const c_void,
        _: *const MIB_UNICASTIPADDRESS_ROW,
        _: MIB_NOTIFICATION_TYPE,
    ) {
        CHANGED.notify_one();
    }

    struct Watch([usize; 2]);
    impl Drop for Watch {
        fn drop(&mut self) {
            for handle in self.0 {
                if handle != 0 {
                    // SAFETY: Each registered handle is cancelled once, outside the callback.
                    unsafe {
                        CancelMibChangeNotify2(handle as _);
                    }
                }
            }
        }
    }

    fn watch() -> Watch {
        let mut handles = Watch([0; 2]);
        let mut h = std::ptr::null_mut();
        // SAFETY: Both functions write to a live output handle and use static callbacks.
        // Polling remains active if either subscription is unavailable.
        unsafe {
            if NotifyIpInterfaceChange(AF_INET, Some(interface), std::ptr::null(), false, &mut h)
                == 0
            {
                handles.0[0] = h as usize;
            }
            h = std::ptr::null_mut();
            if NotifyUnicastIpAddressChange(AF_INET, Some(address), std::ptr::null(), false, &mut h)
                == 0
            {
                handles.0[1] = h as usize;
            }
        }
        handles
    }

    pub(super) async fn listen(signal: &tokio::sync::Notify) {
        let _watch = watch();
        loop {
            CHANGED.notified().await;
            // Coalesce link, address and route updates from a single plug event.
            tokio::time::sleep(std::time::Duration::from_millis(60)).await;
            signal.notify_one();
        }
    }
}

#[derive(Default)]
pub(crate) struct Disc {
    socket: Option<Arc<UdpSocket>>,
    joined: Vec<Ipv4Addr>,
    answered: HashMap<IpAddr, Instant>,
    asked: HashMap<IpAddr, Instant>,
    scanning: bool,
    last_probe: HashMap<Ipv4Addr, Instant>,
    pub(crate) inbound_cable: Option<(String, Instant)>,
    pub(crate) inbound_network: HashMap<String, (String, Instant)>,
    pub(crate) passive: Option<Device>,
    pub(crate) links: crate::duplex::Links,
}

/// Our announcement goes out this often (and other devices answer it, so the list stays fresh).
const ANNOUNCE_EVERY: Duration = Duration::from_secs(20);

pub(crate) async fn run(inner: Arc<Inner>, cancel: CancellationToken) {
    start_listening(&inner, &cancel);
    recheck_cable(&inner);
    let first = async {
        for wait in [100u64, 400, 1500] {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            announce_now(&inner).await;
        }
        // Nobody answered: some networks block announcements, so ask every address.
        tokio::time::sleep(Duration::from_millis(2500)).await;
        if inner.st.lock().devices.is_empty() {
            scan(&inner).await;
        }
    };
    let signal = tokio::sync::Notify::new();
    #[cfg(windows)]
    let watch = notifications::listen(&signal);
    #[cfg(not(windows))]
    let watch = std::future::pending::<()>();
    tokio::pin!(watch);
    tokio::pin!(first);
    let mut starting = true;
    let mut announce =
        tokio::time::interval_at(tokio::time::Instant::now() + ANNOUNCE_EVERY, ANNOUNCE_EVERY);
    let mut check = tokio::time::interval(Duration::from_secs(2));
    check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    check.tick().await;
    let mut retries = [250, 550, 1100].into_iter();
    let mut next = retries.next();
    let retry = tokio::time::sleep(Duration::from_millis(next.unwrap()));
    tokio::pin!(retry);
    loop {
        // Never wait for the initial LAN scan before watching the cable.
        let periodic = tokio::select! {
            biased;
            _ = cancel.cancelled() => break,
            _ = &mut watch => break,
            _ = signal.notified() => false,
            _ = check.tick() => true,
            _ = &mut retry, if next.is_some() => false,
            _ = &mut first, if starting => { starting = false; continue; }
            _ = announce.tick() => { announce_now(&inner).await; continue; }
        };
        let changed = refresh_interfaces(&inner);
        if changed {
            start_listening(&inner, &cancel);
            announce_now(&inner).await;
            retries = [250, 550, 1100].into_iter();
        } else if periodic {
            inner.forget_stale_devices();
            send_announcement(&inner, true, true);
        } else if next.is_some() {
            send_announcement(&inner, true, true);
        }
        if !periodic || changed {
            next = retries.next();
            if let Some(delay) = next {
                retry
                    .as_mut()
                    .reset(tokio::time::Instant::now() + Duration::from_millis(delay));
            }
        }
        recheck_cable(&inner);
    }
    let mut st = inner.st.lock();
    if st.run.is_none() {
        st.disc = Disc::default();
    }
}

/// Revalidate known destinations even on a one-way discovery link. An incoming
/// UDP heartbeat or a successful connection initiated by the other PC is not required.
pub(crate) fn recheck_cable(inner: &Arc<Inner>) {
    let Some((http, cancel)) = inner.running() else {
        return;
    };
    let (local, mut targets) = {
        let st = inner.st.lock();
        let mut cables = st.status.interfaces.iter().filter(|i| i.direct());
        let Some(local) = cables.next().map(|i| i.ip) else {
            return;
        };
        if cables.next().is_some() || st.cfg.loopback {
            return;
        }
        let targets: Vec<_> = st
            .devices
            .values()
            .filter_map(|d| {
                let ip = d.ip.parse::<Ipv4Addr>().ok()?;
                (ip.is_link_local() && d.verified && d.https)
                    .then(|| (ip, d.port, Some(d.fingerprint.clone())))
            })
            .collect();
        (local, targets)
    };
    // A manual or recently disconnected address can outlive an IP change.
    // Check the current cable neighbour even while an older endpoint is cached.
    if let Some(ip) = net::cable_neighbor(local)
        && !targets.iter().any(|(known, _, _)| *known == ip)
    {
        targets.push((ip, DEFAULT_PORT, None));
    }
    for (ip, port, expected) in targets {
        {
            let mut st = inner.st.lock();
            if expected
                .as_ref()
                .and_then(|fp| st.devices.get(fp))
                .is_some_and(|dev| st.disc.links.for_device(dev).is_some())
            {
                continue;
            }
            let probes = &mut st.disc.last_probe;
            probes.retain(|_, t| t.elapsed() < Duration::from_millis(750));
            if probes.contains_key(&ip) {
                continue;
            }
            probes.insert(ip, Instant::now());
        }
        let (inner, http, cancel) = (inner.clone(), http.clone(), cancel.clone());
        tokio::spawn(async move {
            let info = tokio::select! {
                _ = cancel.cancelled() => return,
                reply = client::cable_info(&http, ip.into(), port) => reply,
            };
            let Some(info) = info else { return };
            if expected.is_some_and(|fp| fp != info.fingerprint)
                || !inner
                    .st
                    .lock()
                    .status
                    .interfaces
                    .iter()
                    .any(|i| i.ip == local && i.direct())
                || cancel.is_cancelled()
            {
                return;
            }
            let d = device_from(
                &info,
                ip.into(),
                port,
                true,
                Some(info.fingerprint.clone()),
                false,
            );
            if info.prism.as_ref().is_some_and(|p| p.duplex) {
                crate::duplex::offer(&inner, local, &d);
            }
            inner.upsert_device(d);
        });
    }
}

/// Joins the announcement group on every network (again, for networks that came up later).
pub(crate) fn start_listening(inner: &Arc<Inner>, cancel: &CancellationToken) {
    let (ifaces, socket, joined) = {
        let st = inner.st.lock();
        (
            st.status.interfaces.clone(),
            st.disc.socket.clone(),
            st.disc.joined.clone(),
        )
    };
    if ifaces.is_empty() {
        return;
    }
    let socket = match socket {
        Some(s) => s,
        None => match listener() {
            Ok(s) => {
                let s = Arc::new(s);
                inner.st.lock().disc.socket = Some(s.clone());
                tokio::spawn(receive(inner.clone(), s.clone(), cancel.clone()));
                s
            }
            Err(e) => {
                tracing::warn!("Prism Send: can't listen for announcements: {e}");
                return;
            }
        },
    };
    let mut now_joined = joined;
    for i in &ifaces {
        if !now_joined.contains(&i.ip) && socket.join_multicast_v4(MULTICAST_GROUP, i.ip).is_ok() {
            now_joined.push(i.ip);
        }
    }
    let any = !now_joined.is_empty();
    let changed = {
        let mut st = inner.st.lock();
        st.disc.joined = now_joined;
        let changed = st.status.multicast != any;
        st.status.multicast = any;
        changed
    };
    if changed {
        inner.emit_status();
    }
}

fn listener() -> std::io::Result<UdpSocket> {
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    // Other apps on this computer may listen for the same announcements.
    s.set_reuse_address(true)?;
    #[cfg(all(
        unix,
        not(any(target_os = "solaris", target_os = "illumos", target_os = "cygwin"))
    ))]
    s.set_reuse_port(true)?;
    s.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, DEFAULT_PORT)).into())?;
    s.set_multicast_loop_v4(true)?;
    s.set_nonblocking(true)?;
    UdpSocket::from_std(s.into())
}

async fn receive(inner: Arc<Inner>, socket: Arc<UdpSocket>, cancel: CancellationToken) {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let (n, from) = tokio::select! {
            _ = cancel.cancelled() => return,
            r = socket.recv_from(&mut buf) => match r {
                Ok(v) => v,
                Err(_) => {
                    // Windows reports an unreachable port of an earlier send here; carry on.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
        };
        let Ok(info) = serde_json::from_slice::<DeviceInfo>(&buf[..n]) else {
            continue;
        };
        let ours = inner
            .st
            .lock()
            .identity
            .as_ref()
            .map(|i| i.fingerprint.clone())
            .unwrap_or_default();
        if info.fingerprint.is_empty() || info.fingerprint == ours {
            continue;
        }
        let ip = match from.ip() {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(from.ip()),
            v4 => v4,
        };
        let port = info.port.unwrap_or(DEFAULT_PORT);
        let https = info.protocol.unwrap_or_default() == Scheme::Https;
        let d = device_from(&info, ip, port, https, None, false);
        // A link-local announcement alone does not tell us whether the peer accepts TCP.
        if matches!(ip, IpAddr::V4(a) if a.is_link_local()) {
            inner.heard_of(d);
            continue;
        }
        if !info.wants_answer() {
            inner.heard_of(d);
        } else {
            // Our answer also shows who it is.
            inner.upsert_device(d);
            let fresh = {
                let mut st = inner.st.lock();
                let now = Instant::now();
                st.disc
                    .answered
                    .retain(|_, t| now.duration_since(*t) < Duration::from_secs(30));
                let recent = st
                    .disc
                    .answered
                    .get(&ip)
                    .is_some_and(|t| now.duration_since(*t) < Duration::from_secs(2));
                if !recent {
                    st.disc.answered.insert(ip, now);
                }
                !recent
            };
            if fresh {
                tokio::spawn(answer(inner.clone(), ip, port, https));
            }
        }
    }
}

/// Introduces us to a device that announced itself; over HTTP first, as an announcement otherwise.
async fn answer(inner: Arc<Inner>, ip: IpAddr, port: u16, https: bool) {
    let Some((http, _)) = inner.running() else {
        return;
    };
    let our = inner.our_info(None);
    let scheme = if https { Scheme::Https } else { Scheme::Http };
    match client::register(&http, scheme, ip, port, &our).await {
        Ok((info, fp)) => {
            inner.upsert_device(device_from(&info, ip, port, https, fp, false));
        }
        Err(_) => send_announcement(&inner, false, false),
    }
}

/// Connects to a device that only said who it is, so its certificate shows whether that's true.
/// At most once in 2 s for an address, whatever it says.
pub(crate) fn ask_for_proof(inner: &Arc<Inner>, d: &Device) {
    let (Ok(ip), Some((http, _))) = (d.ip.parse::<IpAddr>(), inner.running()) else {
        return;
    };
    {
        let mut st = inner.st.lock();
        let now = Instant::now();
        st.disc
            .asked
            .retain(|_, t| now.duration_since(*t) < Duration::from_secs(2));
        if st.disc.asked.contains_key(&ip) {
            return;
        }
        st.disc.asked.insert(ip, now);
    }
    let (inner, port) = (inner.clone(), d.port);
    let expected = d.fingerprint.clone();
    tokio::spawn(async move {
        let our = inner.our_info(None);
        if let Ok((info, fp @ Some(_))) =
            client::register(&http, Scheme::Https, ip, port, &our).await
        {
            // Only promote the address if the responding server proves the identity
            // advertised on the cable. Ignore work that completed after unplugging.
            if matches!(ip, IpAddr::V4(a) if a.is_link_local())
                && (fp.as_ref() != Some(&expected)
                    || !inner
                        .st
                        .lock()
                        .status
                        .interfaces
                        .iter()
                        .any(Interface::direct))
            {
                return;
            }
            inner.upsert_device(device_from(&info, ip, port, true, fp, false));
        }
    });
}

/// Tells the network we're here; devices that hear it introduce themselves.
pub(crate) async fn announce_now(inner: &Arc<Inner>) {
    send_announcement(inner, true, false);
}

fn send_announcement(inner: &Arc<Inner>, announce: bool, direct_only: bool) {
    let (ifaces, body) = {
        let st = inner.st.lock();
        if st.run.is_none() {
            return;
        }
        (
            st.status.interfaces.clone(),
            serde_json::to_vec(&crate::service::our_info(&st, Some(announce))),
        )
    };
    let Ok(body) = body else { return };
    let target = SocketAddr::from((MULTICAST_GROUP, DEFAULT_PORT));
    for i in ifaces
        .iter()
        .filter(|i| i.kind != LinkKind::Virtual && (!direct_only || i.direct()))
        .take(6)
    {
        let sent = (|| -> std::io::Result<()> {
            let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
            s.bind(&SocketAddr::from((i.ip, 0)).into())?;
            s.set_multicast_if_v4(&i.ip)?;
            s.set_multicast_ttl_v4(1)?;
            // Also reach directly connected peers on links that drop multicast.
            // A direct interface always has a link-local /16. Never broadcast on a VPN.
            if i.direct() && i.prefix == 16 && s.set_broadcast(true).is_ok() {
                let dst = SocketAddr::from((Ipv4Addr::new(169, 254, 255, 255), DEFAULT_PORT));
                let _ = s.send_to(&body, &dst.into());
            }
            s.send_to(&body, &target.into())?;
            Ok(())
        })();
        if let Err(e) = sent {
            tracing::debug!("Prism Send: announce on {}: {e}", i.name);
        }
    }
}

/// Reads the networks again; `true` when they changed (and the status was updated).
pub(crate) fn refresh_interfaces(inner: &Arc<Inner>) -> bool {
    if inner.st.lock().cfg.loopback {
        return false;
    }
    let now = net::interfaces();
    {
        let mut st = inner.st.lock();
        if st.status.interfaces == now {
            return false;
        }
        let was_offline = st.status.problem.as_deref() == Some("noNetwork");
        if st
            .status
            .interfaces
            .iter()
            .filter(|i| i.direct())
            .map(|i| i.ip)
            .ne(now.iter().filter(|i| i.direct()).map(|i| i.ip))
        {
            st.disc.links = Default::default();
        }
        st.disc.inbound_cable = None;
        st.disc.inbound_network.clear();
        st.disc.last_probe.clear();
        st.disc.asked.clear();
        st.disc.answered.clear();
        st.status.interfaces = now.clone();
        if now.is_empty() {
            st.status.problem = Some("noNetwork".into());
            st.status.multicast = false;
        } else if was_offline {
            st.status.problem = None;
        }
        // Joined groups belong to the old addresses.
        let gone: Vec<Ipv4Addr> = st
            .disc
            .joined
            .iter()
            .copied()
            .filter(|ip| !now.iter().any(|i| i.ip == *ip))
            .collect();
        if let Some(s) = st.disc.socket.clone() {
            for ip in &gone {
                let _ = s.leave_multicast_v4(MULTICAST_GROUP, *ip);
            }
        }
        st.disc.joined.retain(|ip| !gone.contains(ip));
    }
    inner.forget_stale_devices();
    inner.emit_status();
    true
}

fn scan_targets(ifaces: &[Interface]) -> Vec<Ipv4Addr> {
    let mut out: Vec<Ipv4Addr> = Vec::new();
    for i in ifaces
        .iter()
        .filter(|i| !i.ip.is_link_local())
        .filter(|i| matches!(i.kind, LinkKind::Wifi | LinkKind::Wired | LinkKind::Other))
        .take(2)
    {
        for ip in net::neighbours(i.ip, i.prefix) {
            if !out.contains(&ip) {
                out.push(ip);
            }
        }
    }
    out
}

/// Asks every address of the own network (for networks that block announcements).
pub(crate) async fn scan(inner: &Arc<Inner>) {
    let (ifaces, http) = {
        let mut st = inner.st.lock();
        let Some(run) = st.run.as_ref() else { return };
        let http = run.client.clone();
        if st.disc.scanning || st.cfg.loopback {
            return;
        }
        st.disc.scanning = true;
        st.status.scanning = true;
        (st.status.interfaces.clone(), http)
    };
    inner.emit_status();
    let our = inner.our_info(None);
    let targets = scan_targets(&ifaces);
    let mut found = futures_util::stream::iter(targets)
        .map(|ip| {
            let (http, our) = (http.clone(), our.clone());
            async move {
                (
                    ip,
                    client::probe(&http, Scheme::Https, IpAddr::V4(ip), DEFAULT_PORT, &our).await,
                )
            }
        })
        .buffer_unordered(64);
    while let Some((ip, r)) = found.next().await {
        if inner.running().is_none() {
            break;
        }
        if let Some((info, fp)) = r {
            let port = info.port.unwrap_or(DEFAULT_PORT);
            inner.upsert_device(device_from(&info, IpAddr::V4(ip), port, true, fp, false));
        }
    }
    {
        let mut st = inner.st.lock();
        st.disc.scanning = false;
        st.status.scanning = false;
    }
    inner.emit_status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_real_networks_only() {
        let ifaces = vec![
            Interface {
                name: "Ethernet".into(),
                ip: Ipv4Addr::new(169, 254, 10, 42),
                prefix: 16,
                kind: LinkKind::Wired,
                link_mbps: Some(1000),
            },
            Interface {
                name: "Wi-Fi".into(),
                ip: Ipv4Addr::new(192, 168, 1, 10),
                prefix: 24,
                kind: LinkKind::Wifi,
                link_mbps: None,
            },
            Interface {
                name: "vEthernet (WSL)".into(),
                ip: Ipv4Addr::new(172, 20, 0, 1),
                prefix: 20,
                kind: LinkKind::Virtual,
                link_mbps: None,
            },
        ];
        let t = scan_targets(&ifaces);
        assert_eq!(t.len(), 253);
        assert!(t.iter().all(|ip| ip.octets()[..3] == [192, 168, 1]));
    }
}
