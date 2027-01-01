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
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub(crate) struct Disc {
    socket: Option<Arc<UdpSocket>>,
    /// Ends the listening on `socket`.
    listening: CancellationToken,
    /// Listening didn't work the last time (said in the log once).
    deaf: bool,
    joined: Vec<Ipv4Addr>,
    answered: HashMap<IpAddr, Instant>,
    asked: HashMap<IpAddr, Instant>,
    scanning: bool,
}

/// Our announcement goes out this often (and other devices answer it, so the list stays fresh).
const ANNOUNCE_EVERY: Duration = Duration::from_secs(20);
/// Changes of the network are looked for this often, and the same on a phone that only listens.
const CHECK_EVERY: Duration = Duration::from_secs(5);
const CHECK_AT_REST: Duration = Duration::from_secs(30);
/// A phone doesn't ask all addresses of the same network again before this: 253 connections.
const SCAN_AGAIN: Duration = Duration::from_secs(5 * 60);

pub(crate) async fn run(inner: Arc<Inner>, cancel: CancellationToken, reopen: Arc<Notify>) {
    start_listening(&inner, &cancel, &reopen);
    let looking = || inner.st.lock().looking;
    let first = async {
        if !looking() {
            return;
        }
        for wait in [100u64, 400, 1500] {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            announce_now(&inner).await;
        }
        tokio::time::sleep(Duration::from_millis(2500)).await;
        scan_if_alone(&inner).await;
    };
    tokio::select! {
        _ = cancel.cancelled() => {}
        _ = first => {}
    }
    let mut announce =
        tokio::time::interval_at(tokio::time::Instant::now() + ANNOUNCE_EVERY, ANNOUNCE_EVERY);
    // After a long sleep of the computer one is enough.
    announce.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut next_check = tokio::time::Instant::now();
    let mut looked = looking();
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = announce.tick(), if looked => announce_now(&inner).await,
            _ = inner.look.notified() => {
                next_check = tokio::time::Instant::now();
                if looking() && !looked {
                    announce_now(&inner).await;
                    scan_later(&inner);
                }
                looked = looking();
            }
            _ = tokio::time::sleep_until(next_check) => {
                let every = if looked { CHECK_EVERY } else { CHECK_AT_REST };
                next_check = tokio::time::Instant::now() + every;
                inner.forget_stale_devices();
                if refresh_interfaces(&inner) {
                    start_listening(&inner, &cancel, &reopen);
                    if looked {
                        announce_now(&inner).await;
                    }
                } else if inner.st.lock().disc.socket.is_none() {
                    start_listening(&inner, &cancel, &reopen);
                }
            }
            _ = reopen.notified() => {
                {
                    let mut st = inner.st.lock();
                    st.disc.listening.cancel();
                    st.disc.socket = None;
                    st.disc.joined.clear();
                }
                refresh_interfaces(&inner);
                inner.forget_stale_devices();
                start_listening(&inner, &cancel, &reopen);
                if looked {
                    announce_now(&inner).await;
                    scan_later(&inner);
                }
            }
        }
    }
    inner.st.lock().disc = Disc::default();
}

/// Gives the others a moment to answer an announcement first.
fn scan_later(inner: &Arc<Inner>) {
    let inner = inner.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(2500)).await;
        scan_if_alone(&inner).await;
    });
}

/// Nobody answered: some networks block announcements, so ask every address.
async fn scan_if_alone(inner: &Arc<Inner>) {
    let whom = whom_to_ask(&inner.st.lock());
    match whom {
        Whom::Nobody => {}
        Whom::Everybody => scan(inner).await,
        Whom::These(whom) => ask(inner, whom).await,
    }
}

#[derive(Debug, PartialEq)]
enum Whom {
    Nobody,
    Everybody,
    /// The ones that answered the last time.
    These(Vec<Ipv4Addr>),
}

fn whom_to_ask(st: &crate::service::State) -> Whom {
    if !st.devices.is_empty() || !st.looking {
        return Whom::Nobody;
    }
    let again =
        |s: &&Scanned| st.cfg.calm && s.at.elapsed() < SCAN_AGAIN && s.on == st.status.interfaces;
    match st.scanned.as_ref().filter(again) {
        None => Whom::Everybody,
        Some(s) if s.found.is_empty() => Whom::Nobody,
        Some(s) => Whom::These(s.found.clone()),
    }
}

/// The last time all addresses were asked.
pub(crate) struct Scanned {
    at: Instant,
    on: Vec<Interface>,
    /// Who answered.
    found: Vec<Ipv4Addr>,
}

