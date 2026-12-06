//! Who may use Prism: one account, created in the browser the first time.
//!
//! * The account (a name and an Argon2id hash of its password) is `web-account.json` in the data
//!   folder. Until there is one, the interface shows "Create your account", which needs the
//!   **setup code** the server prints in its log: whoever finds a new Prism on the network first
//!   can't claim it. Deleting the file (with Prism stopped) starts over.
//! * Signing in gives a random session token in an HttpOnly, SameSite=Strict cookie. The server
//!   keeps only the tokens' SHA-256 (`web-sessions.json`), so sessions outlive a restart.
//! * After a few wrong passwords (or setup codes) from one address, it has to wait a minute.

use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The session cookie's name.
pub const COOKIE: &str = "prism_session";
/// "Stay signed in": this long, else until the browser closes (and a day at most).
const LONG_SESSION: Duration = Duration::from_secs(30 * 24 * 3600);
const SHORT_SESSION: Duration = Duration::from_secs(24 * 3600);
/// Shortest password accepted.
pub const MIN_PASSWORD: usize = 8;
/// Wrong tries from one address before it has to wait, and how long.
const MAX_FAILURES: u32 = 5;
const LOCKOUT: Duration = Duration::from_secs(60);
/// Failures older than this are forgotten.
const FAILURE_WINDOW: Duration = Duration::from_secs(15 * 60);
/// The setup code's letters: no 0/O or 1/I to mix up.
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// What went wrong, as a code the interface explains (`auth:wrong`, …).
#[derive(Debug, PartialEq)]
pub enum AuthError {
    /// The name or password doesn't match.
    Wrong,
    /// The setup code doesn't match.
    Code,
    /// There is an account already.
    Taken,
    /// There is no account yet.
    NoAccount,
    /// No name.
    Name,
    /// The password is too short.
    Short,
    /// Too many wrong tries: wait this many seconds.
    Wait(u64),
    /// Not signed in.
    SignedOut,
    /// Saving failed.
    Io(String),
}

