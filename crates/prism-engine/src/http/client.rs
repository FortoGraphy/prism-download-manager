//! reqwest client construction (one client per worker, shared rustls configuration), and the
//! name ([`Identity`]) its requests go out under.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use reqwest::header::{self, HeaderMap, HeaderValue};
use reqwest::redirect::Policy;

use crate::config::OWN_USER_AGENT;
use crate::error::EngineError;
use crate::progress::Attempt;
use crate::request::{HttpPreference, ProxyConfig};

/// Maximum redirects followed.
pub(crate) const MAX_REDIRECTS: usize = 10;

/// Builds the base rustls configuration: aws-lc-rs provider + the OS trust store
/// (rustls-platform-verifier). Cloning it shares the TLS session cache, so workers of the same
/// download resume TLS sessions instead of doing full handshakes.
pub(crate) fn base_tls_config() -> Result<rustls::ClientConfig, String> {
    use rustls_platform_verifier::BuilderVerifierExt;
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_platform_verifier()
        .map_err(|e| e.to_string())
        .map(|b| b.with_no_client_auth())
}

/// Everything needed to build a client for a download.
#[derive(Clone)]
pub(crate) struct ClientSpec {
    pub proxy: ProxyConfig,
    pub http: HttpPreference,
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
    pub user_agent: String,
    pub tls: rustls::ClientConfig,
    /// Idle connections kept per host (1 for a segment worker's dedicated client).
    pub pool_max_idle: usize,
}

/// Whose name a request goes out under ([`Identity`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Name {
    /// The `User-Agent` the download was given: a browser's, with a link captured from one.
    Given,
    /// Prism itself ([`OWN_USER_AGENT`]).
    Prism,
}

/// The name a download's requests go out under, when there is a choice.
///
/// A link captured from a browser is asked for with the browser's `User-Agent`, but over
/// Prism's connections, which don't look like that browser's: their TLS and HTTP fingerprints
/// are a scripting library's. Servers that compare the two — Cloudflare's rules in front of
/// many video CDNs answer `403` to a browser's name over HTTP/1.1 from such a library — refuse
/// it, and let the same request through as Prism. So a request refused under the given name is
/// sent once more as Prism, and the download stays as Prism.
#[derive(Debug)]
pub(crate) struct Identity {
    /// Prism's name, when the given one is not already it.
    own: Option<HeaderValue>,
    /// The given name, as it goes on the wire.
    given: String,
    /// A request was refused under the given name: every request goes out as Prism.
    refused: AtomicBool,
    /// A request was answered under the given name. From then on a `403` means something else
    /// (an expired link, a connection limit), not the name.
    accepted: AtomicBool,
    /// Every answer is kept in `attempts` ([`Self::record`]).
    recording: AtomicBool,
    /// Each request's name and the status that came back, in order, while recording.
    attempts: Mutex<Vec<Attempt>>,
}

impl Identity {
    /// `user_agent` is what the client sends by default; a `User-Agent` among `headers` takes
    /// its place.
    pub(crate) fn new(headers: &HeaderMap, user_agent: &str) -> Self {
        let given = headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .unwrap_or(user_agent);
        Self {
            own: (given != OWN_USER_AGENT).then(|| HeaderValue::from_static(OWN_USER_AGENT)),
            given: given.to_string(),
            refused: AtomicBool::new(false),
            accepted: AtomicBool::new(false),
            recording: AtomicBool::new(false),
            attempts: Mutex::new(Vec::new()),
        }
    }

    /// Keeps every answer from now on, for an address that is tried and not downloaded.
    pub(crate) fn record(&self) {
        self.recording.store(true, Ordering::Release);
    }

    /// The answers so far, in order.
    pub(crate) fn attempts(&self) -> Vec<Attempt> {
        self.attempts.lock().expect("attempts lock").clone()
    }

    /// A request sent as `name` was answered with `status`.
    pub(crate) fn answered(&self, name: Name, status: u16) {
        if !self.recording.load(Ordering::Acquire) {
            return;
        }
        let user_agent = match name {
            Name::Given => self.given.clone(),
            Name::Prism => OWN_USER_AGENT.to_string(),
        };
        self.attempts
            .lock()
            .expect("attempts lock")
            .push(Attempt { user_agent, status });
    }

