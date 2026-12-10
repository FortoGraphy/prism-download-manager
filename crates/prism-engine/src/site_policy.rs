//! Shared, per-site download policies.
//!
//! A policy groups every hostname belonging to one service and coordinates both its active
//! downloads and the start time of each HTTP request. The registry is deliberately data-driven:
//! adding another service should require a policy entry, not another set of special cases in the
//! download engines.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use tokio::sync::{Mutex as AsyncMutex, OwnedSemaphorePermit, Semaphore};
use tokio::time::Instant;
use url::Url;

#[derive(Clone, Copy)]
struct SitePolicy {
    id: &'static str,
    domains: &'static [&'static str],
    request_interval: Duration,
    max_active_downloads: usize,
}

const POLICIES: &[SitePolicy] = &[SitePolicy {
    id: "pawchive",
    // Pawchive has used both pawchive.st and pawchive.pw. Matching each verified base
    // domain also covers its first-party file-server subdomains without matching lookalikes.
    domains: &["pawchive.st", "pawchive.pw"],
    request_interval: Duration::from_secs(1),
    max_active_downloads: 5,
}];

struct PolicyState {
    active: Arc<Semaphore>,
    next_request: AsyncMutex<Option<Instant>>,
}

impl PolicyState {
    fn new(max_active_downloads: usize) -> Self {
        Self {
            active: Arc::new(Semaphore::new(max_active_downloads)),
            next_request: AsyncMutex::new(None),
        }
    }

    async fn wait_for_request(&self, interval: Duration) {
        let mut next = self.next_request.lock().await;
        if let Some(deadline) = *next {
            tokio::time::sleep_until(deadline).await;
        }
        *next = Some(Instant::now() + interval);
    }
}

/// A reserved slot in a site's active-download budget. Dropping it releases the slot.
#[derive(Debug)]
pub struct SiteDownloadPermit {
    _permit: OwnedSemaphorePermit,
}

/// Result of asking whether a site-specific download slot can be reserved immediately.
#[derive(Debug)]
pub enum SiteAdmission {
    /// The URL has no registered site policy and needs no reservation.
    NotLimited,
    /// A site-specific active-download slot has been reserved.
    Acquired(SiteDownloadPermit),
    /// Every active-download slot for this site is currently occupied.
    AtCapacity,
}

#[derive(Default)]
struct PolicyManager {
    states: Mutex<HashMap<&'static str, Arc<PolicyState>>>,
}

static MANAGER: OnceLock<PolicyManager> = OnceLock::new();

fn manager() -> &'static PolicyManager {
    MANAGER.get_or_init(PolicyManager::default)
}

fn domain_matches(host: &str, domain: &str) -> bool {
    let host = host.trim_end_matches('.');
    host.eq_ignore_ascii_case(domain)
        || host
            .get(host.len().saturating_sub(domain.len() + 1)..)
            .is_some_and(|suffix| {
                suffix.starts_with('.') && suffix[1..].eq_ignore_ascii_case(domain)
            })
}

fn policy_for(url: &Url) -> Option<&'static SitePolicy> {
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?;
    POLICIES
        .iter()
        .find(|policy| policy.domains.iter().any(|domain| domain_matches(host, domain)))
}

fn state_for(policy: &'static SitePolicy) -> Arc<PolicyState> {
    let mut states = manager().states.lock().expect("site policy lock");
    states
        .entry(policy.id)
        .or_insert_with(|| Arc::new(PolicyState::new(policy.max_active_downloads)))
        .clone()
}

/// Tries to reserve an active-download slot without waiting. Used by Prism Core's queue
/// admission so a site-limited item remains queued instead of occupying a global download slot.
pub(crate) fn try_reserve_download(url: &Url) -> SiteAdmission {
    let Some(policy) = policy_for(url) else {
        return SiteAdmission::NotLimited;
    };
    match state_for(policy).active.clone().try_acquire_owned() {
        Ok(permit) => SiteAdmission::Acquired(SiteDownloadPermit { _permit: permit }),
        Err(_) => SiteAdmission::AtCapacity,
    }
}

/// Reserves a site's active-download slot, waiting when all its slots are occupied.
/// Used by direct engine callers that do not go through Prism Core's queue admission.
pub(crate) async fn acquire_download(url: &Url) -> Option<SiteDownloadPermit> {
    let policy = policy_for(url)?;
    state_for(policy)
        .active
        .clone()
        .acquire_owned()
        .await
        .ok()
        .map(|permit| SiteDownloadPermit { _permit: permit })
}

