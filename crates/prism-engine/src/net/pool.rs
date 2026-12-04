//! The set of bridges a download uses, and how its workers are spread over them.

use std::sync::Arc;

use super::bridge::NetBridge;
use super::{NetworkInterface, NetworkView, platform};
use crate::request::ProxyConfig;

// Tests replace the machine's interfaces with loopback ones (see `set_test_interfaces`).
#[cfg(test)]
thread_local! {
    static TEST_INTERFACES: std::cell::RefCell<Option<Vec<NetworkInterface>>> =
        const { std::cell::RefCell::new(None) };
}

/// Uses `list` instead of the machine's interfaces in this thread (tests only).
#[cfg(test)]
pub(crate) fn set_test_interfaces(list: Option<Vec<NetworkInterface>>) {
    TEST_INTERFACES.with(|t| *t.borrow_mut() = list);
}

fn interfaces() -> std::io::Result<Vec<NetworkInterface>> {
    #[cfg(test)]
    if let Some(list) = TEST_INTERFACES.with(|t| t.borrow().clone()) {
        return Ok(list);
    }
    platform::list()
}

/// The networks one download runs on. Workers are assigned round-robin, so a download on two
/// networks runs half of its connections through each.
pub(crate) struct NetworkPool {
    bridges: Vec<Arc<NetBridge>>,
}

impl std::fmt::Debug for NetworkPool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let networks: Vec<String> = self.bridges.iter().map(|b| b.view().id).collect();
        f.debug_struct("NetworkPool")
            .field("networks", &networks)
            .finish()
    }
}

impl NetworkPool {
    /// Starts a bridge for every selected interface that is present. `None` when nothing usable
    /// is left, so the download runs on the system's default route.
    pub(crate) fn start(selected: &[String]) -> std::io::Result<Option<Arc<NetworkPool>>> {
        if selected.is_empty() || tokio::runtime::Handle::try_current().is_err() {
            return Ok(None);
        }
        let interfaces = interfaces()?;
        let chosen: Vec<NetworkInterface> = interfaces
            .into_iter()
            .filter(|iface| {
                selected
                    .iter()
                    .any(|id| id == &iface.id || id == &iface.name)
            })
            .collect();
        Ok(Self::from_interfaces(chosen))
    }

    /// Builds a pool from interfaces directly (also how tests make loopback networks).
    pub(crate) fn from_interfaces(interfaces: Vec<NetworkInterface>) -> Option<Arc<NetworkPool>> {
        let mut bridges = Vec::new();
        for iface in interfaces {
            match NetBridge::start(iface) {
                Ok(bridge) => bridges.push(bridge),
                Err(e) => tracing::warn!(error = %e, "cannot start a bridge for a network"),
            }
        }
        (!bridges.is_empty()).then(|| Arc::new(NetworkPool { bridges }))
    }

    /// The proxy for a worker: its network, by worker id.
    pub(crate) fn proxy_for(&self, worker: u32) -> Option<ProxyConfig> {
        let bridge = self.bridges.get(worker as usize % self.bridges.len())?;
        Some(bridge.proxy())
    }

    /// How many networks the download runs on.
    pub(crate) fn count(&self) -> usize {
        self.bridges.len()
    }

    /// Per-network progress, in the order the networks were selected.
    pub(crate) fn snapshot(&self) -> Vec<NetworkView> {
        self.bridges.iter().map(|b| b.view()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn workers_are_spread_over_the_networks() {
        let pool = NetworkPool::from_interfaces(vec![
            crate::net::bridge::loopback_interface("a", "127.0.0.1".parse().unwrap()),
            crate::net::bridge::loopback_interface("b", "127.0.0.2".parse().unwrap()),
        ])
        .unwrap();
        assert_eq!(pool.snapshot().len(), 2);
        let port = |w: u32| match pool.proxy_for(w).unwrap() {
            ProxyConfig::Socks5 { url, .. } => url,
            _ => unreachable!(),
        };
        assert_eq!(port(0), port(2));
        assert_ne!(port(0), port(1));
        assert_eq!(pool.snapshot().len(), 2);
    }

    #[test]
    fn an_empty_selection_has_no_pool() {
        assert!(NetworkPool::start(&[]).unwrap().is_none());
    }
}