    /// The name a request sent now goes out under.
    pub(crate) fn name(&self) -> Name {
        if self.refused.load(Ordering::Acquire) {
            Name::Prism
        } else {
            Name::Given
        }
    }

    /// The `User-Agent` a request sent as `name` needs on top of the client's (`None`: none).
    pub(crate) fn user_agent(&self, name: Name) -> Option<&HeaderValue> {
        (name == Name::Prism).then_some(self.own.as_ref()).flatten()
    }

    /// A request sent as `name` was answered: the server has nothing against that name.
    pub(crate) fn accepted(&self, name: Name) {
        if name == Name::Given {
            self.accepted.store(true, Ordering::Release);
        }
    }

    /// Whether nothing has gone through under the given name yet, and Prism's is another one:
    /// a `403` now is that name's doing.
    fn given_untested(&self) -> bool {
        self.own.is_some() && !self.accepted.load(Ordering::Acquire)
    }

    /// A request sent as `name` came back `403 Forbidden`. `true` when it is to be sent again,
    /// as Prism: it went out under the given name, which the server refused. Every request from
    /// then on goes out as Prism.
    pub(crate) fn on_forbidden(&self, name: Name) -> bool {
        if self.own.is_none() || name != Name::Given {
            return false;
        }
        self.refused.store(true, Ordering::Release);
        true
    }

    /// [`Self::on_forbidden`] for a download whose link can expire: only while nothing went
    /// through under the given name. Once something did, a `403` is not the name's doing (the
    /// link expired, a connection limit) and the name stays.
    pub(crate) fn on_forbidden_while_untested(&self, name: Name) -> bool {
        self.given_untested() && self.on_forbidden(name)
    }
}

fn proxy_url(
    url: &str,
    username: &Option<String>,
    password: &Option<String>,
    socks: bool,
) -> Result<String, EngineError> {
    let invalid = |m: String| EngineError::InvalidUrl {
        message: format!("proxy: {m}"),
    };
    let with_scheme = if url.contains("://") {
        url.to_string()
    } else if socks {
        format!("socks5h://{url}")
    } else {
        format!("http://{url}")
    };
    let mut u = url::Url::parse(&with_scheme).map_err(|e| invalid(e.to_string()))?;
    // socks5:// would resolve DNS locally; socks5h:// lets the proxy resolve (no DNS leaks).
    if socks && u.scheme() == "socks5" {
        u = url::Url::parse(&with_scheme.replacen("socks5://", "socks5h://", 1))
            .map_err(|e| invalid(e.to_string()))?;
    }
    if let Some(user) = username {
        u.set_username(user)
            .map_err(|_| invalid("cannot set user name".into()))?;
        u.set_password(password.as_deref())
            .map_err(|_| invalid("cannot set password".into()))?;
    }
    Ok(u.to_string())
}

