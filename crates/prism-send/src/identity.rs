//! This device's HTTPS certificate. It is self-signed and kept in Prism's data folder, so the
//! fingerprint other devices know us by (SHA-256 of the certificate) stays the same.

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Clone)]
pub struct Identity {
    pub cert_pem: String,
    pub key_pem: String,
    pub cert_der: Vec<u8>,
    pub key_der: Vec<u8>,
    /// Upper-case hex SHA-256 of the certificate (DER), the protocol's fingerprint.
    pub fingerprint: String,
}

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity")
            .field("fingerprint", &self.fingerprint)
            .finish()
    }
}

/// Upper-case hex SHA-256 of a certificate.
pub fn fingerprint(cert_der: &[u8]) -> String {
    hex::encode_upper(Sha256::digest(cert_der))
}

const FILE: &str = "identity.pem";

impl Identity {
    /// A new key and certificate.
    pub fn generate() -> Result<Self> {
        let key = rcgen::KeyPair::generate().context("key")?;
        let mut params =
            rcgen::CertificateParams::new(Vec::<String>::new()).context("certificate")?;
        params.distinguished_name = rcgen::DistinguishedName::new();
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, "Prism Send");
        params
            .distinguished_name
            .push(rcgen::DnType::OrganizationName, "Prism");
        params.not_before = rcgen::date_time_ymd(2025, 1, 1);
        params.not_after = rcgen::date_time_ymd(2055, 1, 1);
        let cert = params
            .self_signed(&key)
            .context("self-signed certificate")?;
        let cert_der = cert.der().to_vec();
        Ok(Self {
            cert_pem: cert.pem(),
            key_pem: key.serialize_pem(),
            fingerprint: fingerprint(&cert_der),
            cert_der,
            key_der: key.serialize_der(),
        })
    }

    /// The identity saved in `dir`, or a new one saved there.
    pub fn load_or_create(dir: &Path) -> Result<Self> {
        use std::io::ErrorKind::{InvalidData, NotFound};
        let path = dir.join(FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => match Self::from_pem(&text) {
                Ok(id) => return Ok(id),
                Err(e) => tracing::warn!("send identity unreadable, making a new one: {e:#}"),
            },
            Err(e) if matches!(e.kind(), NotFound | InvalidData) => {}
            Err(e) => {
                // It's there and may be readable the next time (another program holds it, or the
                // phone wasn't unlocked yet). Replaced, it would make this device a stranger to
                // everybody who trusts it.
                tracing::warn!("send identity can't be read now, another one for this run: {e}");
                return Self::generate();
            }
        }
        let id = Self::generate()?;
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        let tmp = dir.join(format!("{FILE}.tmp"));
        std::fs::write(&tmp, format!("{}{}", id.cert_pem, id.key_pem)).context("write identity")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, &path).context("save identity")?;
        Ok(id)
    }

    fn from_pem(text: &str) -> Result<Self> {
        let block = |label: &str| -> Option<String> {
            let begin = format!("-----BEGIN {label}-----");
            let end = format!("-----END {label}-----");
            let start = text.find(&begin)?;
            let stop = text[start..].find(&end)? + start + end.len();
            Some(format!("{}\n", &text[start..stop]))
        };
        let cert_pem = block("CERTIFICATE").context("no certificate")?;
        let key_pem = block("PRIVATE KEY").context("no key")?;
        let key = rcgen::KeyPair::from_pem(&key_pem).context("key")?;
        let cert_der = pem_body(&cert_pem).context("certificate")?;
        Ok(Self {
            fingerprint: fingerprint(&cert_der),
            cert_der,
            key_der: key.serialize_der(),
            cert_pem,
            key_pem,
        })
    }

    /// PEM of the certificate followed by the key (for the HTTPS client).
    pub fn pem_bundle(&self) -> String {
        format!("{}{}", self.cert_pem, self.key_pem)
    }
}

/// The DER bytes of a single PEM block.
fn pem_body(pem: &str) -> Option<Vec<u8>> {
    let b64: String = pem
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .collect::<Vec<_>>()
        .join("");
    base64_decode(b64.trim())
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => (c - b'A') as u32,
            b'a'..=b'z' => (c - b'a' + 26) as u32,
            b'0'..=b'9' => (c - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        })
    }
    let bytes: Vec<u8> = s
        .bytes()
        .filter(|c| !c.is_ascii_whitespace() && *c != b'=')
        .collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut acc = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            acc |= val(c)? << (18 - 6 * i);
        }
        out.push((acc >> 16) as u8);
        if chunk.len() > 2 {
            out.push((acc >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(acc as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_same_fingerprint_across_starts() {
        let dir = tempfile::tempdir().unwrap();
        let a = Identity::load_or_create(dir.path()).unwrap();
        let b = Identity::load_or_create(dir.path()).unwrap();
        assert_eq!(a.fingerprint, b.fingerprint);
        assert_eq!(a.cert_der, b.cert_der);
        assert_eq!(a.fingerprint.len(), 64);
        assert!(
            a.fingerprint
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase())
        );
    }

    #[test]
    fn replaces_a_damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), "nonsense").unwrap();
        let a = Identity::load_or_create(dir.path()).unwrap();
        assert_eq!(fingerprint(&a.cert_der), a.fingerprint);
    }

    /// (A folder can't be read as a file, on any system.)
    #[test]
    fn an_identity_that_cannot_be_read_now_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(FILE)).unwrap();
        let a = Identity::load_or_create(dir.path()).unwrap();
        assert_eq!(fingerprint(&a.cert_der), a.fingerprint);
        assert!(dir.path().join(FILE).is_dir());
    }

    #[test]
    fn decodes_base64() {
        assert_eq!(base64_decode("aGVsbG8=").unwrap(), b"hello");
        assert_eq!(base64_decode("aGk=").unwrap(), b"hi");
        assert!(base64_decode("a$").is_none());
    }
}
