//! Which addresses make up one site: where the cookies and credentials given for one address
//! may also go. Browsers decide this with the public-suffix list; Prism has no copy of it, so
//! this is a heuristic that follows the list for the common cases: sibling subdomains are one
//! site (`www.example.com`, `media.example.com`), tenants of a shared host are not
//! (`victim.github.io`, `attacker.github.io`), and neither are two names under a country's
//! second level (`a.co.uk`, `b.co.uk`).
//!
//! `prism-video` keeps a copy of these lists for yt-dlp's cookies (it does not depend on this
//! crate); change both together.

use url::{Host, Url};

/// Hosting services where every name below the suffix belongs to someone else. All of them are
/// in the private part of the public-suffix list, so a browser keeps their tenants apart too.
const SHARED_HOSTING: &[&str] = &[
    "appspot.com",
    "azurewebsites.net",
    "blogspot.com",
    "cloudfront.net",
    "firebaseapp.com",
    "fly.dev",
    "github.io",
    "gitlab.io",
    "herokuapp.com",
    "netlify.app",
    "onrender.com",
    "pages.dev",
    "pythonanywhere.com",
    "r2.dev",
    "repl.co",
    "s3.amazonaws.com",
    "surge.sh",
    "vercel.app",
    "web.app",
    "workers.dev",
];

/// Second-level names that registries under many country codes hand out to everyone
/// (`example.co.uk`, `example.com.au`, `example.gov.br`, `example.edu.au`).
const COUNTRY_SECOND_LEVEL: &[&str] = &[
    "ac", "co", "com", "edu", "gob", "gouv", "gov", "mil", "net", "nom", "org", "sch",
];

/// Second-level suffixes of single registries. Their labels are too short or too common to take
/// under every country code (`ne.jp` is a suffix, `ad.nl` is a newspaper).
const REGISTRY_SUFFIXES: &[&str] = &[
    "ad.jp",
    "ed.jp",
    "go.jp",
    "gr.jp",
    "lg.jp",
    "ne.jp",
    "or.jp",
    "go.kr",
    "ne.kr",
    "or.kr",
    "re.kr",
    "ltd.uk",
    "me.uk",
    "mod.uk",
    "nhs.uk",
    "plc.uk",
    "police.uk",
    "asn.au",
    "id.au",
    "gen.nz",
    "govt.nz",
    "school.nz",
    "firm.in",
    "gen.in",
    "ind.in",
    "res.in",
    "gv.at",
    "or.at",
    "go.id",
    "or.id",
    "web.id",
    "go.th",
    "in.th",
    "or.th",
];

/// The registrable domain of a host name: the part a registry or a shared host hands to one
/// owner (`media.example.co.uk` → `example.co.uk`, `victim.github.io` → `victim.github.io`).
/// Lower case, without a trailing dot. Meant for names; an IP address has no registrable domain
/// (see [`same_site`]).
pub fn registrable_domain(host: &str) -> String {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let labels: Vec<&str> = host.split('.').collect();
    let n = labels.len();
    for suffix in SHARED_HOSTING {
        let len = suffix.split('.').count();
        if n > len && host.ends_with(suffix) && host[..host.len() - suffix.len()].ends_with('.') {
            return labels[n - len - 1..].join(".");
        }
    }
    let keep = if n >= 3 {
        let tld = labels[n - 1];
        let country = tld.len() == 2 && tld.bytes().all(|b| b.is_ascii_alphabetic());
        let second = labels[n - 2];
        let last_two = &host[host.len() - second.len() - tld.len() - 1..];
        if (country && COUNTRY_SECOND_LEVEL.contains(&second))
            || REGISTRY_SUFFIXES.contains(&last_two)
        {
            3
        } else {
            2
        }
    } else {
        2
    };
    labels[n.saturating_sub(keep)..].join(".")
}