/// Builds a dedicated client. HTTP/1.1-only clients open exactly one connection per
/// concurrent request, which — with one client per worker — means one socket per worker,
/// reused across that worker's sequential range requests.
pub(crate) fn build_client(spec: &ClientSpec) -> Result<reqwest::Client, EngineError> {
    let mut tls = spec.tls.clone();
    tls.alpn_protocols = match spec.http {
        HttpPreference::Http1Only => vec![b"http/1.1".to_vec()],
        _ => vec![b"h2".to_vec(), b"http/1.1".to_vec()],
    };
    let mut b = reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .connect_timeout(spec.connect_timeout)
        .read_timeout(spec.read_timeout)
        .pool_max_idle_per_host(spec.pool_max_idle.max(1))
        .pool_idle_timeout(Duration::from_secs(90))
        .tcp_nodelay(true)
        .tcp_keepalive(Duration::from_secs(30))
        .redirect(Policy::limited(MAX_REDIRECTS))
        .referer(false)
        .user_agent(spec.user_agent.clone());
    b = match spec.http {
        HttpPreference::Http1Only => b.http1_only(),
        HttpPreference::Auto => b,
        HttpPreference::Http3Experimental => {
            #[cfg(feature = "http3")]
            {
                b.http3_prior_knowledge()
            }
            #[cfg(not(feature = "http3"))]
            {
                b
            }
        }
    };
    b = match &spec.proxy {
        ProxyConfig::None => b.no_proxy(),
        ProxyConfig::System => b,
        ProxyConfig::Http {
            url,
            username,
            password,
        } => {
            let p = reqwest::Proxy::all(proxy_url(url, &None, &None, false)?).map_err(|e| {
                EngineError::InvalidUrl {
                    message: format!("proxy: {e}"),
                }
            })?;
            let p = match username {
                Some(u) => p.basic_auth(u, password.as_deref().unwrap_or("")),
                None => p,
            };
            b.proxy(p)
        }
        ProxyConfig::Socks5 {
            url,
            username,
            password,
        } => b.proxy(
            reqwest::Proxy::all(proxy_url(url, username, password, true)?).map_err(|e| {
                EngineError::InvalidUrl {
                    message: format!("proxy: {e}"),
                }
            })?,
        ),
    };
    b.build()
        .map_err(|e| EngineError::network(format!("cannot create HTTP client: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_switches_to_prisms_own_once_refused() {
        let none = HeaderMap::new();
        // A browser's name given with the link: nothing to add while the server takes it.
        let browser = Identity::new(&none, "Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
        assert_eq!(browser.name(), Name::Given);
        assert!(browser.user_agent(Name::Given).is_none());
        assert!(browser.given_untested());
        // Answered under it: from then on a 403 is something else's doing (an expired link) ...
        browser.accepted(Name::Given);
        assert!(!browser.given_untested());
        assert!(!browser.on_forbidden_while_untested(Name::Given));
        assert_eq!(browser.name(), Name::Given);
        // ... for a download whose link expires. A stream has no such meaning for a 403.
        assert!(browser.on_forbidden(Name::Given));
        assert_eq!(browser.name(), Name::Prism);

        // Refused straight away: as Prism from then on.
        let browser = Identity::new(&none, "Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
        assert!(browser.on_forbidden_while_untested(Name::Given));
        assert_eq!(browser.name(), Name::Prism);
        assert_eq!(browser.user_agent(Name::Prism).unwrap(), OWN_USER_AGENT);
        // A request that went out under the given name before the switch is asked again too …
        assert!(browser.on_forbidden(Name::Given));
        // … Prism's own refused: nothing else to offer.
        assert!(!browser.on_forbidden(Name::Prism));
        assert!(!browser.on_forbidden_while_untested(Name::Prism));
        assert_eq!(browser.name(), Name::Prism);

        // Already Prism's own name (the request's, or a custom header's): there is no second one.
        let mut custom = HeaderMap::new();
        custom.insert(header::USER_AGENT, HeaderValue::from_static(OWN_USER_AGENT));
        for (headers, user_agent) in [(&none, OWN_USER_AGENT), (&custom, "Mozilla/5.0")] {
            let identity = Identity::new(headers, user_agent);
            assert_eq!(identity.name(), Name::Given);
            assert!(!identity.given_untested());
            assert!(!identity.on_forbidden(Name::Given));
            assert!(identity.user_agent(Name::Given).is_none());
        }
    }

    #[test]
    fn proxy_urls() {
        assert_eq!(
            proxy_url("proxy:3128", &None, &None, false).unwrap(),
            "http://proxy:3128/"
        );
        assert_eq!(
            proxy_url("socks5://h:1080", &None, &None, true).unwrap(),
            "socks5h://h:1080"
        );
        assert_eq!(
            proxy_url("h:1080", &Some("u".into()), &Some("p w".into()), true).unwrap(),
            "socks5h://u:p%20w@h:1080"
        );
        assert!(proxy_url("http://[bad", &None, &None, false).is_err());
    }

    #[test]
    fn clients_build_for_all_preferences() {
        let tls = base_tls_config().unwrap();
        for http in [
            HttpPreference::Http1Only,
            HttpPreference::Auto,
            HttpPreference::Http3Experimental,
        ] {
            for proxy in [
                ProxyConfig::None,
                ProxyConfig::System,
                ProxyConfig::Http {
                    url: "http://127.0.0.1:3128".into(),
                    username: Some("u".into()),
                    password: None,
                },
                ProxyConfig::Socks5 {
                    url: "127.0.0.1:1080".into(),
                    username: None,
                    password: None,
                },
            ] {
                let spec = ClientSpec {
                    proxy,
                    http,
                    connect_timeout: Duration::from_secs(5),
                    read_timeout: Duration::from_secs(5),
                    user_agent: "t".into(),
                    tls: tls.clone(),
                    pool_max_idle: 1,
                };
                build_client(&spec).unwrap();
            }
        }
    }
}
