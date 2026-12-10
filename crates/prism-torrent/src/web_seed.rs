//! BEP 19 fallback for rqbit 9. Serve verified pieces to rqbit over its loopback listener
//! so rqbit owns file writes, selection, progress and fast-resume state.
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use librqbit::{ByteBuf, ByteBufOwned, Session, ValidatedTorrentMetaV1Info, generate_peer_id};
use librqbit_bencode::BencodeValue;
use librqbit_peer_protocol::{Handshake, MAX_MSG_LEN, Message, Piece, Request};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{ACCEPT_ENCODING, CONTENT_RANGE, RANGE};
use reqwest::redirect::Policy;
use reqwest::{Client, StatusCode, Url};
use serde::Deserialize;
use sha1::{Digest, Sha1};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, lookup_host};
use tokio::task::JoinHandle;

use crate::ManagedTorrentHandle;

const IDLE: Duration = Duration::from_secs(2);
const MAX_PIECE_LEN: u32 = 16 * 1024 * 1024;
const MAX_REDIRECTS: usize = 3;

pub(crate) struct Tasks {
    running: Mutex<HashMap<usize, JoinHandle<()>>>,
    allow_loopback: bool,
}

impl Tasks {
    pub(crate) fn new(allow_loopback: bool) -> Self {
        Self {
            running: Mutex::default(),
            allow_loopback,
        }
    }

    pub(crate) fn start(&self, session: &Session, handle: &ManagedTorrentHandle) {
        let Some(mut addr) = session.listen_addr() else {
            return;
        };
        if addr.ip().is_unspecified() {
            addr.set_ip(if addr.is_ipv4() {
                std::net::Ipv4Addr::LOCALHOST.into()
            } else {
                std::net::Ipv6Addr::LOCALHOST.into()
            });
        }
        if !addr.ip().is_loopback() {
            return;
        }
        let mut tasks = self.running.lock().unwrap_or_else(|e| e.into_inner());
        tasks.retain(|_, task| !task.is_finished());
        if tasks.contains_key(&handle.id()) || handle.is_paused() {
            return;
        }
        let Ok(Some(seed)) = handle
            .with_metadata(|meta| Seed::new(&meta.torrent_bytes, &meta.info, self.allow_loopback))
        else {
            return;
        };

        let handle = handle.clone();
        let cancelled = session.cancellation_token().clone();
        tasks.insert(
            handle.id(),
            tokio::spawn(async move {
                tokio::select! {
                    _ = cancelled.cancelled() => {}
                    result = run(&handle, addr, seed) => {
                        if let Err(error) = result {
                            tracing::debug!(hash = ?handle.info_hash(), %error, "web seed stopped");
                        }
                    }
                }
            }),
        );
    }

    pub(crate) fn stop(&self, id: usize) {
        let mut tasks = self.running.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(task) = tasks.remove(&id) {
            task.abort();
        }
    }

    pub(crate) fn stop_all(&self) {
        let mut tasks = self.running.lock().unwrap_or_else(|e| e.into_inner());
        for (_, task) in tasks.drain() {
            task.abort();
        }
    }
}

impl Drop for Tasks {
    fn drop(&mut self) {
        self.stop_all();
    }
}

type Info = ValidatedTorrentMetaV1Info<ByteBufOwned>;

struct Seed {
    info: Info,
    mirrors: VecDeque<Url>,
    allow_loopback: bool,
}

impl Seed {
    fn new(bytes: &[u8], info: &Info, allow_loopback: bool) -> Option<Self> {
        #[derive(Deserialize)]
        struct Metadata {
            #[serde(rename = "url-list")]
            urls: Option<BencodeValue<ByteBufOwned>>,
        }

        let values = match librqbit_bencode::from_bytes::<Metadata>(bytes).ok()?.urls? {
            BencodeValue::List(values) => values,
            bytes @ BencodeValue::Bytes(_) => vec![bytes],
            _ => return None,
        };
        let mirrors: VecDeque<_> = values
            .into_iter()
            .filter_map(|value| {
                let BencodeValue::Bytes(value) = value else {
                    return None;
                };
                let url = Url::parse(std::str::from_utf8(value.as_ref()).ok()?).ok()?;
                url_allowed(&url, allow_loopback).then_some(url)
            })
            .collect();
        let lengths = info.lengths();
        if mirrors.is_empty()
            || lengths.default_piece_length() > MAX_PIECE_LEN
            || info
                .info()
                .get_hash(lengths.last_piece_id().get())
                .is_none()
        {
            return None;
        }
        Some(Self {
            info: info.clone(),
            mirrors,
            allow_loopback,
        })
    }
}