impl AuthError {
    pub fn code(&self) -> String {
        match self {
            AuthError::Wrong => "auth:wrong".into(),
            AuthError::Code => "auth:code".into(),
            AuthError::Taken => "auth:taken".into(),
            AuthError::NoAccount => "auth:noAccount".into(),
            AuthError::Name => "auth:name".into(),
            AuthError::Short => "auth:short".into(),
            AuthError::Wait(s) => format!("auth:wait:{s}"),
            AuthError::SignedOut => "auth".into(),
            AuthError::Io(e) => e.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Account {
    user: String,
    /// PHC string (`$argon2id$v=19$…`).
    hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Session {
    /// SHA-256 of the token, hex.
    id: String,
    /// Unix seconds.
    expires: u64,
}

/// A new session: the token for the cookie, and how long the cookie should last (None: until
/// the browser closes).
pub struct NewSession {
    pub token: String,
    pub max_age: Option<Duration>,
}

pub struct Auth {
    dir: PathBuf,
    /// No accounts at all (`--no-auth`): a proxy in front asks for a password.
    disabled: bool,
    account: Mutex<Option<Account>>,
    sessions: Mutex<Vec<Session>>,
    /// Set while there is no account.
    setup_code: Mutex<Option<String>>,
    failures: Mutex<HashMap<IpAddr, (u32, Instant)>>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).expect("the system's random numbers");
    buf
}

fn token_id(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// `ABCD-EFGH`.
fn new_setup_code() -> String {
    let bytes = random_bytes::<8>();
    let letters: String = bytes
        .iter()
        .map(|b| CODE_ALPHABET[(*b as usize) % CODE_ALPHABET.len()] as char)
        .collect();
    format!("{}-{}", &letters[..4], &letters[4..])
}

/// The code as typed: case, spaces and dashes don't matter.
fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Writes `value` as JSON readable by its owner only, replacing the file at once.
fn save_json(path: &Path, value: &impl Serialize) -> Result<(), AuthError> {
    let io = |e: std::io::Error| AuthError::Io(format!("could not save {}: {e}", path.display()));
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_vec_pretty(value).map_err(|e| AuthError::Io(e.to_string()))?;
    {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let mut f = opts.open(&tmp).map_err(io)?;
        std::io::Write::write_all(&mut f, &json).map_err(io)?;
        f.sync_all().map_err(io)?;
    }
    std::fs::rename(&tmp, path).map_err(io)
}

impl Auth {
    /// Reads the account and sessions from `dir` (the data folder).
    pub fn load(dir: &Path, disabled: bool) -> Self {
        let read = |name: &str| std::fs::read(dir.join(name)).ok();
        let account: Option<Account> = read("web-account.json").and_then(|b| {
            serde_json::from_slice(&b)
                .map_err(|e| tracing::error!("web-account.json can't be read: {e}"))
                .ok()
        });
        let now = now_secs();
        let sessions: Vec<Session> = read("web-sessions.json")
            .and_then(|b| serde_json::from_slice::<Vec<Session>>(&b).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|s| s.expires > now)
            .collect();
        let setup_code = (account.is_none() && !disabled).then(new_setup_code);
        Self {
            dir: dir.to_path_buf(),
            disabled,
            account: Mutex::new(account),
            sessions: Mutex::new(sessions),
            setup_code: Mutex::new(setup_code),
            failures: Mutex::new(HashMap::new()),
        }
    }

    pub fn disabled(&self) -> bool {
        self.disabled
    }

    pub fn has_account(&self) -> bool {
        self.account.lock().unwrap().is_some()
    }

    /// The code "Create your account" asks for, while there is no account.
    pub fn setup_code(&self) -> Option<String> {
        self.setup_code.lock().unwrap().clone()
    }

    /// The account's name, when `token` is a valid session.
    pub fn check(&self, token: Option<&str>) -> Option<String> {
        if self.disabled {
            return Some(String::new());
        }
        let token = token?;
        let id = token_id(token);
        let now = now_secs();
        let valid = self
            .sessions
            .lock()
            .unwrap()
            .iter()
            .any(|s| constant_time_eq(s.id.as_bytes(), id.as_bytes()) && s.expires > now);
        valid
            .then(|| {
                self.account
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map(|a| a.user.clone())
            })
            .flatten()
    }

    /// Creates the account (first start) and signs in.
    pub fn create(
        &self,
        ip: IpAddr,
        user: &str,
        password: &str,
        code: &str,
        remember: bool,
    ) -> Result<NewSession, AuthError> {
        self.allowed(ip)?;
        if self.has_account() {
            return Err(AuthError::Taken);
        }
        let expected = self.setup_code().ok_or(AuthError::Taken)?;
        if !constant_time_eq(
            normalize_code(code).as_bytes(),
            normalize_code(&expected).as_bytes(),
        ) {
            self.failed(ip);
            return Err(AuthError::Code);
        }
        let user = user.trim();
        if user.is_empty() || user.chars().count() > 64 {
            return Err(AuthError::Name);
        }
        let account = Account {
            user: user.to_string(),
            hash: hash(password)?,
        };
        {
            let mut current = self.account.lock().unwrap();
            if current.is_some() {
                return Err(AuthError::Taken);
            }
            save_json(&self.dir.join("web-account.json"), &account)?;
            *current = Some(account);
        }
        *self.setup_code.lock().unwrap() = None;
        tracing::info!("account created for {user}");
        self.start_session(remember)
    }

    /// Signs in with the account's name and password.
    pub fn login(
        &self,
        ip: IpAddr,
        user: &str,
        password: &str,
        remember: bool,
    ) -> Result<NewSession, AuthError> {
        self.allowed(ip)?;
        let account = self
            .account
            .lock()
            .unwrap()
            .clone()
            .ok_or(AuthError::NoAccount)?;
        // The password is checked even for a wrong name: both take as long.
        let password_ok = verify(password, &account.hash);
        let name_ok = constant_time_eq(
            user.trim().to_lowercase().as_bytes(),
            account.user.to_lowercase().as_bytes(),
        );
        if !(password_ok && name_ok) {
            self.failed(ip);
            tracing::warn!("a wrong name or password from {ip}");
            return Err(AuthError::Wrong);
        }
        self.failures.lock().unwrap().remove(&ip);
        self.start_session(remember)
    }

    /// Ends the session of `token`.
    pub fn logout(&self, token: Option<&str>) {
        let Some(token) = token else { return };
        let id = token_id(token);
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|s| s.id != id);
        let _ = save_json(&self.dir.join("web-sessions.json"), &*sessions);
    }

    /// A new password, after the current one. Other browsers are signed out; this one stays.
    pub fn change_password(
        &self,
        ip: IpAddr,
        token: Option<&str>,
        current: &str,
        new: &str,
    ) -> Result<(), AuthError> {
        self.allowed(ip)?;
        if self.check(token).is_none() {
            return Err(AuthError::SignedOut);
        }
        let mut guard = self.account.lock().unwrap();
        let account = guard.as_mut().ok_or(AuthError::NoAccount)?;
        if !verify(current, &account.hash) {
            drop(guard);
            self.failed(ip);
            return Err(AuthError::Wrong);
        }
        let mut changed = account.clone();
        changed.hash = hash(new)?;
        save_json(&self.dir.join("web-account.json"), &changed)?;
        *account = changed;
        drop(guard);
        let keep = token.map(token_id);
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|s| Some(&s.id) == keep.as_ref());
        let _ = save_json(&self.dir.join("web-sessions.json"), &*sessions);
        tracing::info!("the password was changed; other browsers are signed out");
        Ok(())
    }

    fn start_session(&self, remember: bool) -> Result<NewSession, AuthError> {
        let token = hex::encode(random_bytes::<32>());
        let lasts = if remember {
            LONG_SESSION
        } else {
            SHORT_SESSION
        };
        let now = now_secs();
        let mut sessions = self.sessions.lock().unwrap();
        sessions.retain(|s| s.expires > now);
        sessions.push(Session {
            id: token_id(&token),
            expires: now + lasts.as_secs(),
        });
        save_json(&self.dir.join("web-sessions.json"), &*sessions)?;
        Ok(NewSession {
            token,
            max_age: remember.then_some(LONG_SESSION),
        })
    }

    /// Whether `ip` may try again (not after too many wrong tries in a row).
    fn allowed(&self, ip: IpAddr) -> Result<(), AuthError> {
        let failures = self.failures.lock().unwrap();
        match failures.get(&ip) {
            Some((count, last)) if *count >= MAX_FAILURES && last.elapsed() < LOCKOUT => {
                Err(AuthError::Wait((LOCKOUT - last.elapsed()).as_secs().max(1)))
            }
            _ => Ok(()),
        }
    }

    fn failed(&self, ip: IpAddr) {
        let mut failures = self.failures.lock().unwrap();
        let entry = failures.entry(ip).or_insert((0, Instant::now()));
        if entry.1.elapsed() > FAILURE_WINDOW || entry.0 >= MAX_FAILURES {
            // Forgotten, or a new round after waiting.
            entry.0 = 0;
        }
        entry.0 += 1;
        entry.1 = Instant::now();
    }
}

fn hash(password: &str) -> Result<String, AuthError> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(AuthError::Short);
    }
    argon2::Argon2::default()
        .hash_password(password.as_bytes())
        .map(|h| h.to_string())
        .map_err(|e| AuthError::Io(format!("could not hash the password: {e}")))
}

