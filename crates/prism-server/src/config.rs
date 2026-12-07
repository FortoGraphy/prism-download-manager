//! Command line and environment of `prism-server`.

use std::net::SocketAddr;
use std::path::PathBuf;

/// Where it listens unless told otherwise: this computer only.
pub const DEFAULT_LISTEN: &str = "127.0.0.1:8800";

pub const HELP: &str = "\
prism-server: Prism on a server, with its interface in the web browser.

Usage: prism-server [options]

The first time, open Prism in a browser and create your account with the setup code this
program prints in its log.

Options (each also as an environment variable):
  --listen <addr:port>     Where to listen [PRISM_LISTEN, default 127.0.0.1:8800].
                           0.0.0.0:8800 lets other computers in.
  --data-dir <dir>         Account, database, settings, logs and video tools [PRISM_DATA_DIR].
  --download-dir <dir>     Where downloads go until another folder is chosen in Settings
                           [PRISM_DOWNLOAD_DIR].
  --web-dir <dir>          The built interface (app/dist) [PRISM_WEB_DIR].
  --no-torrents            Start with torrents turned off: direct downloads only, no BitTorrent
                           traffic [PRISM_TORRENTS=0]. Only the first start uses it; after
                           that Settings › Connection › Torrents decides.
  --no-auth                No account and no sign-in: only behind a proxy that asks for a
                           password itself [PRISM_WEB_NO_AUTH=1].
  --healthcheck            Exit with 0 when the server on PRISM_LISTEN answers (for containers).
  -h, --help               This help.
  -V, --version            The version.
";

#[derive(Debug, Clone)]
pub struct Config {
    pub listen: SocketAddr,
    pub data_dir: Option<PathBuf>,
    pub download_dir: Option<PathBuf>,
    /// The built interface, if one was found.
    pub web_dir: Option<PathBuf>,
    /// No account on purpose (`--no-auth`): a proxy in front asks for a password.
    pub no_auth: bool,
    /// Torrents on or off for the first start (`PRISM_TORRENTS`, `--no-torrents`); `None`
    /// leaves them as Prism has them (on).
    pub torrents: Option<bool>,
}

pub enum Parsed {
    Run(Config),
    /// Print this and exit (help, version).
    Exit(String),
}

impl Config {
    pub fn from_env_and_args(args: impl Iterator<Item = String>) -> Result<Parsed, String> {
        Self::parse(args, |name| std::env::var(name).ok(), find_web_dir)
    }

    fn parse(
        mut args: impl Iterator<Item = String>,
        env: impl Fn(&str) -> Option<String>,
        default_web_dir: impl Fn() -> Option<PathBuf>,
    ) -> Result<Parsed, String> {
        let env = |name: &str| env(name).filter(|v| !v.trim().is_empty());
        let mut listen = env("PRISM_LISTEN");
        let mut data_dir = env(prism_core::paths::DATA_DIR_ENV);
        let mut download_dir = env("PRISM_DOWNLOAD_DIR");
        let mut web_dir = env("PRISM_WEB_DIR");
        let mut no_auth = env("PRISM_WEB_NO_AUTH").is_some_and(|v| truthy(&v));
        let mut torrents = match env("PRISM_TORRENTS") {
            None => None,
            Some(v) if truthy(&v) => Some(true),
            Some(v) if falsy(&v) => Some(false),
            Some(v) => return Err(format!("PRISM_TORRENTS is 1 or 0 (on or off), not `{v}`")),
        };
        while let Some(arg) = args.next() {
            let (name, inline) = match arg.split_once('=') {
                Some((n, v)) if n.starts_with("--") => (n.to_string(), Some(v.to_string())),
                _ => (arg.clone(), None),
            };
            let mut value = |name: &str| {
                inline
                    .clone()
                    .or_else(|| args.next())
                    .ok_or_else(|| format!("{name} needs a value"))
            };
            match name.as_str() {
                "-h" | "--help" => return Ok(Parsed::Exit(HELP.into())),
                "-V" | "--version" => {
                    return Ok(Parsed::Exit(format!(
                        "prism-server {}",
                        prism_core::APP_VERSION
                    )));
                }
                "--listen" => listen = Some(value("--listen")?),
                "--data-dir" => data_dir = Some(value("--data-dir")?),
                "--download-dir" => download_dir = Some(value("--download-dir")?),
                "--web-dir" => web_dir = Some(value("--web-dir")?),
                "--no-auth" => no_auth = true,
                "--no-torrents" => torrents = Some(false),
                other => return Err(format!("unknown option `{other}`")),
            }
        }

        let listen: SocketAddr = listen
            .as_deref()
            .unwrap_or(DEFAULT_LISTEN)
            .parse()
            .map_err(|_| "--listen takes an address and a port, like 0.0.0.0:8800".to_string())?;
        let web_dir = match web_dir {
            Some(dir) => {
                let dir = PathBuf::from(dir);
                if !dir.join("index.html").is_file() {
                    return Err(format!(
                        "{} has no index.html: build the interface with `npm run build --prefix app` \
                         and pass its app/dist folder",
                        dir.display()
                    ));
                }
                Some(dir)
            }
            None => default_web_dir(),
        };
        Ok(Parsed::Run(Config {
            listen,
            data_dir: data_dir.map(PathBuf::from),
            download_dir: download_dir.map(PathBuf::from),
            web_dir,
            no_auth,
            torrents,
        }))
    }
}

