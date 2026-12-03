//! Loopback HTTP client to the running app, plus app auto-launch.

use serde::Deserialize;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::protocol::codes;
use crate::{log_debug, log_error, log_info};

/// How long to wait for a launched app to come up.
pub const LAUNCH_WAIT: Duration = Duration::from_secs(8);
/// Loopback connect timeout. Windows retries SYNs to a closed port for ~2 s,
/// so a short timeout here is what keeps "app not running" detection fast.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(600);
/// Largest reply body we read from the app.
const MAX_REPLY_BYTES: u64 = 16 * 1024 * 1024;
/// How long the app may take to answer a health check.
const HEALTH_TIMEOUT: Duration = Duration::from_millis(1500);
/// The same before a message: a busy app gets longer than while it is being launched.
const PROOF_TIMEOUT: Duration = Duration::from_secs(5);
/// Header of a health check that asks the app to prove it holds the token.
const CHALLENGE_HEADER: &str = "X-Prism-Challenge";

/// Contents of `ipc.json` (written by the app).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct IpcInfo {
    pub port: u16,
    pub token: String,
    #[serde(default)]
    pub pid: u32,
    #[serde(default)]
    pub version: String,
    /// The app proves it holds `token` when asked (see [`health_proof`]). Older apps don't.
    #[serde(default)]
    pub challenge: bool,
}

/// What the app answers a health challenge with: HMAC-SHA256 over
/// `prism-ipc-health-v1:<challenge>` keyed with the token, in lower-case hex. The app computes
/// it in `prism_core::ipc::health_proof`; the two must agree.
pub fn health_proof(token: &str, challenge: &str) -> String {
    let mac = hmac_sha256(
        token.as_bytes(),
        format!("prism-ipc-health-v1:{challenge}").as_bytes(),
    );
    mac.iter().map(|b| format!("{b:02x}")).collect()
}

/// HMAC-SHA256 (RFC 2104).
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut block = [0u8; 64];
    if key.len() > block.len() {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner);
    let mut out = [0u8; 32];
    out.copy_from_slice(&outer.finalize());
    out
}

/// A fresh random challenge (32 bytes, hex), or `None` without an OS random source.
fn new_challenge() -> Option<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Reads and parses `ipc.json`; `None` if missing or invalid.
pub fn read_ipc(path: &Path) -> Option<IpcInfo> {
    let bytes = fs::read(path).ok()?;
    let info: IpcInfo = serde_json::from_slice(&bytes).ok()?;
    (info.port != 0 && !info.token.is_empty()).then_some(info)
}

type Stamp = (Option<std::time::SystemTime>, u64);

fn stamp_of(path: &Path) -> Option<Stamp> {
    let m = fs::metadata(path).ok()?;
    Some((m.modified().ok(), m.len()))
}

