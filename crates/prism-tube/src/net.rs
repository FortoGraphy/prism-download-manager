//! One request at a time, with a time limit, a size limit and one of our errors.
//!
//! YouTube's answers are a megabyte of JSON that packs to 50 KB, so they are asked for packed.
//! The unpacking is done here: reqwest's own `gzip` feature would turn it on for the whole app
//! (see `Cargo.toml`).

use crate::error::{Result, TubeError};
use futures_util::stream::{FuturesUnordered, StreamExt};
use reqwest::header::{ACCEPT_ENCODING, HeaderValue};
use reqwest::{Client, Request, Response, StatusCode, Url};
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// The longest any request may take, from the first byte sent to the last one received.
pub(crate) const TIME_LIMIT: Duration = Duration::from_secs(20);

/// Far above the largest real page (2.5 MB for a genre of YouTube Music).
pub(crate) const PAGE: usize = 12 * 1024 * 1024;
/// A channel's Atom feed has tens of kilobytes, most of them descriptions.
pub(crate) const FEED: usize = 2 * 1024 * 1024;
/// Suggested words, or the marked parts of videos with a similar hash.
pub(crate) const SMALL: usize = 1024 * 1024;

/// When nothing arrives for this long, the same request goes out once more. Mobile networks lose
/// a connection now and then without anyone noticing, and a new one answers in half a second.
pub(crate) const STALL: Duration = Duration::from_secs(4);

/// How many times one request may go out in all.
const ATTEMPTS: usize = 3;

/// Why one attempt failed.
enum Failure {
    /// The server answered, and asking again would change nothing.
    Final(TubeError),
    /// The connection broke or never came to life, another one may work.
    Broken(TubeError),
    /// No network at all. Asking again would only take longer to say so.
    Offline,
}

/// An HTTP client set up for Prism Tube, to which the app adds its proxy. HTTP/1.1 has a
/// connection for each request: when one stops moving, the others don't wait with it. Any other
/// client works too, only slower on a bad network.
pub fn http_builder() -> reqwest::ClientBuilder {
    Client::builder()
        .http1_only()
        .connect_timeout(Duration::from_secs(10))
        .pool_idle_timeout(Duration::from_secs(60))
}

/// `most`: bytes of the unpacked answer.
pub(crate) async fn fetch(
    http: &Client,
    mut request: Request,
    most: usize,
    limit: Duration,
    stall: Duration,
) -> Result<Vec<u8>> {
    request
        .headers_mut()
        .insert(ACCEPT_ENCODING, HeaderValue::from_static("gzip"));
    let arrived = AtomicUsize::new(0);
    // All requests here only read, so sending one again does no harm.
    let attempt = || {
        let request = request.try_clone();
        async {
            // Only a streamed body can't be copied, and there is none here.
            let request = request.ok_or(Failure::Final(TubeError::Changed))?;
            once(http, request, most, &arrived).await
        }
    };
    tokio::time::timeout(limit, async {
        let mut left = ATTEMPTS - 1;
        // A silent attempt may still wake up, so it goes on and the fastest one wins.
        let mut running = FuturesUnordered::from_iter([attempt()]);
        loop {
            let before = arrived.load(Ordering::Relaxed);
            tokio::select! {
                Some(answer) = running.next() => {
                    let error = match answer {
                        Ok(data) => return Ok(data),
                        Err(Failure::Final(e)) => return Err(e),
                        Err(Failure::Broken(_)) if left > 0 => {
                            left -= 1;
                            running.push(attempt());
                            continue;
                        }
                        Err(Failure::Broken(e)) => e,
                        Err(Failure::Offline) => TubeError::Offline,
                    };
                    if running.is_empty() {
                        return Err(error);
                    }
                }
                () = tokio::time::sleep(stall), if left > 0 => {
                    if arrived.load(Ordering::Relaxed) == before {
                        left -= 1;
                        running.push(attempt());
                    }
                }
            }
        }
    })
    .await
    .map_err(|_| TubeError::Timeout)?
}

async fn once(
    http: &Client,
    request: Request,
    most: usize,
    arrived: &AtomicUsize,
) -> std::result::Result<Vec<u8>, Failure> {
    let response = http.execute(request).await.map_err(lost)?;
    arrived.fetch_add(1, Ordering::Relaxed);
    check(response.status(), response.url()).map_err(Failure::Final)?;
    let data = body(response, most, arrived).await?;
    unpack(data, most).map_err(Failure::Final)
}

