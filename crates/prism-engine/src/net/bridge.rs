//! A loopback SOCKS5 server that dials every connection through one network interface.
//!
//! reqwest cannot create its sockets itself, so each worker's client is pointed at one of these
//! bridges with `socks5h://`. The bridge resolves the host name, opens the socket with the
//! interface's options ([`super::bind`]), and copies bytes both ways while counting them.

#[cfg(test)]
use std::net::IpAddr;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use socket2::SockRef;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpSocket, TcpStream};
use tokio_util::sync::CancellationToken;

use super::bind::bind_interface;
use super::{NetworkInterface, NetworkView};
use crate::request::ProxyConfig;
use crate::speed::SpeedMeter;

/// A client that hasn't finished the SOCKS handshake by then is dropped.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// One network's bridge.
pub(crate) struct NetBridge {
    iface: NetworkInterface,
    port: u16,
    user: String,
    pass: String,
    /// Bytes the server sent to the download (what counts as download progress).
    down: Arc<AtomicU64>,
    /// Bytes the download sent to the server.
    up: Arc<AtomicU64>,
    meter: Mutex<SpeedMeter>,
    shutdown: CancellationToken,
    /// The interface option failed once; don't log it for every connection.
    warned: AtomicBool,
}

impl std::fmt::Debug for NetBridge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NetBridge")
            .field("interface", &self.iface.name)
            .field("port", &self.port)
            .finish()
    }
}

impl NetBridge {
    /// Starts a bridge for `iface` on an ephemeral loopback port. Must be called inside a Tokio
    /// runtime; the listener stops when the bridge is dropped.
    pub(crate) fn start(iface: NetworkInterface) -> std::io::Result<Arc<NetBridge>> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let listener = TcpListener::from_std(listener)?;

        let bridge = Arc::new(NetBridge {
            iface,
            port,
            user: "prism".into(),
            pass: format!("{:016x}{:016x}", fastrand::u64(..), fastrand::u64(..)),
            down: Arc::new(AtomicU64::new(0)),
            up: Arc::new(AtomicU64::new(0)),
            meter: Mutex::new(SpeedMeter::default()),
            shutdown: CancellationToken::new(),
            warned: AtomicBool::new(false),
        });