async fn run(handle: &ManagedTorrentHandle, addr: SocketAddr, seed: Seed) -> Result<()> {
    handle.wait_until_initialized().await?;
    // Give the swarm first chance. Even a connected peer may have no useful pieces.
    let progress = || {
        let stats = handle.live()?.get_hns()?;
        (!stats.finished()).then(|| stats.progress())
    };
    let Some(mut previous) = progress() else {
        return Ok(());
    };
    loop {
        tokio::time::sleep(IDLE).await;
        let Some(current) = progress() else {
            return Ok(());
        };
        if current == previous {
            break;
        }
        previous = current;
    }

    // Pieces no mirror can give (a file changed there since the torrent was made) are left
    // out of the bitfield of the next connection, so the session asks for the others.
    let mut seed = seed;
    let mut missing = HashSet::new();
    loop {
        let result = tokio::select! {
            result = serve(handle, addr, &mut seed, &missing) => result,
            result = handle.wait_until_completed() => return result,
        };
        match result.as_ref().map_err(|e| e.downcast_ref::<Unavailable>()) {
            Err(Some(Unavailable(index))) => {
                tracing::debug!(index, "no web seed has this piece as the torrent says");
                missing.insert(*index);
            }
            _ => return result,
        }
    }
}

/// A file on the mirror isn't the size the torrent gives: it changed since the torrent was made.
#[derive(Debug)]
struct Changed;

impl std::fmt::Display for Changed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the file on the web seed has another size")
    }
}

impl std::error::Error for Changed {}

/// The remaining mirrors could not supply a verified copy of this piece.
#[derive(Debug)]
struct Unavailable(u32);

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "no web seed has piece {} as the torrent says", self.0)
    }
}

impl std::error::Error for Unavailable {}

struct File {
    start: u64,
    end: u64,
    path: Vec<String>,
    padding: bool,
}

fn ip_allowed(ip: IpAddr, allow_loopback: bool) -> bool {
    let ip = ip.to_canonical();
    if ip.is_loopback() {
        return allow_loopback;
    }
    if ip.is_unspecified() {
        return false;
    }
    match ip {
        IpAddr::V4(ip) => {
            let octets = ip.octets();
            !(ip.is_private()
                || ip.is_link_local()
                || ip.is_multicast()
                || ip.is_broadcast()
                || octets[0] == 0
                || (octets[0] == 100 && (64..=127).contains(&octets[1]))
                || (octets[0..3] == [192, 0, 0]))
        }
        IpAddr::V6(ip) => {
            !(ip.is_unique_local() || ip.is_unicast_link_local() || ip.is_multicast())
        }
    }
}

fn url_allowed(url: &Url, allow_loopback: bool) -> bool {
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    if let Ok(ip) = host.trim_matches(['[', ']']).parse() {
        return ip_allowed(ip, allow_loopback);
    }
    let domain = host.trim_end_matches('.');
    allow_loopback || (domain != "localhost" && !domain.ends_with(".localhost"))
}

struct MirrorResolver {
    allow_loopback: bool,
}

impl Resolve for MirrorResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let allow_loopback = self.allow_loopback;
        Box::pin(async move {
            let addrs: Vec<_> = lookup_host((name.as_str(), 0)).await?.collect();
            if addrs.is_empty()
                || addrs
                    .iter()
                    .any(|addr| !ip_allowed(addr.ip(), allow_loopback))
            {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "disallowed web seed DNS result",
                )
                .into());
            }
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}