/// Joins the announcement group on every network (again, for networks that came up later).
fn start_listening(inner: &Arc<Inner>, cancel: &CancellationToken, reopen: &Arc<Notify>) {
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
                let listening = cancel.child_token();
                {
                    let mut st = inner.st.lock();
                    st.disc.socket = Some(s.clone());
                    st.disc.listening = listening.clone();
                    st.disc.deaf = false;
                }
                tokio::spawn(receive(inner.clone(), s.clone(), listening, reopen.clone()));
                s
            }
            Err(e) => {
                if !std::mem::replace(&mut inner.st.lock().disc.deaf, true) {
                    tracing::warn!("Prism Send: can't listen for announcements: {e}");
                }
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

async fn receive(
    inner: Arc<Inner>,
    socket: Arc<UdpSocket>,
    cancel: CancellationToken,
    reopen: Arc<Notify>,
) {
    let mut buf = vec![0u8; 64 * 1024];
    let mut failures = 0;
    loop {
        let (n, from) = tokio::select! {
            _ = cancel.cancelled() => return,
            r = socket.recv_from(&mut buf) => match r {
                Ok(v) => v,
                Err(e) => {
                    // Windows reports an unreachable port of an earlier send here; carry on.
                    // Again and again it means a dead socket: another one takes over.
                    failures += 1;
                    if failures >= crate::server::DEAD_AFTER {
                        tracing::warn!("Prism Send: listening for announcements again: {e}");
                        reopen.notify_one();
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
        };
        failures = 0;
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
            // The address may be invented, and so may be thousands of them.
            let Ok(place) = inner.asking.clone().try_acquire_owned() else {
                continue;
            };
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
                let inner = inner.clone();
                tokio::spawn(async move {
                    answer(inner, ip, port, https).await;
                    drop(place);
                });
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
    let Ok(place) = inner.asking.clone().try_acquire_owned() else {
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
        drop(place);
    });
}

/// Tells the network we're here; devices that hear it introduce themselves.
pub(crate) async fn announce_now(inner: &Arc<Inner>) {
    #[cfg(test)]
    inner
        .announced
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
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
    let ifaces = {
        let mut st = inner.st.lock();
        if st.run.is_none() || st.disc.scanning || st.cfg.loopback {
            return;
        }
        let ifaces = st.status.interfaces.clone();
        st.scanned = Some(Scanned {
            at: Instant::now(),
            on: ifaces.clone(),
            found: Vec::new(),
        });
        ifaces
    };
    ask(inner, scan_targets(&ifaces)).await;
}

/// Asks these addresses whether somebody is there.
async fn ask(inner: &Arc<Inner>, targets: Vec<Ipv4Addr>) {
    let http = {
        let mut st = inner.st.lock();
        let Some(run) = st.run.as_ref() else { return };
        let http = run.client.clone();
        if st.disc.scanning || st.cfg.loopback {
            return;
        }
        st.disc.scanning = true;
        st.status.scanning = true;
        http
    };
    inner.emit_status();
    let our = inner.our_info(None);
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
            if let Some(s) = &mut inner.st.lock().scanned
                && !s.found.contains(&ip)
            {
                s.found.push(ip);
            }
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

    /// A phone asks all addresses of a network once in a while; meanwhile only those that were
    /// there. The PC does it after every start.
    #[test]
    fn the_same_network_is_not_gone_through_after_every_start() {
        let svc = crate::service::SendService::new();
        let mut st = svc.inner.st.lock();
        assert_eq!(whom_to_ask(&st), Whom::Everybody);
        let on = |ip| Interface {
            name: "Wi-Fi".into(),
            ip,
            prefix: 24,
            kind: LinkKind::Wifi,
        };
        let home = vec![on(Ipv4Addr::new(192, 168, 1, 10))];
        st.status.interfaces = home.clone();
        let scanned = |ago, found: &[Ipv4Addr]| {
            Some(Scanned {
                at: Instant::now() - ago,
                on: home.clone(),
                found: found.to_vec(),
            })
        };
        let soon = Duration::from_secs(60);
        st.scanned = scanned(soon, &[]);
        assert_eq!(whom_to_ask(&st), Whom::Everybody, "a PC");
        st.cfg.calm = true;
        assert_eq!(whom_to_ask(&st), Whom::Nobody);
        let friend = Ipv4Addr::new(192, 168, 1, 77);
        st.scanned = scanned(soon, &[friend]);
        assert_eq!(whom_to_ask(&st), Whom::These(vec![friend]));
        st.scanned = scanned(SCAN_AGAIN, &[friend]);
        assert_eq!(whom_to_ask(&st), Whom::Everybody, "that was long ago");
        st.scanned = scanned(soon, &[friend]);
        st.status.interfaces = vec![on(Ipv4Addr::new(10, 0, 0, 3))];
        assert_eq!(whom_to_ask(&st), Whom::Everybody, "another network");
        st.looking = false;
        assert_eq!(whom_to_ask(&st), Whom::Nobody, "nobody looks for anyone");
    }

    /// Without its screen open the phone only listens; opened, it says at once that it is here.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn who_does_not_look_announces_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let svc = crate::service::SendService::new();
        svc.set_looking(false);
        svc.start(crate::service::SendConfig {
            port: 0,
            loopback: true,
            calm: true,
            data_dir: dir.path().join("data"),
            folder: dir.path().join("here"),
            ..Default::default()
        })
        .await
        .unwrap();
        let cancel = CancellationToken::new();
        tokio::spawn(run(svc.inner.clone(), cancel.clone(), Default::default()));
        let announced = || {
            let n = &svc.inner.announced;
            n.load(std::sync::atomic::Ordering::Relaxed)
        };
        let wait = |ms| tokio::time::sleep(Duration::from_millis(ms));
        wait(2500).await;
        assert_eq!(announced(), 0);
        svc.set_looking(true);
        wait(500).await;
        assert_eq!(announced(), 1);
        svc.set_looking(true);
        svc.set_looking(false);
        wait(500).await;
        assert_eq!(announced(), 1);
        cancel.cancel();
        svc.stop().await;
    }
}