/// Whether `a` and `b` are on one site: the same host, or two names with the same registrable
/// domain. An IP address or a name without a dot (`localhost`) is a site of its own.
pub fn same_site(a: &Url, b: &Url) -> bool {
    match (a.host(), b.host()) {
        (Some(Host::Domain(x)), Some(Host::Domain(y))) => {
            let x = x.trim_end_matches('.');
            let y = y.trim_end_matches('.');
            x.eq_ignore_ascii_case(y)
                || (x.contains('.')
                    && y.contains('.')
                    && registrable_domain(x) == registrable_domain(y))
        }
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

fn is_secure(scheme: &str) -> bool {
    matches!(scheme, "https" | "wss" | "ftps")
}

/// Whether the cookies given for `owner` may go with a request to `target`: the same site, and
/// not from an encrypted connection down to a plain one, where anyone on the way could read them.
/// This is how a browser treats a site-wide cookie; a host-only one it keeps to its host, which
/// Prism can't tell from a `Cookie` header.
pub fn cookies_may_go(owner: &Url, target: &Url) -> bool {
    same_site(owner, target) && (is_secure(target.scheme()) || !is_secure(owner.scheme()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn registrable_domains() {
        for (host, want) in [
            ("example.com", "example.com"),
            ("www.example.com", "example.com"),
            ("a.b.media.example.com", "example.com"),
            ("WWW.Example.COM.", "example.com"),
            ("example.co.uk", "example.co.uk"),
            ("www.example.co.uk", "example.co.uk"),
            ("static.bbc.co.uk", "bbc.co.uk"),
            ("shop.example.com.au", "example.com.au"),
            ("a.edu.au", "a.edu.au"),
            ("www.example.ne.jp", "example.ne.jp"),
            ("victim.github.io", "victim.github.io"),
            ("assets.victim.github.io", "victim.github.io"),
            ("github.io", "github.io"),
            (
                "d111111abcdef8.cloudfront.net",
                "d111111abcdef8.cloudfront.net",
            ),
            // Not a tenant of github.io, only a name that ends the same way.
            ("notgithub.io", "notgithub.io"),
            // Short labels that are suffixes only under one registry stay names elsewhere.
            ("www.ad.nl", "ad.nl"),
            ("api.mod.io", "mod.io"),
            ("cdn.go.dev", "go.dev"),
            ("localhost", "localhost"),
        ] {
            assert_eq!(registrable_domain(host), want, "{host}");
        }
    }

    #[test]
    fn one_site() {
        for (a, b) in [
            (
                "https://www.example.com/v",
                "https://media.example.com/seg.ts",
            ),
            ("https://example.com/v", "https://cdn.example.com/seg.ts"),
            ("https://sub.example.com/v", "https://example.com/key"),
            (
                "https://www.example.co.uk/v",
                "https://media.example.co.uk/seg.ts",
            ),
            ("https://example.co.uk/v", "https://www.example.co.uk/"),
            ("https://www.example.com/v", "http://www.example.com:8080/v"),
            ("http://127.0.0.1:8080/a", "http://127.0.0.1:9090/b"),
            ("http://localhost/a", "http://LOCALHOST/b"),
            ("http://[::1]/a", "http://[::1]:81/b"),
        ] {
            assert!(same_site(&u(a), &u(b)), "{a} {b}");
            assert!(same_site(&u(b), &u(a)), "{b} {a}");
        }
        for (a, b) in [
            ("https://www.example.com/v", "https://cdn.other.net/seg.ts"),
            ("https://example.com/v", "https://example.com.evil.net/x"),
            ("https://victim.github.io/a", "https://attacker.github.io/b"),
            ("https://a.edu.au/x", "https://b.edu.au/x"),
            ("https://bbc.co.uk/x", "https://evil.co.uk/x"),
            ("http://127.0.0.1/a", "http://10.0.0.1/a"),
            ("http://10.0.0.1/a", "http://192.168.0.1/a"),
            ("http://127.0.0.1/a", "http://localhost/a"),
            ("http://intranet/a", "http://other/a"),
        ] {
            assert!(!same_site(&u(a), &u(b)), "{a} {b}");
            assert!(!same_site(&u(b), &u(a)), "{b} {a}");
        }
    }

    #[test]
    fn cookies_never_go_down_to_plain_http() {
        let page = u("https://www.example.com/v");
        assert!(cookies_may_go(&page, &u("https://media.example.com/a")));
        assert!(!cookies_may_go(&page, &u("http://media.example.com/a")));
        assert!(!cookies_may_go(&page, &u("http://www.example.com/a")));
        assert!(!cookies_may_go(&page, &u("https://cdn.other.net/a")));
        // Up from plain http is fine (the cookies were sent in the open already).
        let plain = u("http://www.example.com/v");
        assert!(cookies_may_go(&plain, &u("http://media.example.com/a")));
        assert!(cookies_may_go(&plain, &u("https://www.example.com/a")));
    }
}