fn http_client(allow_loopback: bool) -> reqwest::Result<Client> {
    let redirects = Policy::limited(MAX_REDIRECTS);
    Client::builder()
        // Use the addresses checked by our resolver for the actual connection.
        .no_proxy()
        .dns_resolver(MirrorResolver { allow_loopback })
        .redirect(Policy::custom(move |attempt| {
            if url_allowed(attempt.url(), allow_loopback) {
                redirects.redirect(attempt)
            } else {
                attempt.error("disallowed web seed redirect")
            }
        }))
        .timeout(Duration::from_secs(30))
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .build()
}

async fn serve(
    handle: &ManagedTorrentHandle,
    addr: SocketAddr,
    seed: &mut Seed,
    missing: &HashSet<u32>,
) -> Result<()> {
    let client = http_client(seed.allow_loopback)?;
    let files: Vec<_> = seed
        .info
        .iter_file_details_ext()
        .map(|file| File {
            start: file.offset,
            end: file.offset + file.details.len,
            padding: file.details.attrs().padding,
            path: file.details.filename.to_vec(),
        })
        .collect();

    let mut stream = TcpStream::connect(addr).await?;
    let mut handshake = Handshake::new(handle.info_hash(), generate_peer_id(b"-PRWS01-"));
    handshake.reserved = 0;
    let mut bytes = [0; 68];
    let handshake_len = handshake.serialize_unchecked_len(&mut bytes);
    stream.write_all(&bytes[..handshake_len]).await?;
    stream.read_exact(&mut bytes).await?;
    ensure!(Handshake::deserialize(&bytes)?.0.info_hash == handle.info_hash());

    let lengths = seed.info.lengths();
    let count = lengths.total_pieces();
    let mut bitfield = vec![0xff; count.div_ceil(8) as usize];
    if !count.is_multiple_of(8) {
        *bitfield.last_mut().context("torrent has no pieces")? <<= 8 - count % 8;
    }
    for &index in missing {
        if let Some(byte) = bitfield.get_mut(index as usize / 8) {
            *byte &= !(0x80 >> (index % 8));
        }
    }
    let mut outgoing = vec![0; MAX_MSG_LEN.max(bitfield.len() + 5)];
    send(
        &mut stream,
        &mut outgoing,
        Message::Bitfield(ByteBuf(&bitfield)),
    )
    .await?;
    send(&mut stream, &mut outgoing, Message::Unchoke).await?;

    let mut incoming = vec![0; MAX_MSG_LEN];
    let mut cached = None;
    let mut piece = Vec::new();
    loop {
        let len = stream.read_u32().await? as usize;
        let frame = incoming
            .get_mut(..len.saturating_add(4))
            .context("oversized peer message")?;
        frame[..4].copy_from_slice(&(len as u32).to_be_bytes());
        stream.read_exact(&mut frame[4..]).await?;
        let (
            Message::Request(Request {
                index,
                begin,
                length,
            }),
            _,
        ) = Message::deserialize(frame, &[])?
        else {
            continue;
        };
        if cached != Some(index) {
            let fetch = fetch_piece(&client, seed, &files, index, &mut piece);
            tokio::pin!(fetch);
            loop {
                tokio::select! {
                    result = &mut fetch => {
                        result?;
                        break;
                    }
                    _ = tokio::time::sleep(Duration::from_secs(3)) => {
                        send(&mut stream, &mut outgoing, Message::KeepAlive).await?;
                    }
                }
            }
            cached = Some(index);
        }
        let end = begin.checked_add(length).context("invalid block range")?;
        let block = piece
            .get(begin as usize..end as usize)
            .context("invalid block range")?;
        send(
            &mut stream,
            &mut outgoing,
            Message::Piece(Piece::from_data(index, begin, block)),
        )
        .await?;
    }
}

async fn send(stream: &mut TcpStream, buffer: &mut [u8], message: Message<'_>) -> Result<()> {
    let size = message.serialize(buffer, &Default::default)?;
    stream.write_all(&buffer[..size]).await?;
    Ok(())
}