/// A failed exchange with the app: `(error code, message)`.
pub type SendError = (&'static str, String);

enum Attempt {
    Reply(Value),
    NotRunning(String),
    Unauthorized,
    Fail(&'static str, String),
}

/// Talks to the app and launches it when needed. Shared by all request threads.
pub struct AppClient {
    agent: ureq::Agent,
    ipc_path: Option<PathBuf>,
    app_exe: PathBuf,
    /// Parsed ipc.json plus the (mtime, len) stamp it was read at.
    cached: Mutex<Option<(IpcInfo, Stamp)>>,
    launch_lock: Mutex<()>,
}

impl AppClient {
    pub fn new(ipc_path: Option<PathBuf>, app_exe: PathBuf) -> Self {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .proxy(None)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .max_idle_connections_per_host(4)
            .build()
            .into();
        AppClient {
            agent,
            ipc_path,
            app_exe,
            cached: Mutex::new(None),
            launch_lock: Mutex::new(()),
        }
    }

    /// Returns ipc.json's content. A cheap `stat` per call detects a removed or
    /// rewritten file (app exited / restarted) without waiting for a connect timeout.
    fn load_ipc(&self, force: bool) -> Option<IpcInfo> {
        let path = self.ipc_path.as_deref()?;
        let stamp = stamp_of(path);
        let mut c = self.cached.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stamp) = stamp else {
            *c = None;
            return None;
        };
        let fresh = matches!(&*c, Some((_, s)) if *s == stamp);
        if force || !fresh {
            *c = read_ipc(path).map(|i| (i, stamp));
        }
        c.as_ref().map(|(i, _)| i.clone())
    }

    fn post(&self, info: &IpcInfo, route: &str, body: &[u8], timeout: Duration) -> Attempt {
        let url = format!("http://127.0.0.1:{}/v1/{route}", info.port);
        let res = self
            .agent
            .post(&url)
            .header("Authorization", &format!("Bearer {}", info.token))
            .header("Content-Type", "application/json")
            .config()
            .timeout_global(Some(timeout))
            .build()
            .send(body);
        let mut resp = match res {
            Ok(r) => r,
            Err(e) => return classify_error(e),
        };
        let status = resp.status().as_u16();
        let bytes = match resp
            .body_mut()
            .with_config()
            .limit(MAX_REPLY_BYTES)
            .read_to_vec()
        {
            Ok(b) => b,
            Err(e) => return classify_error(e),
        };
        match status {
            200..=299 => match serde_json::from_slice::<Value>(&bytes) {
                Ok(v) => Attempt::Reply(v),
                Err(e) => Attempt::Fail(codes::BAD_REPLY, format!("app reply is not JSON: {e}")),
            },
            401 | 403 => Attempt::Unauthorized,
            s => {
                // The app may still have sent a structured error object.
                if let Ok(v @ Value::Object(_)) = serde_json::from_slice::<Value>(&bytes)
                    && v.get("ok").is_some()
                {
                    return Attempt::Reply(v);
                }
                let text = String::from_utf8_lossy(&bytes);
                Attempt::Fail(
                    codes::APP_ERROR,
                    format!(
                        "app answered HTTP {s}: {}",
                        text.chars().take(300).collect::<String>()
                    ),
                )
            }
        }
    }

    /// Whether the app of `info` answers `GET /v1/health`. The check takes no token: the server
    /// on the port is not trusted with it yet. An app that wrote `challenge` must also prove
    /// that it holds the token. ipc.json outlives an app that didn't quit cleanly, and another
    /// local program can take its port then: without the proof it would get the token and every
    /// message, cookies included (GHSA-p4jr-mgjh-7vfr). An older app is checked as before
    /// (any 2xx).
    ///
    /// The proof is asked for before every message, not once: the app can quit (or crash) while
    /// this host runs, and the port be taken in the meantime. On loopback it costs well under a
    /// millisecond.
    fn healthy(&self, info: &IpcInfo, timeout: Duration) -> bool {
        let url = format!("http://127.0.0.1:{}/v1/health", info.port);
        let challenge = if info.challenge {
            match new_challenge() {
                Some(c) => Some(c),
                None => {
                    log_error!("no OS random source for the health challenge");
                    return false;
                }
            }
        } else {
            None
        };
        let mut req = self.agent.get(&url);
        if let Some(c) = &challenge {
            req = req.header(CHALLENGE_HEADER, c);
        }
        let Ok(mut resp) = req.config().timeout_global(Some(timeout)).build().call() else {
            return false;
        };
        if !resp.status().is_success() {
            return false;
        }
        let Some(challenge) = challenge else {
            return true;
        };
        let Ok(bytes) = resp.body_mut().with_config().limit(4096).read_to_vec() else {
            return false;
        };
        let reply: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let expected = health_proof(&info.token, &challenge);
        let proven = reply.get("ok") == Some(&Value::Bool(true))
            && reply.get("app").and_then(Value::as_str) == Some("prism")
            && reply
                .get("proof")
                .and_then(Value::as_str)
                .is_some_and(|p| constant_time_eq(p.as_bytes(), expected.as_bytes()));
        if !proven {
            log_info!(
                "the program on port {} did not prove it is Prism; ipc.json is stale",
                info.port
            );
        }
        proven
    }

    /// Sends `body` (the raw message JSON) to the app and returns its reply object.
    pub fn send(
        &self,
        body: &[u8],
        timeout: Duration,
        allow_launch: bool,
    ) -> Result<Value, SendError> {
        self.send_to("message", body, timeout, allow_launch)
    }

    /// [`Self::send`] to another route: `control` for agents and scripts (#232).
    pub fn send_to(
        &self,
        route: &str,
        body: &[u8],
        timeout: Duration,
        allow_launch: bool,
    ) -> Result<Value, SendError> {
        let mut info = self.load_ipc(false);
        let mut reread = false;
        let mut launched = false;
        loop {
            let attempt = match &info {
                // Nothing goes to a server that hasn't shown it is the app (see `healthy`).
                Some(i) if i.challenge && !self.healthy(i, PROOF_TIMEOUT) => {
                    Attempt::NotRunning("the app's port is not answered by Prism".into())
                }
                Some(i) => self.post(i, route, body, timeout),
                None => Attempt::NotRunning("ipc.json not found".into()),
            };
            let attempt = match attempt {
                Attempt::Reply(v) => return Ok(v),
                Attempt::Fail(code, msg) => return Err((code, msg)),
                other => other,
            };
            // Unauthorized / not running: the app may have restarted with a
            // new port or token, so re-read ipc.json once before giving up.
            if !reread {
                reread = true;
                let fresh = self.load_ipc(true);
                let changed = fresh.is_some() && fresh != info;
                info = fresh;
                if changed {
                    continue;
                }
            }
            match attempt {
                Attempt::NotRunning(why) => {
                    if !allow_launch {
                        return Err((
                            codes::APP_NOT_RUNNING,
                            format!("Prism is not running ({why})"),
                        ));
                    }
                    if launched {
                        return Err((codes::APP_UNREACHABLE, why));
                    }
                    launched = true;
                    info = Some(self.ensure_running()?);
                }
                _ => return Err((codes::UNAUTHORIZED, "the app rejected the IPC token".into())),
            }
        }
    }

    /// Launches the app (once, even with concurrent callers) and waits until
    /// `ipc.json` exists and `/v1/health` answers, for up to [`LAUNCH_WAIT`].
    pub fn ensure_running(&self) -> Result<IpcInfo, SendError> {
        let _guard = self.launch_lock.lock().unwrap_or_else(|e| e.into_inner());
        // Someone else may have launched it while we waited for the lock.
        if let Some(i) = self.load_ipc(true)
            && self.healthy(&i, HEALTH_TIMEOUT)
        {
            return Ok(i);
        }
        let started = Instant::now();
        // ipc.json from a previous run must not be mistaken for the new instance.
        let stale = self.load_ipc(false);
        launch_app(&self.app_exe).map_err(|e| {
            log_error!("launching {} failed: {e}", self.app_exe.display());
            (
                codes::APP_UNREACHABLE,
                format!("could not start Prism ({}): {e}", self.app_exe.display()),
            )
        })?;
        log_info!("launched {} --background", self.app_exe.display());
        while started.elapsed() < LAUNCH_WAIT {
            thread::sleep(Duration::from_millis(60));
            if let Some(i) = self.load_ipc(true) {
                // A stale file is fine as soon as health answers on it.
                if (Some(&i) != stale.as_ref() || started.elapsed() > Duration::from_millis(300))
                    && self.healthy(&i, HEALTH_TIMEOUT)
                {
                    log_debug!("app up after {:?}", started.elapsed());
                    return Ok(i);
                }
            }
        }
        Err((
            codes::APP_UNREACHABLE,
            format!("Prism did not start within {} s", LAUNCH_WAIT.as_secs()),
        ))
    }
}

fn classify_error(e: ureq::Error) -> Attempt {
    use std::io::ErrorKind;
    match e {
        ureq::Error::Timeout(ureq::Timeout::Connect) => {
            Attempt::NotRunning("connect timed out".into())
        }
        ureq::Error::Timeout(t) => Attempt::Fail(
            codes::TIMEOUT,
            format!("the app did not answer in time ({t:?})"),
        ),
        ureq::Error::ConnectionFailed => Attempt::NotRunning("connection failed".into()),
        ureq::Error::Io(io)
            if matches!(
                io.kind(),
                ErrorKind::ConnectionRefused
                    | ErrorKind::ConnectionReset
                    | ErrorKind::ConnectionAborted
                    | ErrorKind::NotConnected
                    | ErrorKind::AddrNotAvailable
            ) =>
        {
            Attempt::NotRunning(format!("{io}"))
        }
        other => Attempt::Fail(codes::APP_ERROR, format!("{other}")),
    }
}

/// Starts `exe --background`, fully detached (no console window on Windows,
/// own process group on Unix, all stdio to null so it can never write into
/// the native messaging pipe).
pub fn launch_app(exe: &Path) -> std::io::Result<()> {
    if !exe.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "app executable not found",
        ));
    }
    let make = || {
        let mut cmd = Command::new(exe);
        cmd.arg("--background")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(dir) = exe.parent() {
            cmd.current_dir(dir);
        }
        cmd
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let base = CREATE_NO_WINDOW | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP;
        // Browsers put the host in a job object that is killed with the port;
        // break away so the app survives. Not every job allows it → retry.
        let mut cmd = make();
        cmd.creation_flags(base | CREATE_BREAKAWAY_FROM_JOB);
        match cmd.spawn() {
            Ok(_) => Ok(()),
            Err(e) => {
                log_debug!("spawn with breakaway failed ({e}), retrying without");
                let mut cmd = make();
                cmd.creation_flags(base);
                cmd.spawn().map(|_| ())
            }
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let mut cmd = make();
        cmd.process_group(0);
        cmd.spawn().map(|_| ())
    }
    #[cfg(not(any(windows, unix)))]
    {
        make().spawn().map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    #[test]
    fn health_proof_matches_the_apps() {
        // RFC 4231 test cases 2 and 6.
        let hex = |b: [u8; 32]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(
            hex(hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hex(hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
        // The same string prism_core::ipc's test expects.
        assert_eq!(
            health_proof("0123456789abcdef0123456789abcdef", "00ff"),
            "5676cfddd7e1b564e6a4853e0942105cf0290fa105d1ab6fa5b3c01efdc08b5a"
        );
        let a = new_challenge().unwrap();
        assert_eq!(a.len(), 64);
        assert_ne!(a, new_challenge().unwrap());
    }

    /// One HTTP exchange on `listener`: returns the request head; `answer` builds the JSON reply
    /// from the challenge header, if any.
    fn serve_once(
        listener: TcpListener,
        answer: impl FnOnce(Option<String>) -> String + Send + 'static,
    ) -> thread::JoinHandle<String> {
        thread::spawn(move || {
            let (s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut head = String::new();
            let mut challenge = None;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some((k, v)) = line.split_once(':')
                    && k.eq_ignore_ascii_case(CHALLENGE_HEADER)
                {
                    challenge = Some(v.trim().to_string());
                }
                head.push_str(&line);
            }
            let body = answer(challenge);
            let mut s = s;
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            head
        })
    }

    fn info(port: u16, challenge: bool) -> IpcInfo {
        IpcInfo {
            port,
            token: "secret-token".into(),
            pid: std::process::id(),
            version: "1.2.12".into(),
            challenge,
        }
    }

    #[test]
    fn only_the_app_passes_the_health_check() {
        let client = AppClient::new(None, PathBuf::from("prism.exe"));
        // A program that took the port answers like the app, but can't make the proof.
        for fake in [
            r#"{"ok":true,"app":"prism"}"#,
            r#"{"ok":true,"app":"prism","proof":"00"}"#,
        ] {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = l.local_addr().unwrap().port();
            let seen = serve_once(l, move |_| fake.to_string());
            assert!(!client.healthy(&info(port, true), HEALTH_TIMEOUT), "{fake}");
            let head = seen.join().unwrap().to_ascii_lowercase();
            // The token never went to it.
            assert!(!head.contains("authorization"), "{head}");
            assert!(!head.contains("secret-token"), "{head}");
        }
        // The app proves it (to a challenge of the host's).
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let seen = serve_once(l, |c| {
            let proof = health_proof("secret-token", &c.unwrap());
            format!(r#"{{"ok":true,"app":"prism","proof":"{proof}"}}"#)
        });
        assert!(client.healthy(&info(port, true), HEALTH_TIMEOUT));
        assert!(
            !seen
                .join()
                .unwrap()
                .to_ascii_lowercase()
                .contains("authorization")
        );
        // An older app (no `challenge` in ipc.json) is checked as before.
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let seen = serve_once(l, |c| {
            assert!(c.is_none());
            r#"{"ok":true}"#.to_string()
        });
        assert!(client.healthy(&info(port, false), HEALTH_TIMEOUT));
        seen.join().unwrap();
    }

    #[test]
    fn an_older_ipc_json_reads_without_a_challenge() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ipc.json");
        fs::write(
            &path,
            r#"{"port":5,"token":"t","pid":1,"version":"1.2.11"}"#,
        )
        .unwrap();
        assert!(!read_ipc(&path).unwrap().challenge);
        fs::write(
            &path,
            r#"{"port":5,"token":"t","pid":1,"version":"1.2.12","challenge":true}"#,
        )
        .unwrap();
        assert!(read_ipc(&path).unwrap().challenge);
    }
}