fn verify(password: &str, hash: &str) -> bool {
    argon2::Argon2::default()
        .verify_password(password.as_bytes(), hash)
        .is_ok()
}

/// The session token in a request's `Cookie` header.
pub fn token_from_cookies(header: Option<&str>) -> Option<&str> {
    header?.split(';').find_map(|part| {
        let (name, value) = part.trim().split_once('=')?;
        (name == COOKIE && !value.is_empty()).then_some(value)
    })
}

/// The `Set-Cookie` value for a session (`https`: only over HTTPS, when a proxy says so).
pub fn session_cookie(session: &NewSession, https: bool) -> String {
    let mut c = format!(
        "{COOKIE}={}; Path=/; HttpOnly; SameSite=Strict",
        session.token
    );
    if let Some(age) = session.max_age {
        c.push_str(&format!("; Max-Age={}", age.as_secs()));
    }
    if https {
        c.push_str("; Secure");
    }
    c
}

/// The `Set-Cookie` value that removes the session cookie.
pub fn cleared_cookie() -> String {
    format!("{COOKIE}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0")
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: IpAddr = IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 9));

    #[test]
    fn first_the_account_then_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let auth = Auth::load(dir.path(), false);
        assert!(!auth.has_account());
        let code = auth.setup_code().unwrap();
        assert_eq!(code.len(), 9);

        assert_eq!(
            auth.create(IP, "me", "long enough", "nope", true).err(),
            Some(AuthError::Code)
        );
        assert_eq!(
            auth.create(IP, " ", "long enough", &code, true).err(),
            Some(AuthError::Name)
        );
        assert_eq!(
            auth.create(IP, "me", "short", &code, true).err(),
            Some(AuthError::Short)
        );
        // Typed in lower case, without the dash.
        let typed = code.replace('-', "").to_lowercase();
        let s = auth
            .create(IP, " Me ", "long enough", &typed, true)
            .unwrap();
        assert_eq!(s.max_age, Some(LONG_SESSION));
        assert_eq!(auth.check(Some(&s.token)).as_deref(), Some("Me"));
        assert_eq!(auth.check(Some("forged")), None);
        assert_eq!(auth.check(None), None);
        assert!(auth.setup_code().is_none());
        assert_eq!(
            auth.create(IP, "other", "long enough", &code, true).err(),
            Some(AuthError::Taken)
        );

        // Only the hashes are kept, and they survive a restart.
        let saved = std::fs::read_to_string(dir.path().join("web-account.json")).unwrap();
        assert!(saved.contains("$argon2id$") && !saved.contains("long enough"));
        let sessions = std::fs::read_to_string(dir.path().join("web-sessions.json")).unwrap();
        assert!(!sessions.contains(&s.token));
        let again = Auth::load(dir.path(), false);
        assert_eq!(again.check(Some(&s.token)).as_deref(), Some("Me"));
        assert!(again.setup_code().is_none());

        // Signing in: the name in any case, the exact password.
        assert_eq!(
            again.login(IP, "me", "wrong password", false).err(),
            Some(AuthError::Wrong)
        );
        let short = again.login(IP, "ME", "long enough", false).unwrap();
        assert_eq!(short.max_age, None);
        again.logout(Some(&short.token));
        assert_eq!(again.check(Some(&short.token)), None);
        assert!(again.check(Some(&s.token)).is_some());
    }

    #[test]
    fn a_new_password_signs_the_others_out() {
        let dir = tempfile::tempdir().unwrap();
        let auth = Auth::load(dir.path(), false);
        let code = auth.setup_code().unwrap();
        let mine = auth
            .create(IP, "me", "first password", &code, true)
            .unwrap();
        let other = auth.login(IP, "me", "first password", true).unwrap();
        assert_eq!(
            auth.change_password(IP, Some(&mine.token), "not it", "second password")
                .err(),
            Some(AuthError::Wrong)
        );
        assert_eq!(
            auth.change_password(IP, Some(&mine.token), "first password", "2short")
                .err(),
            Some(AuthError::Short)
        );
        auth.change_password(IP, Some(&mine.token), "first password", "second password")
            .unwrap();
        assert!(auth.check(Some(&mine.token)).is_some());
        assert!(auth.check(Some(&other.token)).is_none());
        assert!(auth.login(IP, "me", "first password", true).is_err());
        assert!(auth.login(IP, "me", "second password", true).is_ok());
    }

    #[test]
    fn too_many_wrong_tries_wait() {
        let dir = tempfile::tempdir().unwrap();
        let auth = Auth::load(dir.path(), false);
        let code = auth.setup_code().unwrap();
        auth.create(IP, "me", "the password", &code, true).unwrap();
        for _ in 0..MAX_FAILURES {
            assert_eq!(
                auth.login(IP, "me", "wrong", true).err(),
                Some(AuthError::Wrong)
            );
        }
        // Even the right password waits now; another address doesn't.
        assert!(matches!(
            auth.login(IP, "me", "the password", true),
            Err(AuthError::Wait(_))
        ));
        let elsewhere: IpAddr = "10.0.0.2".parse().unwrap();
        assert!(auth.login(elsewhere, "me", "the password", true).is_ok());
    }

    #[test]
    fn without_accounts() {
        let dir = tempfile::tempdir().unwrap();
        let auth = Auth::load(dir.path(), true);
        assert!(auth.setup_code().is_none());
        assert!(auth.check(None).is_some());
    }

    #[test]
    fn cookies() {
        assert_eq!(
            token_from_cookies(Some("a=1; prism_session=abc; b=2")),
            Some("abc")
        );
        assert_eq!(token_from_cookies(Some("prism_session=")), None);
        assert_eq!(token_from_cookies(Some("other=1")), None);
        assert_eq!(token_from_cookies(None), None);
        let s = NewSession {
            token: "t".into(),
            max_age: Some(Duration::from_secs(60)),
        };
        assert_eq!(
            session_cookie(&s, true),
            "prism_session=t; Path=/; HttpOnly; SameSite=Strict; Max-Age=60; Secure"
        );
        let s = NewSession {
            token: "t".into(),
            max_age: None,
        };
        assert_eq!(
            session_cookie(&s, false),
            "prism_session=t; Path=/; HttpOnly; SameSite=Strict"
        );
    }
}