async fn fetch_piece(
    client: &Client,
    seed: &mut Seed,
    files: &[File],
    index: u32,
    out: &mut Vec<u8>,
) -> Result<()> {
    let info = &seed.info;
    let lengths = info.lengths();
    let piece = lengths.try_validate_piece_index(index)?;
    let start = lengths.piece_offset(piece);
    let end = start + u64::from(lengths.piece_length(piece));
    let first = files.partition_point(|file| file.end <= start);
    let expected = info.info().get_hash(index).context("missing piece hash")?;
    let multifile = info.info().files.is_some();

    let mut retried = false;
    // Skip size changes in place and send checksum failures to the back. The count
    // of remaining mirrors keeps either group from being tried again for this piece.
    let mut next = 0;
    let mut remaining = seed.mirrors.len();
    while remaining > 0 {
        let base = &seed.mirrors[next];
        out.clear();
        let fetch = async {
            for file in files[first..].iter().take_while(|file| file.start < end) {
                let from = start.max(file.start) - file.start;
                let to = end.min(file.end) - file.start;
                if from == to {
                    continue;
                }
                if file.padding {
                    out.resize(out.len() + (to - from) as usize, 0);
                    continue;
                }
                let url = file_url(base, info, multifile, &file.path)?;
                read_range(client, url, from, to, file.end - file.start, out).await?;
            }
            ensure!(
                out.len() as u64 == end - start,
                "web seed piece length mismatch"
            );
            Ok::<_, anyhow::Error>(())
        };
        match fetch.await {
            Ok(()) if Sha1::digest(&*out).as_slice() == expected => return Ok(()),
            Ok(()) => {
                tracing::debug!(index, "web seed piece checksum mismatch");
                let mirror = seed.mirrors.remove(next).expect("current web seed");
                seed.mirrors.push_back(mirror);
            }
            Err(error) if error.is::<Changed>() => {
                tracing::debug!(%error, index, "web seed lacks this piece");
                next += 1;
            }
            Err(error) => {
                let transient = error.downcast_ref::<reqwest::Error>().is_some_and(|error| {
                    error.is_timeout()
                        || error.is_connect()
                        || error.is_body()
                        || error.status().is_some_and(|status| {
                            status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error()
                        })
                });
                if transient && !retried {
                    retried = true;
                    tracing::debug!(%error, index, "retrying web seed");
                    continue;
                }
                tracing::debug!(%error, index, "discarding web seed");
                seed.mirrors.remove(next);
            }
        }
        remaining -= 1;
        retried = false;
    }
    if !seed.mirrors.is_empty() {
        return Err(Unavailable(index).into());
    }
    anyhow::bail!("all web seeds failed")
}

fn file_url(base: &Url, info: &Info, multifile: bool, path: &[String]) -> Result<Url> {
    let mut url = base.clone();
    if multifile || base.path().ends_with('/') {
        let name = info.name().context("missing torrent name for web seed")?;
        let parts = std::iter::once(name.as_ref())
            .chain(path.iter().map(String::as_str).filter(|_| multifile));
        let mut segments = url
            .path_segments_mut()
            .map_err(|()| anyhow::anyhow!("invalid web seed URL"))?;
        segments.pop_if_empty();
        for part in parts {
            ensure!(!matches!(part, "" | "." | ".."), "invalid web seed path");
            segments.push(part);
        }
    }
    Ok(url)
}

