//! The sending side: requests to other devices' servers.

use crate::identity::{Identity, fingerprint};
use crate::model::Device;
use crate::proto::*;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

pub(crate) fn build(id: &Identity) -> anyhow::Result<reqwest::Client> {
    anybody(id, builder())
}

/// The one for sending to `dev`. A device known by its certificate: nothing goes to anybody else
/// at its address.
pub(crate) fn to(id: &Identity, dev: &Device) -> anyhow::Result<reqwest::Client> {
    to_with(id, dev, builder())
}

/// The same with a new connection for every request: after a break of the network the ones it
/// already had may be dead too, and nobody says so.
pub(crate) fn to_anew(id: &Identity, dev: &Device) -> anyhow::Result<reqwest::Client> {
    to_with(id, dev, builder().pool_max_idle_per_host(0))
}

fn to_with(
    id: &Identity,
    dev: &Device,
    with: reqwest::ClientBuilder,
) -> anyhow::Result<reqwest::Client> {
    if dev.https && dev.verified {
        pinned(id, &dev.fingerprint, with)
    } else {
        anybody(id, with)
    }
}

fn anybody(id: &Identity, with: reqwest::ClientBuilder) -> anyhow::Result<reqwest::Client> {
    let identity = reqwest::Identity::from_pem(id.pem_bundle().as_bytes())?;
    Ok(with
        // Every device has its own self-signed certificate; who it is is checked by fingerprint.
        .danger_accept_invalid_certs(true)
        .identity(identity)
        .build()?)
}

fn builder() -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        // Devices on the same network: never through a proxy.
        .no_proxy()
        .tls_info(true)
        .http1_only()
        .connect_timeout(Duration::from_secs(4))
        .pool_idle_timeout(Duration::from_secs(20))
        .tcp_nodelay(true)
        // The network is gone and nobody says so: without this an answer would be waited for
        // forever.
        .tcp_keepalive(Duration::from_secs(15))
        .tcp_keepalive_interval(Duration::from_secs(5))
        .tcp_keepalive_retries(4)
        .user_agent(concat!("Prism/", env!("CARGO_PKG_VERSION")))
}

/// A client that talks to one device only, the one with this fingerprint: anybody else's
/// connection ends before a single byte of a request (texts and file names travel in the first
/// one, GHSA-65fm-7m56-7r96).
fn pinned(
    id: &Identity,
    fingerprint: &str,
    with: reqwest::ClientBuilder,
) -> anyhow::Result<reqwest::Client> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cert = rustls::pki_types::CertificateDer::from(id.cert_der.clone());
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(id.key_der.clone().into());
    let tls = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(OnlyThis {
            fingerprint: fingerprint.to_string(),
            provider,
        }))
        .with_client_auth_cert(vec![cert], key)?;
    Ok(with.tls_backend_preconfigured(tls).build()?)
}

/// What [`OnlyThis`] says about another certificate, and the code the app shows for it.
pub(crate) const IDENTITY_CHANGED: &str = "identityChanged";

/// Accepts the one certificate with this fingerprint, proven by its key.
#[derive(Debug)]
struct OnlyThis {
    fingerprint: String,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl rustls::client::danger::ServerCertVerifier for OnlyThis {
    fn verify_server_cert(
        &self,
        end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        if fingerprint(end_entity) == self.fingerprint {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(IDENTITY_CHANGED.into()))
        }
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Whether the connection ended because another device answered ([`OnlyThis`]).
fn another_device(e: &reqwest::Error) -> bool {
    let mut next: Option<&dyn std::error::Error> = Some(e);
    while let Some(e) = next {
        if e.to_string().contains(IDENTITY_CHANGED) {
            return true;
        }
        next = e.source();
    }
    false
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

/// Whether the device is there but nobody listens on its port.
pub(crate) fn refused(e: &reqwest::Error) -> bool {
    let mut next: Option<&dyn std::error::Error> = Some(e);
    while let Some(e) = next {
        if let Some(e) = e.downcast_ref::<std::io::Error>()
            && e.kind() == std::io::ErrorKind::ConnectionRefused
        {
            return true;
        }
        next = e.source();
    }
    false
}

/// A code for what went wrong on the way.
pub(crate) fn net_error(e: &reqwest::Error) -> String {
    if another_device(e) {
        IDENTITY_CHANGED.into()
    } else if e.is_timeout() {
        "timeout".into()
    } else if e.is_connect() {
        "unreachable".into()
    } else {
        "connectionLost".into()
    }
}

/// A device's answer, read no further than `limit`: a hostile one never ends.
async fn answer<T: serde::de::DeserializeOwned>(
    mut r: reqwest::Response,
    limit: usize,
) -> Option<T> {
    let mut got = Vec::new();
    while let Some(chunk) = r.chunk().await.ok()? {
        if got.len() + chunk.len() > limit {
            return None;
        }
        got.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&got).ok()
}

/// What a device says about an answer that isn't a yes.
pub(crate) async fn message(r: reqwest::Response) -> Option<String> {
    let said: serde_json::Value = answer(r, 4096).await?;
    Some(said.get("message")?.as_str()?.to_string())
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
    let info = answer(r, INTRODUCTION_MAX).await.ok_or("notCompatible")?;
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
    Some((answer(r, INTRODUCTION_MAX).await?, fp))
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
        return Prepared::Failed(IDENTITY_CHANGED.into());
    }
    match r.status().as_u16() {
        // An id and a token for each file.
        200 => match answer(r, INTRODUCTION_MAX + 1024 * req.files.len()).await {
            Some(p) => Prepared::Accepted(p),
            None => Prepared::Failed("notCompatible".into()),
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
/// `unsent`: nobody cancelled, the files left just can't be sent. Only another Prism knows the
/// difference.
pub(crate) async fn cancel(
    client: &reqwest::Client,
    dev: &Device,
    session: Option<&str>,
    unsent: bool,
) -> Result<(), String> {
    let mut b = client.post(url(dev, &format!("{API}/cancel")));
    if let Some(s) = session {
        b = b.query(&[("sessionId", s)]);
    }
    if unsent {
        b = b.query(&[("unsent", "true")]);
    }
    b.timeout(Duration::from_secs(3))
        .send()
        .await
        .map(|_| ())
        .map_err(|e| net_error(&e))
}
