//! Direct Ethernet: either peer can initiate the socket. A peer that can reach
//! us offers its own Send receiver over a separate, mutually authenticated
//! session. Only the normal Prism file-transfer endpoints run on this session.
use crate::{
    client,
    model::Device,
    proto::{API, DeviceInfo},
    server,
    service::{Inner, State, device_from},
};
use anyhow::{Result, ensure};
use hyper::client::conn::http2::SendRequest;
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::{
    net::{TcpSocket, TcpStream},
    time::timeout,
};
use tokio_util::sync::CancellationToken;

pub(crate) const PROTOCOL: &[u8] = b"prism-send-receive/1";
const DEADLINE: Duration = Duration::from_secs(4);
const MAX_PEERS: usize = 8;

#[derive(Clone)]
pub(crate) struct Channel {
    ip: IpAddr,
    sender: SendRequest<reqwest::Body>,
    stop: CancellationToken,
}

impl Channel {
    pub async fn send(&self, request: reqwest::Request) -> Result<reqwest::Response, String> {
        if request.url().host_str() != Some(self.ip.to_string().as_str())
            || !matches!(
                request.url().path(),
                "/api/localsend/v2/prepare-upload"
                    | "/api/localsend/v2/upload"
                    | "/api/localsend/v2/cancel"
                    | "/api/prism/v1/upload-part"
            )
        {
            return Err("routeChanged".into());
        }
        let mut req: hyper::Request<reqwest::Body> =
            request.try_into().map_err(|_| "connectionLost")?;
        *req.version_mut() = hyper::Version::HTTP_2;
        let mut sender = self.sender.clone();
        tokio::select! {
            biased;
            _ = self.stop.cancelled() => Err("routeChanged".into()),
            reply = sender.send_request(req) => {
                let r = reply.map_err(|_| "connectionLost")?;
                Ok(reqwest::Response::from(r.map(reqwest::Body::wrap)))
            }
        }
    }

    async fn info(&self) -> Result<DeviceInfo> {
        let request = hyper::Request::get(format!("https://{}{API}/info", self.ip))
            .version(hyper::Version::HTTP_2)
            .body(reqwest::Body::from(Vec::new()))?;
        let response = self.sender.clone().send_request(request).await?;
        ensure!(response.status().is_success());
        let bytes =
            axum::body::to_bytes(axum::body::Body::new(response.into_body()), 65536).await?;
        Ok(serde_json::from_slice(&bytes)?)
    }
}

#[derive(Default)]
pub(crate) struct Links {
    send: HashMap<String, Channel>,
    offers: HashMap<String, (IpAddr, CancellationToken)>,
    stop: CancellationToken,
}

impl Drop for Links {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl Links {
    pub fn for_device(&self, d: &Device) -> Option<Channel> {
        let ch = self.send.get(&d.fingerprint)?;
        (d.https
            && d.verified
            && d.id == d.fingerprint
            && d.ip == ch.ip.to_string()
            && !ch.sender.is_closed()
            && !ch.stop.is_cancelled())
        .then(|| ch.clone())
    }

