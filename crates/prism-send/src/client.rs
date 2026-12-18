//! The sending side: requests to other devices' servers.

use crate::identity::{Identity, fingerprint};
use crate::model::Device;
use crate::proto::*;
use std::net::IpAddr;
use std::time::Duration;

pub(crate) fn build(id: &Identity) -> anyhow::Result<reqwest::Client> {
    let identity = reqwest::Identity::from_pem(id.pem_bundle().as_bytes())?;
    Ok(reqwest::Client::builder()
        // Devices on the same network: never through a proxy.
        .no_proxy()
        // Every device has its own self-signed certificate; who it is is checked by fingerprint.
        .danger_accept_invalid_certs(true)
        .tls_info(true)
        .identity(identity)
        .http1_only()
        .connect_timeout(Duration::from_secs(4))
        .pool_idle_timeout(Duration::from_secs(20))
        .tcp_nodelay(true)
        .user_agent(concat!("Prism/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

fn base(scheme: Scheme, ip: IpAddr, port: u16) -> String {
    match ip {
        IpAddr::V6(v6) => format!("{}://[{v6}]:{port}", scheme.as_str()),
        IpAddr::V4(v4) => format!("{}://{v4}:{port}", scheme.as_str()),
    }
}

pub(crate) fn url(dev: &Device, path: &str) -> String {
    let scheme = if dev.https {
        Scheme::Https
    } else {
        Scheme::Http
    };
    let ip: IpAddr = dev.ip.parse().unwrap_or(IpAddr::from([127, 0, 0, 1]));
    format!("{}{path}", base(scheme, ip, dev.port))
}

/// The fingerprint of the certificate the server showed.
fn server_fingerprint(r: &reqwest::Response) -> Option<String> {
    r.extensions()
        .get::<reqwest::tls::TlsInfo>()
        .and_then(|i| i.peer_certificate())
        .map(fingerprint)
}

/// A code for what went wrong on the way.
pub(crate) fn net_error(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "timeout".into()
    } else if e.is_connect() {
        "unreachable".into()
    } else {
        "connectionLost".into()
    }
}

/// Introduces us to a device and learns who it is (and, over HTTPS, its proven fingerprint).
pub(crate) async fn register(
    client: &reqwest::Client,
    scheme: Scheme,
    ip: IpAddr,
    port: u16,
    our: &DeviceInfo,
) -> Result<(DeviceInfo, Option<String>), String> {
    let r = client
        .post(format!("{}{API}/register", base(scheme, ip, port)))
        .json(our)
        .timeout(Duration::from_secs(4))
        .send()
        .await
        .map_err(|e| net_error(&e))?;
    if !r.status().is_success() {
        return Err("notCompatible".into());
    }
    let fp = server_fingerprint(&r);
    let info = r
        .json::<DeviceInfo>()
        .await
        .map_err(|_| "notCompatible".to_string())?;
    Ok((info, fp))
}

/// The same, quick, for scanning many addresses.
pub(crate) async fn probe(
    client: &reqwest::Client,
    scheme: Scheme,
    ip: IpAddr,
    port: u16,
    our: &DeviceInfo,
) -> Option<(DeviceInfo, Option<String>)> {
    let r = client
        .post(format!("{}{API}/register", base(scheme, ip, port)))
        .json(our)
        .timeout(Duration::from_millis(1500))
        .send()
        .await
        .ok()?;
    if !r.status().is_success() {
        return None;
    }
    let fp = server_fingerprint(&r);
    Some((r.json::<DeviceInfo>().await.ok()?, fp))
}

pub(crate) enum Prepared {
    Accepted(PrepareUploadResponse),
    /// Nothing more to send (a message was shown, or nothing was chosen).
    Finished,
    PinRequired,
    Declined,
    Busy,
    TooMany,
    Failed(String),
}

/// Asks the device to take the files; waits while its user decides.
pub(crate) async fn prepare(
    client: &reqwest::Client,
    dev: &Device,
    req: &PrepareUploadRequest,
    pin: Option<&str>,
) -> Prepared {
    let mut b = client
        .post(url(dev, &format!("{API}/prepare-upload")))
        .json(req)
        .timeout(Duration::from_secs(15 * 60));
    if let Some(p) = pin {
        b = b.query(&[("pin", p)]);
    }
    let r = match b.send().await {
        Ok(r) => r,
        Err(e) => return Prepared::Failed(net_error(&e)),
    };
    if dev.https
        && !dev.fingerprint.is_empty()
        && dev.verified
        && let Some(fp) = server_fingerprint(&r)
        && fp != dev.fingerprint
    {
        return Prepared::Failed("identityChanged".into());
    }
    match r.status().as_u16() {
        200 => match r.json::<PrepareUploadResponse>().await {
            Ok(p) => Prepared::Accepted(p),
            Err(_) => Prepared::Failed("notCompatible".into()),
        },
        204 => Prepared::Finished,
        401 => Prepared::PinRequired,
        403 => Prepared::Declined,
        409 => Prepared::Busy,
        429 => Prepared::TooMany,
        _ => Prepared::Failed("otherDeviceError".into()),
    }
}

/// Tells the device the session is over (no session yet: the question we asked is withdrawn).
pub(crate) async fn cancel(
    client: &reqwest::Client,
    dev: &Device,
    session: Option<&str>,
) -> Result<(), String> {
    let mut b = client.post(url(dev, &format!("{API}/cancel")));
    if let Some(s) = session {
        b = b.query(&[("sessionId", s)]);
    }
    b.timeout(Duration::from_secs(3))
        .send()
        .await
        .map(|_| ())
        .map_err(|e| net_error(&e))
}
