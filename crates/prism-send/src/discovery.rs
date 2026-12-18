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

#[derive(Default)]
pub(crate) struct Disc {
    socket: Option<Arc<UdpSocket>>,
    joined: Vec<Ipv4Addr>,
    answered: HashMap<IpAddr, Instant>,
    asked: HashMap<IpAddr, Instant>,
    scanning: bool,
}

/// Our announcement goes out this often (and other devices answer it, so the list stays fresh).
const ANNOUNCE_EVERY: Duration = Duration::from_secs(20);

pub(crate) async fn run(inner: Arc<Inner>, cancel: CancellationToken) {
    start_listening(&inner, &cancel);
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
    tokio::select! {
        _ = cancel.cancelled() => {}
        _ = first => {}
    }
    let mut announce =
        tokio::time::interval_at(tokio::time::Instant::now() + ANNOUNCE_EVERY, ANNOUNCE_EVERY);
    let mut check = tokio::time::interval(Duration::from_secs(5));
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = announce.tick() => announce_now(&inner).await,
            _ = check.tick() => {
                inner.forget_stale_devices();
                if refresh_interfaces(&inner) {
                    start_listening(&inner, &cancel);
                    announce_now(&inner).await;
                }
            }
        }
    }
    inner.st.lock().disc = Disc::default();
}

/// Joins the announcement group on every network (again, for networks that came up later).
fn start_listening(inner: &Arc<Inner>, cancel: &CancellationToken) {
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
        Err(_) => send_announcement(&inner, false),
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
    tokio::spawn(async move {
        let our = inner.our_info(None);
        if let Ok((info, fp @ Some(_))) =
            client::register(&http, Scheme::Https, ip, port, &our).await
        {
            inner.upsert_device(device_from(&info, ip, port, true, fp, false));
        }
    });
}

/// Tells the network we're here; devices that hear it introduce themselves.
pub(crate) async fn announce_now(inner: &Arc<Inner>) {
    send_announcement(inner, true);
}

fn send_announcement(inner: &Arc<Inner>, announce: bool) {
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
        .filter(|i| i.kind != LinkKind::Virtual)
        .take(6)
    {
        let sent = (|| -> std::io::Result<()> {
            let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
            s.bind(&SocketAddr::from((i.ip, 0)).into())?;
            s.set_multicast_if_v4(&i.ip)?;
            s.set_multicast_ttl_v4(1)?;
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
    inner.emit_status();
    true
}

fn scan_targets(ifaces: &[Interface]) -> Vec<Ipv4Addr> {
    let mut out: Vec<Ipv4Addr> = Vec::new();
    for i in ifaces
        .iter()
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
                name: "Wi-Fi".into(),
                ip: Ipv4Addr::new(192, 168, 1, 10),
                prefix: 24,
                kind: LinkKind::Wifi,
            },
            Interface {
                name: "vEthernet (WSL)".into(),
                ip: Ipv4Addr::new(172, 20, 0, 1),
                prefix: 20,
                kind: LinkKind::Virtual,
            },
        ];
        let t = scan_targets(&ifaces);
        assert_eq!(t.len(), 253);
        assert!(t.iter().all(|ip| ip.octets()[..3] == [192, 168, 1]));
    }
}