async fn read_range(
    client: &Client,
    url: Url,
    from: u64,
    to: u64,
    total: u64,
    out: &mut Vec<u8>,
) -> Result<()> {
    let last = to - 1;
    let mut response = client
        .get(url)
        .header(ACCEPT_ENCODING, "identity")
        .header(RANGE, format!("bytes={from}-{last}"))
        .send()
        .await
        .map_err(reqwest::Error::without_url)?;
    if response.status() == StatusCode::TOO_MANY_REQUESTS || response.status().is_server_error() {
        response
            .error_for_status_ref()
            .map_err(reqwest::Error::without_url)?;
    }
    let valid = match response.status() {
        StatusCode::PARTIAL_CONTENT => {
            let expected = format!("bytes {from}-{last}/{total}");
            let unknown = format!("bytes {from}-{last}/*");
            let range = response.headers().get(CONTENT_RANGE);
            if range.and_then(|v| v.to_str().ok()).is_some_and(|v| {
                v.strip_prefix(&format!("bytes {from}-{last}/"))
                    .is_some_and(|size| size != "*" && size != total.to_string())
            }) {
                return Err(Changed.into());
            }
            range.is_some_and(|value| value == expected.as_str() || value == unknown.as_str())
        }
        StatusCode::OK => from == 0 && to == total,
        _ => false,
    };
    ensure!(
        valid,
        "unexpected web seed response ({})",
        response.status()
    );
    let end = out.len() + (to - from) as usize;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(reqwest::Error::without_url)?
    {
        ensure!(chunk.len() <= end - out.len(), "web seed response too long");
        out.extend_from_slice(&chunk);
    }
    ensure!(out.len() == end, "truncated web seed response");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_string_and_list_web_seeds_and_encodes_path_segments() {
        let info = librqbit::TorrentMetaV1Info {
            name: Some(ByteBufOwned::from(&b"My Pack"[..])),
            pieces: ByteBufOwned::from(vec![0; 20]),
            piece_length: 16 * 1024,
            length: Some(1),
            ..Default::default()
        }
        .validate()
        .unwrap();
        let base = "https://mirror.example/files/?token=X";
        let invalid = "ftp://mirror.example/";
        let credentials = "https://user:secret@mirror.example/";
        let loopback = "http://127.0.0.1/";
        let list = format!(
            "l{}:{invalid}{}:{credentials}{}:{loopback}{}:{base}e",
            invalid.len(),
            credentials.len(),
            loopback.len(),
            base.len(),
        );
        for field in [format!("{}:{base}", base.len()), list] {
            let bytes = format!("d4:infod1:ai1ee8:url-list{field}e");
            let seed = Seed::new(bytes.as_bytes(), &info, false).unwrap();
            assert_eq!(seed.mirrors.len(), 1);
            assert_eq!(
                file_url(&seed.mirrors[0], &info, false, &[])
                    .unwrap()
                    .as_str(),
                "https://mirror.example/files/My%20Pack?token=X"
            );
            let path = ["nested".into(), "b #.bin".into()];
            assert_eq!(
                file_url(&seed.mirrors[0], &info, true, &path)
                    .unwrap()
                    .as_str(),
                "https://mirror.example/files/My%20Pack/nested/b%20%23.bin?token=X"
            );
        }
    }

    #[test]
    fn rejects_nonpublic_ip_literals_and_localhost_names() {
        for host in [
            "127.1",
            "0.0.0.0",
            "10.1.2.3",
            "172.16.1.2",
            "192.168.1.2",
            "169.254.1.2",
            "[::1]",
            "[::]",
            "[fd00::1]",
            "[fe80::1]",
            "[::ffff:127.0.0.1]",
            "[::ffff:192.168.1.2]",
            "localhost.",
            "mirror.localhost",
        ] {
            let url = Url::parse(&format!("http://{host}/")).unwrap();
            assert!(!url_allowed(&url, false), "{host}");
        }

        for host in ["8.8.8.8", "[2606:4700::1]", "example.com"] {
            let url = Url::parse(&format!("https://{host}/")).unwrap();
            assert!(url_allowed(&url, false), "{host}");
        }

        assert!(url_allowed(&Url::parse("http://127.0.0.1/").unwrap(), true));
        assert!(!url_allowed(&Url::parse("http://0.0.0.0/").unwrap(), true));
    }

    #[test]
    fn rejects_additional_nonpublic_addresses() {
        for host in [
            "0.1.2.3",
            "100.64.0.0",
            "100.127.255.255",
            "224.0.0.1",
            "255.255.255.255",
            "192.0.0.1",
            "ff02::1",
            "::ffff:100.64.0.1",
        ] {
            let ip = host.parse().unwrap();
            assert!(!ip_allowed(ip, false), "{host}");
            assert!(!ip_allowed(ip, true), "{host}");
        }
        for host in ["100.63.255.255", "100.128.0.0", "192.0.1.1"] {
            assert!(ip_allowed(host.parse().unwrap(), false), "{host}");
        }
    }

    #[tokio::test]
    async fn accepts_content_range_with_unknown_total() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 1024];
            assert!(stream.read(&mut request).await.unwrap() > 0);
            stream.write_all(b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 1-2/*\r\nContent-Length: 2\r\nConnection: close\r\n\r\nbc").await.unwrap();
        });
        let mut out = Vec::new();
        read_range(
            &http_client(true).unwrap(),
            Url::parse(&format!("http://{addr}/")).unwrap(),
            1,
            3,
            4,
            &mut out,
        )
        .await
        .unwrap();
        assert_eq!(out, b"bc");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn retries_transient_mirror_failure_once() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for response in [
                &b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"[..],
                &b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"[..],
            ] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 1024];
                assert!(stream.read(&mut request).await.unwrap() > 0);
                stream.write_all(response).await.unwrap();
            }
        });
        let info = librqbit::TorrentMetaV1Info {
            name: Some(ByteBufOwned::from(&b"data"[..])),
            pieces: ByteBufOwned::from(Sha1::digest(b"ok").to_vec()),
            piece_length: 2,
            length: Some(2),
            ..Default::default()
        }
        .validate()
        .unwrap();
        let mut seed = Seed {
            info,
            mirrors: [Url::parse(&format!("http://{addr}/data")).unwrap()].into(),
            allow_loopback: true,
        };
        let files = [File {
            start: 0,
            end: 2,
            path: vec![],
            padding: false,
        }];
        let mut out = Vec::new();
        fetch_piece(&http_client(true).unwrap(), &mut seed, &files, 0, &mut out)
            .await
            .unwrap();
        assert_eq!(out, b"ok");
        assert_eq!(seed.mirrors.len(), 1);
        server.await.unwrap();
    }

    #[tokio::test]
    async fn rejects_dns_results_in_loopback_unless_allowed_for_tests() {
        let resolver = MirrorResolver {
            allow_loopback: false,
        };
        let Err(error) = resolver.resolve("localhost".parse().unwrap()).await else {
            panic!("resolved loopback addresses passed the DNS check");
        };
        assert_eq!(
            error.downcast::<io::Error>().unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );

        let addrs: Vec<_> = MirrorResolver {
            allow_loopback: true,
        }
        .resolve("localhost".parse().unwrap())
        .await
        .unwrap()
        .collect();
        assert!(!addrs.is_empty());
        assert!(addrs.iter().all(|addr| addr.ip().is_loopback()));
    }

    #[tokio::test]
    async fn follows_at_most_three_redirects_and_checks_the_destination() {
        let server = prism_testserver::TestServer::start(Default::default())
            .await
            .unwrap();
        server.put_blob("data", &b"ok"[..], "application/octet-stream");
        let client = http_client(true).unwrap();
        let mut out = Vec::new();

        let url = Url::parse(&server.url("/redirect/3?to=/blob/data")).unwrap();
        read_range(&client, url, 0, 2, 2, &mut out).await.unwrap();
        assert_eq!(out, b"ok");
        assert_eq!(server.stats().total_requests(), 4);

        server.reset_stats();
        let url = Url::parse(&server.url("/redirect/4?to=/blob/data")).unwrap();
        let error = read_range(&client, url, 0, 2, 2, &mut out)
            .await
            .unwrap_err();
        assert!(
            error
                .downcast_ref::<reqwest::Error>()
                .unwrap()
                .is_redirect()
        );
        assert_eq!(server.stats().total_requests(), 4);
        assert_eq!(server.stats().requests_to("/blob/data"), 0);

        server.reset_stats();
        let mut url = Url::parse(&server.url("/redirect/1")).unwrap();
        let target = format!("http://0.0.0.0:{}/blob/data", server.addr().port());
        url.query_pairs_mut().append_pair("to", &target);
        let error = read_range(&client, url, 0, 2, 2, &mut out)
            .await
            .unwrap_err();
        assert!(
            error
                .downcast_ref::<reqwest::Error>()
                .unwrap()
                .is_redirect()
        );
        assert_eq!(server.stats().total_requests(), 1);
    }
}
