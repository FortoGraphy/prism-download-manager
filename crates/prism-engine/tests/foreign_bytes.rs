//! Nothing but the file's own bytes may end up in it (#570): not a message a server sends under
//! the headers of the file, and not another download that took the name.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::Duration;

use common::*;
use prism_engine::{Engine, EngineConfig, EngineError};
use prism_testserver::{expected_bytes, expected_sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const MESSAGE: &[u8] = b"<html><body>Too many connections, please wait.</body></html>";

/// How an answer says where it ends.
#[derive(Debug, Clone, Copy)]
enum Ends {
    /// `Content-Length` of what is sent.
    Length,
    /// `Content-Length` of the range, whatever is sent.
    LengthOfRange,
    Chunked,
    Close,
}

/// What an answer to a range request holds.
#[derive(Debug, Clone, Copy)]
enum Sends {
    File,
    Message,
    /// A message that is another one each time.
    NumberedMessage,
    /// The file, cut off after so many bytes.
    Cut(usize),
    /// The file at 40 KB/s.
    Slowly,
}

/// Every answer has the right `Content-Range`. `script` gets the number of the request and where
/// its range starts. Returns the address.
async fn serve(
    file: Arc<Vec<u8>>,
    script: impl Fn(usize, u64) -> (Sends, Ends) + Send + Sync + 'static,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let script = Arc::new(script);
    let count = Arc::new(AtomicUsize::new(0));
    tokio::spawn(async move {
        while let Ok((mut c, _)) = listener.accept().await {
            let (file, script, count) = (file.clone(), script.clone(), count.clone());
            tokio::spawn(async move { while answer(&mut c, &file, &*script, &count).await {} });
        }
    });
    format!("http://{addr}/part1.rar")
}

/// Answers one request; `false` when the connection is over.
async fn answer(
    c: &mut TcpStream,
    file: &[u8],
    script: &(impl Fn(usize, u64) -> (Sends, Ends) + ?Sized),
    count: &AtomicUsize,
) -> bool {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        match c.read_u8().await {
            Ok(b) => head.push(b),
            Err(_) => return false,
        }
    }
    let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
    let (from, to) = head
        .lines()
        .find_map(|l| l.strip_prefix("range: bytes="))
        .and_then(|r| r.split_once('-'))
        .map(|(a, b)| (a.parse().unwrap(), b.parse().unwrap_or(usize::MAX)))
        .expect("a range request");
    let to = to.min(file.len() - 1);
    let number = count.fetch_add(1, SeqCst);
    let (sends, ends) = script(number, from as u64);
    let numbered = [format!("Wait, visitor {number}. ").as_bytes(), MESSAGE].concat();
    let range = &file[from..=to];
    let body = match sends {
        Sends::File | Sends::Slowly => range,
        Sends::Message => MESSAGE,
        Sends::NumberedMessage => &numbered,
        Sends::Cut(n) => &range[..n.min(range.len())],
    };
    let ending = match ends {
        Ends::Length => format!("Content-Length: {}", body.len()),
        Ends::LengthOfRange => format!("Content-Length: {}", range.len()),
        Ends::Chunked => "Transfer-Encoding: chunked".to_string(),
        Ends::Close => "Connection: close".to_string(),
    };
    let mut out = format!(
        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {from}-{to}/{}\r\n{ending}\r\n\r\n",
        file.len()
    )
    .into_bytes();
    if matches!(ends, Ends::Chunked) {
        out.extend(format!("{:x}\r\n", body.len()).bytes());
        out.extend(body);
        out.extend(b"\r\n0\r\n\r\n");
    } else if matches!(sends, Sends::Slowly) {
        for piece in body.chunks(4096) {
            out.extend(piece);
            if c.write_all(&std::mem::take(&mut out)).await.is_err() {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    } else {
        out.extend(body);
    }
    let sent = c.write_all(&out).await.is_ok();
    let whole = !matches!(ends, Ends::Close) && !matches!(sends, Sends::Cut(_));
    let cut = body.len() < range.len() && matches!(ends, Ends::LengthOfRange);
    if !sent || !whole || cut {
        let _ = c.shutdown().await;
        return false;
    }
    true
}

fn file(size: u64) -> Arc<Vec<u8>> {
    Arc::new(expected_bytes(570, 0..size))
}

/// Downloads `url`; the result must be `file` to the last byte.
async fn download_is(engine: &Engine, url: &str, file: &[u8], what: &str) {
    let dir = tempfile::tempdir().unwrap();
    let h = engine.start(request(url, dir.path(), 4), None, vec![]);
    let done = wait(&h, 30).await.unwrap_or_else(|e| panic!("{what}: {e}"));
    let got = std::fs::read(&done.path).unwrap();
    assert_eq!(got.len(), file.len(), "{what}");
    let wrong = got.iter().zip(file).position(|(a, b)| a != b);
    assert_eq!(wrong, None, "{what}: first wrong byte");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_message_in_place_of_the_file_never_gets_into_it() {
    init_tracing();
    let file = file(6 * MIB);
    for ends in [
        Ends::Length,
        Ends::LengthOfRange,
        Ends::Chunked,
        Ends::Close,
    ] {
        // The very first answer, and one in the middle of the download.
        for at in [0, 2] {
            let url = serve(file.clone(), move |n, _| match n == at {
                true => (Sends::Message, ends),
                false => (Sends::File, Ends::Length),
            })
            .await;
            download_is(&engine(), &url, &file, &format!("{ends:?}, request {at}")).await;
        }
    }
    // Again and again at the start, also to the connection that joins the slow one in the end.
    for (sends, ends) in [
        (Sends::Message, Ends::Length),
        (Sends::Message, Ends::LengthOfRange),
        (Sends::NumberedMessage, Ends::LengthOfRange),
    ] {
        let times = AtomicUsize::new(0);
        let url = serve(file.clone(), move |_, from| {
            match from < 4096 && times.fetch_add(1, SeqCst) < 4 {
                true => (sends, ends),
                false => (Sends::File, Ends::Length),
            }
        })
        .await;
        let what = format!("four times {sends:?}, {ends:?}");
        download_is(&engine(), &url, &file, &what).await;
    }
}

/// The message came, then nothing; paused and resumed. It must not be a part of the state.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_message_does_not_survive_a_pause() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/part1.rar", listener.local_addr().unwrap());
    tokio::spawn(async move {
        let (mut c, _) = listener.accept().await.unwrap();
        let _ = c.read(&mut [0; 4096]).await;
        let head = "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-4194303/6291456\r\n\
                    Content-Length: 4194304\r\n\r\n";
        c.write_all(&[head.as_bytes(), MESSAGE].concat())
            .await
            .unwrap();
        std::future::pending::<()>().await;
    });
    let dir = tempfile::tempdir().unwrap();
    let h = engine().start(request(&url, dir.path(), 1), None, vec![]);
    wait_until(&h, "connected", |s| s.active_connections == 1).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let state = h.pause().await.unwrap();
    assert_eq!(state.downloaded(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_with_nothing_but_a_message_ends_in_an_error() {
    for ends in [Ends::Length, Ends::LengthOfRange] {
        let url = serve(file(6 * MIB), move |_, _| (Sends::Message, ends)).await;
        let dir = tempfile::tempdir().unwrap();
        let mut req = request(&url, dir.path(), 4);
        req.max_retries = Some(2);
        let result = wait(&engine().start(req, None, vec![]), 30).await;
        assert!(
            matches!(result, Err(EngineError::Network { .. })),
            "{ends:?}: {result:?}"
        );
    }
}

/// Ranges shorter than what is held back, sizes around it, and answers without a length.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn short_ranges_and_answers_without_a_length_work() {
    let small = Engine::new(EngineConfig {
        min_request_size: 24 * 1024,
        max_request_size: 48 * 1024,
        min_split_size: 16 * 1024,
        ..EngineConfig::default()
    });
    for ends in [Ends::Length, Ends::Chunked, Ends::Close] {
        for size in [1, 65_535, 65_536, 65_537, 65_538, 300_000] {
            let file = file(size);
            let url = serve(file.clone(), move |_, _| (Sends::File, ends)).await;
            let what = format!("{ends:?}, {size} bytes");
            download_is(&engine(), &url, &file, &what).await;
            download_is(&small, &url, &file, &format!("{what}, short ranges")).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_line_that_drops_every_answer_early_still_gets_there() {
    let file = file(600 * 1024);
    let url = serve(file.clone(), |_, _| {
        (Sends::Cut(20 * 1024), Ends::LengthOfRange)
    })
    .await;
    download_is(&engine(), &url, &file, "cut after 20 KB").await;
}

/// What is held back doesn't count as downloaded, but the speed shows it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slow_line_shows_its_speed_from_the_start() {
    let file = file(256 * 1024);
    let url = serve(file.clone(), |_, _| (Sends::Slowly, Ends::Length)).await;
    let dir = tempfile::tempdir().unwrap();
    let h = engine().start(request(&url, dir.path(), 1), None, vec![]);
    let s = wait_until(&h, "a speed", |s| s.speed > 0).await;
    assert_eq!(s.downloaded, 0);
    // Letting the held part through is no pause and no jump.
    let s = wait_until(&h, "progress", |s| s.downloaded > 64 * 1024).await;
    assert!((8_000..200_000).contains(&s.speed), "{} B/s", s.speed);
    let done = wait(&h, 30).await.unwrap();
    assert_eq!(std::fs::read(&done.path).unwrap(), *file);
}

/// A download that can't resume starts over under its old name. While its server is asked,
/// another download may have taken that name: its file must stay as it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn starting_over_leaves_a_name_taken_meanwhile_alone() {
    let srv = default_server().await;
    let dir = tempfile::tempdir().unwrap();
    let size = 6 * MIB;
    let first = srv.url(&format!(
        "/file/part1.rar?size={size}&seed=8&ranges=0&throttle=3M&ttfb_ms=1000"
    ));
    let second = srv.url(&format!("/file/part1.rar?size={size}&seed=9&throttle=1M"));
    let e = engine();
    let a = e.start(request(&first, dir.path(), 4), None, vec![]);
    wait_until(&a, "a downloads", |s| s.downloaded > 0).await;
    let state = a.pause().await.unwrap();
    let a = e.start(request(&first, dir.path(), 4), Some(state), vec![]);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let b = e.start(request(&second, dir.path(), 2), None, vec![]);
    let (a, b) = (wait(&a, 30).await.unwrap(), wait(&b, 30).await.unwrap());
    assert_ne!(a.path, b.path);
    assert_eq!(sha256_file(&a.path), expected_sha256(8, size));
    assert_eq!(sha256_file(&b.path), expected_sha256(9, size));
}