async fn body(
    mut response: Response,
    most: usize,
    arrived: &AtomicUsize,
) -> std::result::Result<Vec<u8>, Failure> {
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(lost)? {
        arrived.fetch_add(1, Ordering::Relaxed);
        if data.len() + chunk.len() > most {
            return Err(Failure::Final(TubeError::Changed));
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

fn unpack(data: Vec<u8>, most: usize) -> Result<Vec<u8>> {
    // By the content, not the header: a client that unpacks by itself has removed neither.
    if !data.starts_with(&[0x1f, 0x8b]) {
        return Ok(data);
    }
    let mut plain = Vec::new();
    flate2::read::MultiGzDecoder::new(data.as_slice())
        .take(most as u64 + 1)
        .read_to_end(&mut plain)
        .map_err(|_| TubeError::Changed)?;
    if plain.len() > most {
        return Err(TubeError::Changed);
    }
    Ok(plain)
}

fn check(status: StatusCode, url: &Url) -> Result<()> {
    // Google's bot check and the consent page answer in place of the page asked for.
    let host = url.host_str().unwrap_or_default();
    if url.path().starts_with("/sorry") || host.starts_with("consent.") {
        return Err(TubeError::Blocked);
    }
    match status.as_u16() {
        200..=299 => Ok(()),
        403 | 429 => Err(TubeError::Blocked),
        404 | 410 => Err(TubeError::NotFound),
        status @ 500.. => Err(TubeError::Server { status }),
        _ => Err(TubeError::Changed),
    }
}

fn lost(e: reqwest::Error) -> Failure {
    let failure = if e.is_timeout() {
        Failure::Broken(TubeError::Timeout)
    } else if e.is_connect() {
        Failure::Offline
    } else {
        Failure::Broken(TubeError::Offline)
    };
    // Without the address: it holds what people search for.
    tracing::debug!("Prism Tube request failed: {}", e.without_url());
    failure
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// A server that gives every connection the same answer.
    async fn server(answer: Vec<u8>) -> Url {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let answer = answer.clone();
                tokio::spawn(async move {
                    let mut request = [0u8; 4096];
                    let _ = socket.read(&mut request).await;
                    let _ = socket.write_all(&answer).await;
                    if answer.is_empty() {
                        tokio::time::sleep(Duration::from_secs(60)).await;
                    }
                });
            }
        });
        url.parse().unwrap()
    }

    fn answer(status: &str, headers: &str, body: &[u8]) -> Vec<u8> {
        let mut out = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
            body.len()
        )
        .into_bytes();
        out.extend_from_slice(body);
        out
    }

    async fn get(url: Url) -> Result<Vec<u8>> {
        get_within(url, Duration::from_secs(10)).await
    }

    async fn get_within(url: Url, limit: Duration) -> Result<Vec<u8>> {
        let http = Client::builder().no_proxy().build().unwrap();
        let request = Request::new(reqwest::Method::GET, url);
        fetch(&http, request, SMALL, limit, Duration::from_millis(200)).await
    }

    #[tokio::test]
    async fn packed_and_plain_answers() {
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gzip.write_all(b"hello").unwrap();
        let packed = gzip.finish().unwrap();
        let url = server(answer("200 OK", "Content-Encoding: gzip\r\n", &packed)).await;
        assert_eq!(get(url).await.unwrap(), b"hello");
        let url = server(answer("200 OK", "", b"plain")).await;
        assert_eq!(get(url).await.unwrap(), b"plain");
        // Cut in the middle.
        let url = server(answer("200 OK", "", &packed[..12])).await;
        assert_eq!(get(url).await, Err(TubeError::Changed));
    }

    #[tokio::test]
    async fn every_failure_has_its_error() {
        for (status, error) in [
            ("404 Not Found", TubeError::NotFound),
            ("429 Too Many Requests", TubeError::Blocked),
            ("403 Forbidden", TubeError::Blocked),
            ("400 Bad Request", TubeError::Changed),
            ("503 Service Unavailable", TubeError::Server { status: 503 }),
        ] {
            let url = server(answer(status, "", b"")).await;
            assert_eq!(get(url).await, Err(error), "{status}");
        }
        // The bot check is a redirect to google.com/sorry.
        let sorry = server(answer("200 OK", "", b"captcha")).await;
        let location = format!("Location: {}sorry/index\r\n", sorry);
        let url = server(answer("302 Found", &location, b"")).await;
        assert_eq!(get(url).await, Err(TubeError::Blocked));
    }

    #[tokio::test]
    async fn silence_and_no_network() {
        let url = server(Vec::new()).await;
        let limit = Duration::from_millis(300);
        assert_eq!(get_within(url, limit).await, Err(TubeError::Timeout));
        // Taken and not listening: a port given back could be somebody else's by now.
        let taken = tokio::net::TcpSocket::new_v4().unwrap();
        taken.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let url: Url = format!("http://{}/", taken.local_addr().unwrap())
            .parse()
            .unwrap();
        assert_eq!(get(url).await, Err(TubeError::Offline));
    }

    /// A server that does something wrong with the first two connections and answers the others.
    async fn moody_server(first: &'static [u8], then_close: bool) -> Url {
        let good = server(answer("200 OK", "", b"hello")).await;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let mut open = Vec::new();
            for _ in 0..2 {
                let (mut bad, _) = listener.accept().await.unwrap();
                let mut request = [0u8; 4096];
                let _ = bad.read(&mut request).await;
                let _ = bad.write_all(first).await;
                if !then_close {
                    open.push(bad);
                }
            }
            while let Ok((mut socket, _)) = listener.accept().await {
                let port = good.port().unwrap();
                let mut to = tokio::net::TcpStream::connect(("127.0.0.1", port))
                    .await
                    .unwrap();
                let _ = tokio::io::copy_bidirectional(&mut socket, &mut to).await;
            }
        });
        url.parse().unwrap()
    }

    #[tokio::test]
    async fn a_connection_that_stops_moving() {
        const HALF: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nhalf";
        for (first, then_close) in [(&b""[..], false), (HALF, false), (HALF, true), (b"", true)] {
            let url = moody_server(first, then_close).await;
            let started = std::time::Instant::now();
            assert_eq!(get(url).await.unwrap(), b"hello", "{first:?} {then_close}");
            assert!(started.elapsed() < Duration::from_secs(5));
        }
    }

    #[tokio::test]
    async fn a_bomb_stops_early() {
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        for _ in 0..64 {
            gzip.write_all(&vec![0u8; 1024 * 1024]).unwrap();
        }
        let url = server(answer("200 OK", "", &gzip.finish().unwrap())).await;
        assert_eq!(get(url).await, Err(TubeError::Changed));
    }
}
