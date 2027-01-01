//! A network between two devices that fails on demand: a relay on 127.0.0.1. The examples and
//! this crate's tests use it.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

/// What happens to the connections. The caller is who opened one, the other end who took it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Net {
    Ok,
    /// They all end, and new ones do at once.
    Cut,
    /// Nothing passes any more and nobody is told, as when a phone walks out of the Wi-Fi.
    Hang,
    /// The open ones end for the caller only: the other end keeps waiting for the rest. New
    /// ones work.
    HalfOpen,
    /// What the open ones ask for arrives, and they end instead of answering. New ones work.
    LoseAnswers,
}

impl Net {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "ok" => Self::Ok,
            "cut" => Self::Cut,
            "hang" => Self::Hang,
            "half-open" => Self::HalfOpen,
            "lose-answers" => Self::LoseAnswers,
            _ => return None,
        })
    }
}

/// The state of all cables of one network.
#[derive(Clone)]
pub struct Network(Arc<Shared>);

struct Shared {
    /// The last change and its number: a connection cares only about those made while it's open.
    now: watch::Sender<(u64, Net)>,
    /// Bytes that got through, both ways.
    passed: AtomicU64,
    /// Bytes per second for each connection; 0 = no limit.
    rate: AtomicU64,
}

impl Default for Network {
    fn default() -> Self {
        Self(Arc::new(Shared {
            now: watch::Sender::new((0, Net::Ok)),
            passed: AtomicU64::new(0),
            rate: AtomicU64::new(0),
        }))
    }
}

impl Network {
    pub fn set(&self, net: Net) {
        self.0.now.send_modify(|n| *n = (n.0 + 1, net));
    }

    /// The same once `bytes` more got through.
    pub fn set_after(&self, bytes: u64, net: Net) {
        let (me, until) = (self.clone(), self.passed() + bytes);
        tokio::spawn(async move {
            while me.passed() < until {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            me.set(net);
        });
    }

    pub fn passed(&self) -> u64 {
        self.0.passed.load(Ordering::Relaxed)
    }

    pub fn slow(&self, bytes_per_second: u64) {
        self.0.rate.store(bytes_per_second, Ordering::Relaxed);
    }

    /// Lays a cable from `port` (0 = any) on 127.0.0.1 to `to`; returns the port.
    pub async fn cable(&self, port: u16, to: SocketAddr) -> std::io::Result<u16> {
        let l = TcpListener::bind(("127.0.0.1", port)).await?;
        let port = l.local_addr()?.port();
        let me = self.0.clone();
        tokio::spawn(async move {
            loop {
                let Ok((caller, _)) = l.accept().await else {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                };
                tokio::spawn(connection(me.clone(), caller, to));
            }
        });
        Ok(port)
    }
}

/// The connection ends without a word more, like a broken one does.
fn reset(s: TcpStream) {
    let _ = socket2::SockRef::from(&s).set_linger(Some(Duration::ZERO));
}

async fn connection(net: Arc<Shared>, mut caller: TcpStream, to: SocketAddr) {
    let mut now = net.now.subscribe();
    let began = now.borrow().0;
    if now.borrow().1 == Net::Cut {
        return reset(caller);
    }
    let Ok(mut other) = TcpStream::connect(to).await else {
        return reset(caller);
    };
    let _ = (caller.set_nodelay(true), other.set_nodelay(true));
    let ended = {
        let (from_caller, to_caller) = caller.split();
        let (from_other, to_other) = other.split();
        let both = async {
            tokio::try_join!(
                pump(&net, began, from_caller, to_other, false),
                pump(&net, began, from_other, to_caller, true),
            )
        };
        tokio::select! {
            r = both => r.is_err().then_some(Net::Cut),
            r = now.wait_for(|n| n.1 == Net::Cut || (n.0 > began && n.1 == Net::HalfOpen)) => {
                r.ok().map(|n| n.1)
            }
        }
    };
    match ended {
        Some(Net::HalfOpen) => {
            reset(caller);
            // Held until the network fails altogether; nothing is read from it.
            let _ = now.wait_for(|n| n.1 == Net::Cut).await;
            reset(other);
        }
        Some(_) => {
            reset(caller);
            reset(other);
        }
        None => {}
    }
}

/// An answer was lost.
struct Lost;

/// Carries one direction.
async fn pump(
    net: &Shared,
    began: u64,
    mut from: impl AsyncReadExt + Unpin,
    mut to: impl AsyncWriteExt + Unpin,
    answers: bool,
) -> Result<(), Lost> {
    let mut now = net.now.subscribe();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let _ = now.wait_for(|n| n.1 != Net::Hang).await;
        let rate = net.rate.load(Ordering::Relaxed);
        let most = match rate {
            0 => buf.len(),
            r => (r as usize / 20).clamp(1, buf.len()),
        };
        let n = match from.read(&mut buf[..most]).await {
            Ok(n) if n > 0 => n,
            _ => {
                let _ = to.shutdown().await;
                return Ok(());
            }
        };
        let _ = now.wait_for(|n| n.1 != Net::Hang).await;
        let (change, what) = *now.borrow();
        if answers && what == Net::LoseAnswers && change > began {
            return Err(Lost);
        }
        if to.write_all(&buf[..n]).await.is_err() {
            return Ok(());
        }
        net.passed.fetch_add(n as u64, Ordering::Relaxed);
        if rate > 0 {
            tokio::time::sleep(Duration::from_secs_f64(n as f64 / rate as f64)).await;
        }
    }
}
