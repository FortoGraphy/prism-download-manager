//! A site whose certificate isn't valid: it isn't a temporary fault.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use common::*;
use prism_engine::{EngineError, MediaRequest, Url};
use prism_testserver::ServerConfig;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig as TlsConfig;
use tokio_rustls::rustls::crypto::aws_lc_rs;
use tokio_rustls::rustls::pki_types::PrivatePkcs8KeyDer;

/// A server with a certificate it made itself.
struct Untrusted {
    url: String,
    /// How many times someone connected.
    asked: Arc<AtomicUsize>,
}

impl Untrusted {
    async fn start() -> Self {
        let made = rcgen::generate_simple_self_signed(["127.0.0.1".to_string()]).unwrap();
        let key = PrivatePkcs8KeyDer::from(made.signing_key.serialize_der());
        let tls = TlsConfig::builder_with_provider(Arc::new(aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![made.cert.der().clone()], key.into())
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(tls));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("https://{}/a.bin", listener.local_addr().unwrap());
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                count.fetch_add(1, Ordering::SeqCst);
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    if let Ok(mut s) = acceptor.accept(socket).await {
                        let mut buf = [0u8; 4096];
                        let _ = s.read(&mut buf).await;
                        let _ = s
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nx")
                            .await;
                    }
                });
            }
        });
        Self { url, asked }
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_download_from_a_site_with_a_bad_certificate_ends_soon() {
    let site = Untrusted::start().await;
    let engine = engine();
    let dir = tempfile::tempdir().unwrap();
    let mut req = request(&site.url, dir.path(), 8);
    req.max_retries = Some(20);
    let begun = Instant::now();
    let h = engine.start(req.clone(), None, vec![]);
    let e = wait(&h, 30).await.unwrap_err();
    assert!(e.is_certificate(), "{e}");
    assert!(e.user_message().contains("invalid peer certificate"));
    assert!(begun.elapsed() < Duration::from_secs(10));
    assert_eq!(site.asked(), 3);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

    // "What's inside" too.
    let e = engine
        .remote_file(&req)
        .unwrap()
        .read(0, 10)
        .await
        .unwrap_err();
    assert!(e.is_certificate(), "{e}");
    assert_eq!(site.asked(), 6);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stream_from_a_site_with_a_bad_certificate_ends_soon() {
    let site = Untrusted::start().await;
    let srv = server(ServerConfig::default()).await;
    srv.put_blob("0.ts", vec![0x47; 1000], "video/mp2t");
    let list = |segments: &[&str]| {
        let mut m = String::from("#EXTM3U\n#EXT-X-TARGETDURATION:4\n");
        for s in segments {
            m += &format!("#EXTINF:4,\n{s}\n");
        }
        m + "#EXT-X-ENDLIST\n"
    };
    let engine = engine();
    let good = srv.url("/blob/0.ts");
    // With nothing downloaded yet it is asked three times. Once the stream runs, a wrong
    // certificate is more likely a Wi-Fi with a sign-in page: there it is as patient as with any
    // other fault.
    for (n, segments, times) in [
        (0, vec![site.url.as_str()], 3),
        (1, vec![good.as_str(), site.url.as_str()], 5),
    ] {
        let name = format!("{n}.m3u8");
        srv.put_blob(
            &name,
            list(&segments).into_bytes(),
            "application/vnd.apple.mpegurl",
        );
        let dir = tempfile::tempdir().unwrap();
        let url = Url::parse(&srv.url(&format!("/blob/{name}"))).unwrap();
        let mut req = MediaRequest::new(url, dir.path());
        req.connections = 1;
        req.max_retries = Some(4);
        req.remux = false;
        let before = site.asked();
        let h = engine.start_media(req, None, vec![]);
        let e = wait(&h, 60).await.unwrap_err();
        assert!(matches!(e, EngineError::Network { .. }) && e.is_certificate());
        assert_eq!(site.asked() - before, times, "list {n}");
    }
}
