//! iOS: downloads the system finishes while Prism doesn't run.
//!
//! When the app goes to the background and may not go on, it gives the rest of its plain file
//! downloads to a background `URLSession`. The core says what to ask for, takes the finished
//! pieces back and checks them; the app only carries files.

use crate::types::*;
use crate::{Prism, error_of, fail};
use prism_core::manager::NewItem;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Header {
    pub name: String,
    pub value: String,
}

/// What is left of a download, as a few requests for the system.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Handoff {
    pub id: String,
    pub file_name: String,
    pub total_size: u64,
    pub downloaded: u64,
    /// To send as `If-Range` with every request.
    pub if_range: Option<String>,
    /// Mobile data may be used.
    pub metered: bool,
    pub ranges: Vec<HandoffRange>,
}

/// One request. Only the body of a 206 answer (or of a 200 when the range is the whole file)
/// may come back through [`Prism::handoff_apply`].
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct HandoffRange {
    pub index: u32,
    pub url: String,
    pub headers: Vec<Header>,
    pub start: u64,
    /// The last byte, as in a `Range` header.
    pub end: u64,
}

/// A whole file the Share extension let the system download while Prism didn't run.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FetchedFile {
    pub url: String,
    pub path: String,
    /// From the server's answer, when it says.
    pub file_name: Option<String>,
    /// From a private tab: the list doesn't keep the address. See [`WebSession::private`].
    #[uniffi(default = false)]
    pub private: bool,
}

impl From<prism_core::manager::Handoff> for Handoff {
    fn from(h: prism_core::manager::Handoff) -> Self {
        Self {
            id: h.id,
            file_name: h.file_name,
            total_size: h.total_size,
            downloaded: h.downloaded,
            if_range: h.if_range,
            metered: h.metered,
            ranges: h
                .ranges
                .into_iter()
                .map(|r| HandoffRange {
                    index: r.index,
                    url: r.url,
                    headers: r
                        .headers
                        .into_iter()
                        .map(|(name, value)| Header { name, value })
                        .collect(),
                    start: r.start,
                    end: r.end,
                })
                .collect(),
        }
    }
}

#[uniffi::export]
impl Prism {
    /// Downloads worth handing over when Prism is about to be stopped: running and waiting plain
    /// files the system can finish, the biggest rest last, so the short ones finish first. Not
    /// what waits to save the battery, and nothing [`Self::handoff`] would refuse anyway, as far
    /// as can be told before a download stops.
    pub fn handoff_candidates(&self) -> Vec<String> {
        let mut list: Vec<(u64, String)> = self
            .core
            .bootstrap_items()
            .into_iter()
            .filter(|i| self.core.handoff_possible(&i.id))
            .map(|i| {
                let rest = i.size.unwrap_or(u64::MAX).saturating_sub(i.downloaded);
                (rest, i.id)
            })
            .collect();
        list.sort();
        list.into_iter().map(|(_, id)| id).collect()
    }

    /// Stops a download and says what the system should fetch. Nothing when only Prism can
    /// download it; then it goes on as before. A download takes three seconds at most to stop, or
    /// this fails and it goes on. To hand over several, call this for all of them at the same
    /// time: they stop together.
    pub async fn handoff(self: Arc<Self>, id: String) -> Result<Option<Handoff>, PrismError> {
        let me = self.clone();
        self.change(async move {
            Ok(me
                .core
                .handoff(&id)
                .await
                .map_err(error_of)?
                .map(Handoff::from))
        })
        .await
    }

    /// What the system has, also from before the app was restarted.
    pub fn handoffs(&self) -> Vec<Handoff> {
        self.core
            .handoffs()
            .into_iter()
            .map(Handoff::from)
            .collect()
    }

    /// Takes a finished piece; `start` is its first byte in the whole file. Returns the bytes
    /// still missing. The piece's file isn't needed afterwards.
    pub async fn handoff_apply(
        self: Arc<Self>,
        id: String,
        start: u64,
        path: String,
    ) -> Result<u64, PrismError> {
        let me = self.clone();
        self.change(async move {
            me.core
                .handoff_apply(&id, start, &PathBuf::from(path))
                .await
                .map_err(error_of)
        })
        .await
    }

    /// The system is done or gave up: Prism downloads what is missing and finishes the file.
    pub async fn handoff_finish(self: Arc<Self>, id: String) -> Result<(), PrismError> {
        let me = self.clone();
        self.change(async move { me.core.handoff_finish(&id).await.map_err(error_of) })
            .await
    }

    /// The user paused a download the system has: it is Prism's again and stays paused, with what
    /// was applied so far. The app cancels the system's tasks itself.
    pub async fn handoff_cancel(self: Arc<Self>, id: String) -> Result<(), PrismError> {
        let me = self.clone();
        self.change(async move { me.core.handoff_cancel(&id).await.map_err(error_of) })
            .await
    }

    /// Puts a file the Share extension had downloaded into the list, as if Prism had done it.
    pub async fn adopt_fetched(self: Arc<Self>, file: FetchedFile) -> Result<Item, PrismError> {
        let me = self.clone();
        self.change(async move {
            let path = PathBuf::from(&file.path);
            if !path.is_file() {
                return Err(fail("The file is no longer there.", Fix::Retry));
            }
            let name = file
                .file_name
                .map(|n| prism_core::manager::sanitize_name(&n))
                .filter(|n| !n.trim().is_empty());
            let item = me
                .core
                .adopt_file(
                    NewItem {
                        url: file.url,
                        file_name: name,
                        ..Default::default()
                    },
                    &path,
                )
                .await
                .map_err(error_of)?;
            me.forget_pages(file.private, [&item.id]);
            Ok(me
                .item_view(&item.id)
                .unwrap_or_else(|| me.view(&item, None)))
        })
        .await
    }
}