        let weak = Arc::downgrade(&bridge);
        let shutdown = bridge.shutdown.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown.cancelled() => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { continue };
                        let Some(bridge) = weak.upgrade() else { break };
                        tokio::spawn(async move {
                            if let Err(e) = bridge.serve(stream).await {
                                tracing::debug!(interface = %bridge.iface.name, error = %e, "network bridge connection ended");
                            }
                        });
                    }
                }
            }
        });
        Ok(bridge)
    }

    /// The reqwest proxy that sends a worker through this network.
    pub(crate) fn proxy(&self) -> ProxyConfig {
        ProxyConfig::Socks5 {
            url: format!("socks5h://127.0.0.1:{}", self.port),
            username: Some(self.user.clone()),
            password: Some(self.pass.clone()),
        }
    }

    /// Progress of this network.
    pub(crate) fn view(&self) -> NetworkView {
        let downloaded = self.down.load(Ordering::Relaxed);
        let speed = self
            .meter
            .lock()
            .expect("network meter")
            .update(downloaded, Instant::now());
        NetworkView {
            id: self.iface.id.clone(),
            name: self.iface.display_name.clone(),
            kind: self.iface.kind,
            downloaded,
            speed,
        }
    }

    async fn serve(&self, mut client: TcpStream) -> std::io::Result<()> {
        let _ = client.set_nodelay(true);
        let target =
            match tokio::time::timeout(HANDSHAKE_TIMEOUT, self.handshake(&mut client)).await {
                Ok(Ok(t)) => t,
                Ok(Err(e)) => return Err(e),
                Err(_) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "SOCKS handshake timed out",
                    ));
                }
            };
        let server = match self.dial(&target).await {
            Ok(s) => s,
            Err(e) => {
                let _ = reply(&mut client, 0x05).await; // connection refused
                return Err(e);
            }
        };
        let _ = server.set_nodelay(true);
        // BND.ADDR/BND.PORT are not used by reqwest; 0.0.0.0:0 is the usual placeholder.
        client.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;

        // The server stream is counted: what is read from it is the download, what is written
        // to it is the upload.
        let mut server = Counting::new(server, self.down.clone(), self.up.clone());
        let _ = tokio::io::copy_bidirectional(&mut client, &mut server).await;
        Ok(())
    }

    /// Greeting, authentication and CONNECT request; returns where to connect.
    async fn handshake(&self, client: &mut TcpStream) -> std::io::Result<Target> {
        let mut head = [0u8; 2];
        client.read_exact(&mut head).await?;
        if head[0] != 5 {
            return Err(invalid("not SOCKS5"));
        }
        let mut methods = vec![0u8; head[1] as usize];
        client.read_exact(&mut methods).await?;
        if !methods.contains(&2) {
            client.write_all(&[5, 0xFF]).await?;
            return Err(invalid("no username/password method"));
        }
        client.write_all(&[5, 2]).await?;

        let mut auth = [0u8; 2];
        client.read_exact(&mut auth).await?;
        if auth[0] != 1 {
            return Err(invalid("bad authentication version"));
        }
        let mut user = vec![0u8; auth[1] as usize];
        client.read_exact(&mut user).await?;
        let mut plen = [0u8; 1];
        client.read_exact(&mut plen).await?;
        let mut pass = vec![0u8; plen[0] as usize];
        client.read_exact(&mut pass).await?;
        let ok = user == self.user.as_bytes() && pass == self.pass.as_bytes();
        client.write_all(&[1, u8::from(!ok)]).await?;
        if !ok {
            return Err(invalid("wrong bridge credentials"));
        }

        let mut req = [0u8; 4];
        client.read_exact(&mut req).await?;
        if req[0] != 5 {
            return Err(invalid("bad request version"));
        }
        if req[1] != 1 {
            let _ = reply(client, 0x07).await; // command not supported
            return Err(invalid("only CONNECT is supported"));
        }
        let target = match req[3] {
            1 => {
                let mut raw = [0u8; 4];
                client.read_exact(&mut raw).await?;
                let port = read_port(client).await?;
                Target::Ip(SocketAddr::from((std::net::Ipv4Addr::from(raw), port)))
            }
            4 => {
                let mut raw = [0u8; 16];
                client.read_exact(&mut raw).await?;
                let port = read_port(client).await?;
                Target::Ip(SocketAddr::from((std::net::Ipv6Addr::from(raw), port)))
            }
            3 => {
                let mut len = [0u8; 1];
                client.read_exact(&mut len).await?;
                let mut name = vec![0u8; len[0] as usize];
                client.read_exact(&mut name).await?;
                let port = read_port(client).await?;
                let name = String::from_utf8(name).map_err(|_| invalid("bad host name"))?;
                Target::Domain(name, port)
            }
            _ => {
                let _ = reply(client, 0x08).await; // address type not supported
                return Err(invalid("unsupported address type"));
            }
        };
        Ok(target)
    }

    async fn dial(&self, target: &Target) -> std::io::Result<TcpStream> {
        let addrs: Vec<SocketAddr> = match target {
            Target::Ip(addr) => vec![*addr],
            Target::Domain(host, port) => tokio::net::lookup_host((host.as_str(), *port))
                .await?
                .collect(),
        };
        let mut last = std::io::Error::new(std::io::ErrorKind::NotFound, "no address to try");
        for addr in addrs {
            match self.connect(addr).await {
                Ok(s) => return Ok(s),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    async fn connect(&self, addr: SocketAddr) -> std::io::Result<TcpStream> {
        let ipv4 = addr.is_ipv4();
        let socket = if ipv4 {
            TcpSocket::new_v4()?
        } else {
            TcpSocket::new_v6()?
        };
        let local = self.iface.address_for(ipv4);
        let bound = {
            let raw = SockRef::from(&socket);
            let option_ok = match bind_interface(&raw, &self.iface, ipv4) {
                Ok(()) => true,
                Err(e) => {
                    if !self.warned.swap(true, Ordering::Relaxed) {
                        tracing::warn!(
                            interface = %self.iface.name,
                            error = %e,
                            "cannot bind the socket to the interface; binding its address instead"
                        );
                    }
                    false
                }
            };
            let address_ok = match local {
                Some(ip) => raw.bind(&SocketAddr::new(ip, 0).into()).is_ok(),
                None => false,
            };
            option_ok || address_ok
        };
        // Neither the interface option nor a local address: the connection would leave through
        // the default route, which is not the network this worker was assigned to.
        if !bound {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AddrNotAvailable,
                format!("no way to send a socket out of {}", self.iface.name),
            ));
        }
        socket.connect(addr).await
    }
}

impl Drop for NetBridge {
    fn drop(&mut self) {
        self.shutdown.cancel();
    }
}

