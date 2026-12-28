//! The sending side: requests to other devices' servers.

use crate::identity::{Identity, fingerprint};
use crate::model::Device;
use crate::proto::*;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

pub(crate) fn build(id: &Identity) -> anyhow::Result<reqwest::Client> {
    let identity = reqwest::Identity::from_pem(id.pem_bundle().as_bytes())?;
    Ok(builder()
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
        .user_agent(concat!("Prism/", env!("CARGO_PKG_VERSION")))
}

/// A client that talks to one device only, the one with this fingerprint: anybody else's
/// connection ends before a single byte of a request (texts and file names travel in the first
/// one, GHSA-65fm-7m56-7r96).
pub(crate) fn pinned(id: &Identity, fingerprint: &str) -> anyhow::Result<reqwest::Client> {
    Ok(builder()
        .tls_backend_preconfigured(pinned_config(id, fingerprint)?)
        .build()?)
}

pub(crate) fn pinned_config(
    id: &Identity,
    fingerprint: &str,
) -> anyhow::Result<rustls::ClientConfig> {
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
    Ok(tls)
}

/// What [`OnlyThis`] says about another certificate, and the code the app shows for it.
const IDENTITY_CHANGED: &str = "identityChanged";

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

/// Check that the device is still accepting HTTPS on this cable. /info is
/// read-only and does not trigger another registration in the reverse direction.
pub(crate) async fn cable_info(
    client: &reqwest::Client,
    ip: IpAddr,
    port: u16,
) -> Option<DeviceInfo> {
    let r = client
        .get(format!("{}{API}/info", base(Scheme::Https, ip, port)))
        .timeout(Duration::from_millis(1800))
        .send()
        .await
        .ok()?;
    if !r.status().is_success()
        || r.url().host_str()? != ip.to_string()
        || r.url().port_or_known_default()? != port
    {
        return None;
    }
    let proven = server_fingerprint(&r)?;
    let info = r.json::<DeviceInfo>().await.ok()?;
    (info.fingerprint == proven && !proven.is_empty()).then_some(info)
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

/// Scoped to one selected endpoint. A broken cable never falls back to Wi-Fi.
#[derive(Clone)]
pub(crate) struct TransferClient {
    pub http: reqwest::Client,
    channel: Option<crate::duplex::Channel>,
}

impl TransferClient {
    pub fn new(inner: &crate::service::Inner, http: reqwest::Client, peer: &Device) -> Self {
        Self {
            http,
            channel: inner.st.lock().disc.links.for_device(peer),
        }
    }

    pub async fn send(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, String> {
        let Some(channel) = &self.channel else {
            return request.send().await.map_err(|e| net_error(&e));
        };
        let request = request.build().map_err(|e| net_error(&e))?;
        let limit = request.timeout().copied();
        let send = channel.send(request);
        if let Some(limit) = limit {
            tokio::time::timeout(limit, send)
                .await
                .map_err(|_| "timeout".to_string())?
        } else {
            send.await
        }
    }
}

/// Asks the device to take the files; waits while its user decides.
pub(crate) async fn prepare(
    client: &TransferClient,
    dev: &Device,
    req: &PrepareUploadRequest,
    pin: Option<&str>,
) -> Prepared {
    let mut b = client
        .http
        .post(url(dev, &format!("{API}/prepare-upload")))
        .json(req)
        .timeout(Duration::from_secs(15 * 60));
    if let Some(p) = pin {
        b = b.query(&[("pin", p)]);
    }
    let r = match client.send(b).await {
        Ok(r) => r,
        Err(e) => return Prepared::Failed(e),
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
    client: &TransferClient,
    dev: &Device,
    session: Option<&str>,
) -> Result<(), String> {
    let mut b = client.http.post(url(dev, &format!("{API}/cancel")));
    if let Some(s) = session {
        b = b.query(&[("sessionId", s)]);
    }
    client
        .send(b.timeout(Duration::from_secs(3)))
        .await
        .map(|_| ())
}
