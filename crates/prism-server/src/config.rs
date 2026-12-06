//! Command line and environment of `prism-server`.

use std::net::SocketAddr;
use std::path::PathBuf;

/// Where it listens unless told otherwise: this computer only.
pub const DEFAULT_LISTEN: &str = "127.0.0.1:8800";
/// The user name asked for with a password, unless `PRISM_WEB_USER` names another.
pub const DEFAULT_USER: &str = "prism";

pub const HELP: &str = "\
prism-server: Prism on a server, with its interface in the web browser.

Usage: prism-server [options]

Options (each also as an environment variable):
  --listen <addr:port>     Where to listen [PRISM_LISTEN, default 127.0.0.1:8800].
                           0.0.0.0:8800 lets other computers in (a password is then required).
  --data-dir <dir>         Database, settings, logs and video tools [PRISM_DATA_DIR].
  --download-dir <dir>     Where downloads go until another folder is chosen in Settings
                           [PRISM_DOWNLOAD_DIR].
  --web-dir <dir>          The built interface (app/dist) [PRISM_WEB_DIR].
  --user <name>            The user name for the password [PRISM_WEB_USER, default prism].
  --password-file <file>   A file holding the password [PRISM_WEB_PASSWORD_FILE].
                           Or the password itself in PRISM_WEB_PASSWORD.
  --no-auth                No password, also when others can connect: only behind a proxy
                           that asks for one itself [PRISM_WEB_NO_AUTH=1].
  --healthcheck            Exit with 0 when the server on PRISM_LISTEN answers (for containers).
  -h, --help               This help.
  -V, --version            The version.
";

#[derive(Debug, Clone, PartialEq)]
pub struct Credentials {
    pub user: String,
    pub password: String,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub listen: SocketAddr,
    pub data_dir: Option<PathBuf>,
    pub download_dir: Option<PathBuf>,
    /// The built interface, if one was found.
    pub web_dir: Option<PathBuf>,
    pub auth: Option<Credentials>,
    /// No password on purpose (`--no-auth`): a proxy in front asks for one.
    pub no_auth: bool,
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
        let mut user = env("PRISM_WEB_USER");
        let mut password_file = env("PRISM_WEB_PASSWORD_FILE");
        let mut no_auth = env("PRISM_WEB_NO_AUTH").is_some_and(|v| truthy(&v));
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
                "--user" => user = Some(value("--user")?),
                "--password-file" => password_file = Some(value("--password-file")?),
                "--no-auth" => no_auth = true,
                "--password" => {
                    return Err(
                        "the password is not taken on the command line (other users can see it \
                         there): use PRISM_WEB_PASSWORD or --password-file"
                            .into(),
                    );
                }
                other => return Err(format!("unknown option `{other}`")),
            }
        }

        let listen: SocketAddr = listen
            .as_deref()
            .unwrap_or(DEFAULT_LISTEN)
            .parse()
            .map_err(|_| "--listen takes an address and a port, like 0.0.0.0:8800".to_string())?;
        let password = match password_file {
            Some(file) => Some(
                std::fs::read_to_string(&file)
                    .map_err(|e| format!("could not read the password file {file}: {e}"))?
                    .trim_end_matches(['\r', '\n'])
                    .to_string(),
            ),
            None => env("PRISM_WEB_PASSWORD"),
        }
        .filter(|p| !p.is_empty());
        let auth = password.map(|password| Credentials {
            user: user.unwrap_or_else(|| DEFAULT_USER.into()),
            password,
        });
        if auth.is_none() && !no_auth && !listen.ip().is_loopback() {
            return Err(format!(
                "Prism would listen on {listen}, where other computers can reach it, without a \
                 password. Whoever reaches it could download anything to this computer and \
                 change Prism's settings. Set a password with PRISM_WEB_PASSWORD (or \
                 --password-file), or set PRISM_WEB_NO_AUTH=1 if a proxy in front of Prism \
                 asks for one."
            ));
        }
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
            auth,
            no_auth,
        }))
    }

    /// Only this computer can connect and there is no password: requests must name this
    /// computer as their host, so a web page can't reach Prism through a DNS name it controls
    /// (DNS rebinding).
    pub fn local_host_only(&self) -> bool {
        self.auth.is_none() && !self.no_auth
    }
}

fn truthy(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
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
        assert!(c.auth.is_none());
        assert!(c.local_host_only());
    }

    #[test]
    fn others_can_connect_only_with_a_password() {
        let err = parse(&["--listen", "0.0.0.0:8800"], &[]).unwrap_err();
        assert!(err.contains("without a password"), "{err}");

        let c = parse(
            &["--listen=0.0.0.0:9000"],
            &[("PRISM_WEB_PASSWORD", "s3cret")],
        )
        .unwrap();
        assert_eq!(c.listen.port(), 9000);
        assert_eq!(
            c.auth,
            Some(Credentials {
                user: "prism".into(),
                password: "s3cret".into()
            })
        );
        assert!(!c.local_host_only());

        // Behind a proxy that asks for a password itself.
        let c = parse(
            &[],
            &[("PRISM_LISTEN", "0.0.0.0:8800"), ("PRISM_WEB_NO_AUTH", "1")],
        )
        .unwrap();
        assert!(c.auth.is_none());
        assert!(!c.local_host_only());
    }

    #[test]
    fn the_password_can_come_from_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pw");
        std::fs::write(&file, "from file\n").unwrap();
        let c = parse(
            &["--password-file", file.to_str().unwrap(), "--user", "me"],
            &[("PRISM_WEB_PASSWORD", "ignored")],
        )
        .unwrap();
        assert_eq!(
            c.auth,
            Some(Credentials {
                user: "me".into(),
                password: "from file".into()
            })
        );
    }

    #[test]
    fn no_password_on_the_command_line() {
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
