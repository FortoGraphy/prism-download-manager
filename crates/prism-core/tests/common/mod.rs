//! What the tests of the core's work on a phone share.
#![allow(dead_code)]

use prism_core::events::CoreEvent;
use prism_core::manager::{Core, CoreOptions, Network, NewItem, StartMode};
use prism_core::model::Status;
use prism_testserver::{TestServer, sha256_hex};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::sync::broadcast;

pub const OFFLINE: Network = Network {
    online: false,
    metered: false,
};
pub const WIFI: Network = Network {
    online: true,
    metered: false,
};
pub const MOBILE: Network = Network {
    online: true,
    metered: true,
};

pub async fn core_at(data: &Path, dl: &Path) -> Core {
    let core = Core::start(CoreOptions {
        data_dir: data.to_path_buf(),
        ipc: false,
        clipboard: false,
    })
    .await
    .unwrap();
    core.update_settings(&serde_json::json!({
        "downloads": {"defaultDir": dl, "useCategoryFolders": false},
        "general": {"showCaptureDialog": false},
        "antivirus": {"enabled": false},
    }))
    .unwrap();
    core
}

pub async fn core_in(dir: &Path) -> Core {
    core_at(&dir.join("data"), &dir.join("dl")).await
}

pub fn sha256_file(path: &Path) -> String {
    sha256_hex(&std::fs::read(path).unwrap())
}

pub fn add(core: &Core, item: NewItem) -> String {
    core.add_items(vec![item], StartMode::Now).unwrap()[0]
        .id
        .clone()
}

pub fn link(url: String) -> NewItem {
    NewItem {
        url,
        ..Default::default()
    }
}

/// Polls until `ok`, with a generous limit for a busy machine.
pub async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    let begun = Instant::now();
    while !ok() {
        assert!(begun.elapsed() < Duration::from_secs(60), "{what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

pub async fn downloaded(core: &Core, id: &str, bytes: u64) {
    until("no progress", || core.item(id).unwrap().downloaded >= bytes).await;
}

/// The status of a download whose job has ended.
pub fn at_rest(core: &Core, id: &str) -> Option<Status> {
    let details = core.item_details(id)?;
    details.progress.is_none().then_some(details.item.status)
}

/// The file of a download that completes, or one that has already.
pub async fn completed(core: &Core, id: &str) -> PathBuf {
    until("not completed", || {
        let item = core.item(id).unwrap();
        assert_ne!(item.status, Status::Failed, "{:?}", item.error);
        item.status == Status::Completed
    })
    .await;
    core.item(id).unwrap().path()
}

/// Every event so far that `pick` wants.
pub fn events<T>(
    rx: &mut broadcast::Receiver<CoreEvent>,
    mut pick: impl FnMut(CoreEvent) -> Option<T>,
) -> Vec<T> {
    let mut out = Vec::new();
    loop {
        match rx.try_recv() {
            Ok(ev) => out.extend(pick(ev)),
            Err(broadcast::error::TryRecvError::Lagged(_)) => {}
            Err(_) => return out,
        }
    }
}

/// Bytes the server sent since its statistics were reset.
pub fn sent(server: &TestServer) -> u64 {
    server
        .stats()
        .connections
        .iter()
        .map(|c| c.bytes_sent)
        .sum()
}

/// What a folder holds, sorted.
pub fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|d| {
            d.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}