/// Waits until the next request start is allowed for the destination URL. All jobs and engine
/// instances share the same per-policy timeline.
pub(crate) async fn wait_for_request(url: &Url) {
    if let Some(policy) = policy_for(url) {
        state_for(policy)
            .wait_for_request(policy.request_interval)
            .await;
    }
}

/// Identifying User-Agent required by the matching site's download policy.
pub(crate) fn user_agent(url: &Url) -> Option<String> {
    policy_for(url).map(|_| {
        format!(
            "Prism/{} (+https://github.com/FortoGraphy/prism-download-manager/issues)",
            env!("CARGO_PKG_VERSION")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn url(value: &str) -> Url {
        Url::parse(value).unwrap()
    }

    #[test]
    fn matching_is_limited_to_the_real_domain_and_its_subdomains() {
        for value in [
            "https://pawchive.st/video.m3u8",
            "https://file.pawchive.st/video.ts",
            "https://pawchive.pw/video.m3u8",
            "https://file.pawchive.pw/video.ts",
            "https://cdn.file.pawchive.pw/video.ts",
            "https://PAWCHIVE.PW./video.ts",
        ] {
            assert!(policy_for(&url(value)).is_some(), "{value}");
        }
        for value in [
            "https://notpawchive.pw/video.ts",
            "https://notpawchive.st/video.ts",
            "https://pawchive.pw.attacker.example/video.ts",
            "https://pawchive-pw.example/video.ts",
            "ftp://file.pawchive.pw/video.ts",
        ] {
            assert!(policy_for(&url(value)).is_none(), "{value}");
        }
    }

    #[test]
    fn site_policy_identifies_prism_and_declares_the_published_limits() {
        let target = url("https://file.pawchive.pw/video.ts");
        let policy = policy_for(&target).unwrap();
        assert_eq!(policy.request_interval, Duration::from_secs(1));
        assert_eq!(policy.max_active_downloads, 5);
        let ua = user_agent(&target).unwrap();
        assert!(ua.starts_with("Prism/"));
        assert!(ua.contains("github.com/FortoGraphy/prism-download-manager"));
        assert!(user_agent(&url("https://example.com/file")).is_none());
    }

    #[tokio::test]
    async fn request_pacing_is_shared_between_workers() {
        let state = Arc::new(PolicyState::new(5));
        let interval = Duration::from_millis(40);
        let mut tasks = Vec::new();
        for _ in 0..3 {
            let state = state.clone();
            tasks.push(tokio::spawn(async move {
                state.wait_for_request(interval).await;
                Instant::now()
            }));
        }
        let mut starts = Vec::new();
        for task in tasks {
            starts.push(task.await.unwrap());
        }
        starts.sort();
        assert!(starts[1] - starts[0] >= interval);
        assert!(starts[2] - starts[1] >= interval);
    }

    #[test]
    fn active_download_slots_are_shared_and_released() {
        let state = PolicyState::new(5);
        let mut permits = Vec::new();
        for _ in 0..5 {
            permits.push(state.active.clone().try_acquire_owned().unwrap());
        }
        assert!(state.active.clone().try_acquire_owned().is_err());
        drop(permits.pop());
        assert!(state.active.clone().try_acquire_owned().is_ok());
    }

    #[test]
    fn site_download_cap_is_shared_across_mirrors_and_subdomains() {
        let mut permits = Vec::new();
        for n in 0..5 {
            let target = match n % 3 {
                0 => url("https://pawchive.st/video.m3u8"),
                1 => url("https://file.pawchive.pw/video.ts"),
                _ => url("https://file.pawchive.st/video.ts"),
            };
            match try_reserve_download(&target) {
                SiteAdmission::Acquired(permit) => permits.push(permit),
                _ => panic!("expected a site slot for download {n}"),
            }
        }
        assert!(matches!(
            try_reserve_download(&url("https://cdn.pawchive.st/extra.ts")),
            SiteAdmission::AtCapacity
        ));
        drop(permits.pop());
        assert!(matches!(
            try_reserve_download(&url("https://cdn.pawchive.pw/extra.ts")),
            SiteAdmission::Acquired(_)
        ));
    }
}