    pub fn forget(&mut self, id: &str) {
        if let Some(old) = self.send.remove(id) {
            old.stop.cancel();
        }
        if let Some((_, stop)) = self.offers.remove(id) {
            stop.cancel();
        }
    }
}

fn cable(st: &State, local: IpAddr, peer: IpAddr) -> bool {
    if st.run.is_none() {
        return false;
    }
    #[cfg(test)]
    if st.cfg.loopback && local.is_loopback() && peer.is_loopback() {
        return true;
    }
    matches!(peer, IpAddr::V4(ip) if ip.is_link_local())
        && peer != local
        && st
            .status
            .interfaces
            .iter()
            .any(|i| i.direct() && IpAddr::V4(i.ip) == local)
}

/// The successful /info probe supplied a TLS-verified identity. Offer a
/// receive connection only if the peer hasn't already reached our receiver.
pub(crate) fn offer(inner: &Arc<Inner>, local: Ipv4Addr, d: &Device) {
    let Ok(ip) = d.ip.parse::<IpAddr>() else {
        return;
    };
    let local = IpAddr::V4(local);
    let id = d.fingerprint.clone();
    let (identity, stop) = {
        let mut st = inner.st.lock();
        let Some(identity) = st.identity.clone() else {
            return;
        };
        if !d.verified
            || !d.https
            || !d.prism
            || id.is_empty()
            || id != d.id
            || id == identity.fingerprint
            || !cable(&st, local, ip)
            || st
                .disc
                .inbound_cable
                .as_ref()
                .is_some_and(|(seen, t)| *seen == id && t.elapsed() < Duration::from_secs(6))
        {
            return;
        }
        let links = &mut st.disc.links;
        if links.offers.get(&id).is_some_and(|(addr, _)| *addr == ip)
            || links.offers.len() >= MAX_PEERS
        {
            return;
        }
        let stop = links.stop.child_token();
        if let Some((_, old)) = links.offers.insert(id.clone(), (ip, stop.clone())) {
            old.cancel();
        }
        (identity, stop)
    };
    let inner = inner.clone();
    let port = d.port;
    tokio::spawn(async move {
        let receiver = uuid::Uuid::new_v4();
        let receive = async {
            let mut tls = client::pinned_config(&identity, &id)?;
            tls.alpn_protocols = vec![PROTOCOL.to_vec()];
            let connector = tokio_rustls::TlsConnector::from(Arc::new(tls));
            let stream = timeout(DEADLINE, async {
                let socket = TcpSocket::new_v4()?;
                socket.bind(SocketAddr::new(local, 0))?;
                let tcp = socket.connect(SocketAddr::new(ip, port)).await?;
                tcp.set_nodelay(true)?;
                connector.connect(ip.into(), tcp).await
            })
            .await??;
            ensure!(stream.get_ref().1.alpn_protocol() == Some(PROTOCOL));
            let conn = server::Conn {
                receiver: Some(receiver),
                ip,
                fingerprint: Some(id.clone()),
            };
            let router = server::transfers()
                .with_state(inner.clone())
                .layer(axum::Extension(conn));
            let service = hyper_util::service::TowerToHyperService::new(router);
            hyper::server::conn::http2::Builder::new(TokioExecutor::new())
                .adaptive_window(true)
                .max_concurrent_streams(32)
                .timer(TokioTimer::new())
                .keep_alive_interval(Duration::from_secs(4))
                .keep_alive_timeout(DEADLINE)
                .serve_connection(TokioIo::new(stream), service)
                .await?;
            Ok::<_, anyhow::Error>(())
        };
        tokio::select! {
            _ = stop.cancelled() => {},
            result = receive => if let Err(e) = result { tracing::debug!("Prism receive session: {e}"); },
        }
        server::receive_ended(&inner, receiver);
        let mut st = inner.st.lock();
        if !stop.is_cancelled() {
            st.disc.links.offers.remove(&id);
            if st
                .disc
                .inbound_cable
                .as_ref()
                .is_some_and(|(fp, _)| *fp == id)
            {
                st.disc.inbound_cable = None;
            }
            drop(st);
            inner.emit(crate::SendEvent::RouteChanged(id));
        }
    });
}

/// The peer is listening for our uploads on this exact TLS session. Require
/// a working Send response with the same identity before exposing a route.
pub(crate) async fn accept(
    inner: Arc<Inner>,
    stream: tokio_rustls::server::TlsStream<TcpStream>,
    id: String,
) -> Result<()> {
    let local = stream.get_ref().0.local_addr()?.ip();
    let ip = stream.get_ref().0.peer_addr()?.ip();
    let stop = {
        let st = inner.st.lock();
        ensure!(cable(&st, local, ip) && id != st.status.fingerprint);
        st.disc.links.stop.child_token()
    };
    let (sender, connection) = hyper::client::conn::http2::Builder::new(TokioExecutor::new())
        .adaptive_window(true)
        .handshake(TokioIo::new(stream))
        .await?;
    let ch = Channel {
        ip,
        sender,
        stop: stop.clone(),
    };
    let mut registered = false;
    let heartbeat = async {
        let mut first = true;
        loop {
            let info = timeout(DEADLINE, ch.info()).await??;
            ensure!(info.fingerprint == id && info.prism.as_ref().is_some_and(|caps| caps.duplex));
            let peer = device_from(
                &info,
                ip,
                info.port.unwrap_or(crate::proto::DEFAULT_PORT),
                true,
                Some(id.clone()),
                false,
            );
            {
                let mut st = inner.st.lock();
                ensure!(!stop.is_cancelled() && cable(&st, local, ip));
                if first {
                    let links = &mut st.disc.links;
                    ensure!(links.send.len() < MAX_PEERS || links.send.contains_key(&id));
                    registered = true;
                    if let Some(old) = links.send.insert(id.clone(), ch.clone()) {
                        old.stop.cancel();
                    }
                }
            }
            inner.upsert_device(peer);
            if first {
                inner.emit(crate::SendEvent::RouteChanged(id.clone()));
            }
            first = false;
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    };
    let result = tokio::select! {
        _ = stop.cancelled() => return Ok(()),
        r = connection => r.map_err(anyhow::Error::from),
        r = heartbeat => r,
    };
    let mut st = inner.st.lock();
    if registered && !stop.is_cancelled() {
        st.disc.links.send.remove(&id);
        drop(st);
        inner.emit(crate::SendEvent::RouteChanged(id));
    }
    stop.cancel();
    result
}