enum Target {
    Ip(SocketAddr),
    Domain(String, u16),
}

fn invalid(message: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message.to_string())
}

async fn read_port(client: &mut TcpStream) -> std::io::Result<u16> {
    let mut raw = [0u8; 2];
    client.read_exact(&mut raw).await?;
    Ok(u16::from_be_bytes(raw))
}

async fn reply(client: &mut TcpStream, code: u8) -> std::io::Result<()> {
    client.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await
}

/// Counts the bytes read from and written to a stream as they pass.
struct Counting<S> {
    inner: S,
    read: Arc<AtomicU64>,
    written: Arc<AtomicU64>,
}

impl<S> Counting<S> {
    fn new(inner: S, read: Arc<AtomicU64>, written: Arc<AtomicU64>) -> Self {
        Self {
            inner,
            read,
            written,
        }
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Counting<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let result = Pin::new(&mut self.inner).poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = &result {
            let n = buf.filled().len().saturating_sub(before);
            self.read.fetch_add(n as u64, Ordering::Relaxed);
        }
        result
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Counting<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write(cx, data);
        if let Poll::Ready(Ok(n)) = &result {
            self.written.fetch_add(*n as u64, Ordering::Relaxed);
        }
        result
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[std::io::IoSlice<'_>],
    ) -> Poll<std::io::Result<usize>> {
        let result = Pin::new(&mut self.inner).poll_write_vectored(cx, bufs);
        if let Poll::Ready(Ok(n)) = &result {
            self.written.fetch_add(*n as u64, Ordering::Relaxed);
        }
        result
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }
}

/// A test interface that connects from a given loopback address (no interface index).
#[cfg(test)]
pub(crate) fn loopback_interface(id: &str, address: IpAddr) -> NetworkInterface {
    NetworkInterface {
        id: id.into(),
        name: id.into(),
        display_name: id.into(),
        kind: super::NetworkKind::Other,
        index: 0,
        addresses: vec![super::NetworkAddress {
            address,
            prefix: Some(8),
        }],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::NetworkKind;
    use prism_testserver::{ServerConfig, TestServer};
    use reqwest::Proxy;

    fn proxy(bridge: &NetBridge) -> Proxy {
        let ProxyConfig::Socks5 {
            url,
            username,
            password,
        } = bridge.proxy()
        else {
            unreachable!()
        };
        Proxy::all(url)
            .unwrap()
            .basic_auth(username.as_deref().unwrap(), password.as_deref().unwrap())
    }

    #[tokio::test]
    async fn bridges_leave_from_their_own_address() {
        let server = TestServer::start(ServerConfig {
            bind: "127.0.0.1".parse().unwrap(),
            ..Default::default()
        })
        .await
        .unwrap();
        let one =
            NetBridge::start(loopback_interface("test-a", "127.0.0.1".parse().unwrap())).unwrap();
        let two =
            NetBridge::start(loopback_interface("test-b", "127.0.0.2".parse().unwrap())).unwrap();

        for bridge in [&one, &two] {
            let client = reqwest::Client::builder()
                .proxy(proxy(bridge))
                .build()
                .unwrap();
            let body = client
                .get(format!("{}/file/two.bin?size=64K", server.base_url()))
                .send()
                .await
                .unwrap()
                .bytes()
                .await
                .unwrap();
            assert_eq!(body.len(), 64 * 1024);
            assert!(bridge.down.load(Ordering::Relaxed) > 0);
        }
        let peers: Vec<_> = server
            .stats()
            .connections
            .iter()
            .map(|c| c.peer.ip().to_string())
            .collect();
        assert!(peers.contains(&"127.0.0.1".to_string()), "{peers:?}");
        assert!(peers.contains(&"127.0.0.2".to_string()), "{peers:?}");
        assert_eq!(one.view().kind, NetworkKind::Other);
        assert!(one.view().downloaded >= 64 * 1024);
    }

    #[tokio::test]
    async fn wrong_credentials_are_refused() {
        let bridge =
            NetBridge::start(loopback_interface("test-c", "127.0.0.1".parse().unwrap())).unwrap();
        let client = reqwest::Client::builder()
            .proxy(
                Proxy::all(format!("socks5h://127.0.0.1:{}", bridge.port))
                    .unwrap()
                    .basic_auth("prism", "wrong"),
            )
            .build()
            .unwrap();
        let result = client.get("http://127.0.0.1:9/x").send().await;
        assert!(result.is_err());
        assert_eq!(bridge.down.load(Ordering::Relaxed), 0);
    }
}