fn truthy(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn falsy(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "no" | "off"
    )
}

/// The built interface beside the program (`web/`, as the Docker image has it), in a
/// `share/prism-server/web` next to its `bin/`, or `app/dist` of a source checkout.
fn find_web_dir() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from));
    let mut candidates = Vec::new();
    if let Some(dir) = &exe_dir {
        candidates.push(dir.join("web"));
        candidates.push(dir.join("../share/prism-server/web"));
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("app/dist"));
    }
    candidates
        .into_iter()
        .find(|d| d.join("index.html").is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn parse(args: &[&str], env: &[(&str, &str)]) -> Result<Config, String> {
        let env: HashMap<String, String> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        match Config::parse(
            args.iter().map(|s| s.to_string()),
            |k| env.get(k).cloned(),
            || None,
        )? {
            Parsed::Run(c) => Ok(c),
            Parsed::Exit(t) => Err(format!("exit: {t}")),
        }
    }

    #[test]
    fn listens_on_this_computer_by_default() {
        let c = parse(&[], &[]).unwrap();
        assert_eq!(c.listen, DEFAULT_LISTEN.parse().unwrap());
        assert!(!c.no_auth);
    }

    #[test]
    fn options_and_variables() {
        let c = parse(&["--listen=0.0.0.0:9000", "--download-dir", "/dl"], &[]).unwrap();
        assert_eq!(c.listen.port(), 9000);
        assert_eq!(c.download_dir, Some(PathBuf::from("/dl")));
        let c = parse(
            &[],
            &[("PRISM_LISTEN", "0.0.0.0:8800"), ("PRISM_WEB_NO_AUTH", "1")],
        )
        .unwrap();
        assert!(c.listen.ip().is_unspecified());
        assert!(c.no_auth);
    }

    #[test]
    fn torrents_for_the_first_start() {
        assert_eq!(parse(&[], &[]).unwrap().torrents, None);
        assert_eq!(
            parse(&["--no-torrents"], &[]).unwrap().torrents,
            Some(false)
        );
        assert_eq!(
            parse(&[], &[("PRISM_TORRENTS", "0")]).unwrap().torrents,
            Some(false)
        );
        assert_eq!(
            parse(&[], &[("PRISM_TORRENTS", "off")]).unwrap().torrents,
            Some(false)
        );
        assert_eq!(
            parse(&[], &[("PRISM_TORRENTS", "1")]).unwrap().torrents,
            Some(true)
        );
        assert!(parse(&[], &[("PRISM_TORRENTS", "maybe")]).is_err());
    }

    #[test]
    fn wrong_options() {
        // The password is set in the browser now, not here.
        assert!(parse(&["--password", "x"], &[]).is_err());
        assert!(parse(&["--bogus"], &[]).is_err());
        assert!(parse(&["--listen"], &[]).is_err());
        assert!(parse(&["--listen", "nonsense"], &[]).is_err());
    }

    #[test]
    fn a_web_dir_needs_an_index() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().to_str().unwrap();
        assert!(parse(&["--web-dir", d], &[]).is_err());
        std::fs::write(dir.path().join("index.html"), "<html>").unwrap();
        assert_eq!(
            parse(&["--web-dir", d], &[]).unwrap().web_dir,
            Some(dir.path().into())
        );
    }
}
