//! Signed links that stop working (#324): the extension looks for a new link on the video's page,
//! and the download goes on with what it already has.
use super::{Core, DownloadItem, ItemKind, ItemPatch, Status, now_ms};
use crate::events::CoreEvent;
use prism_engine::EngineError;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// The extension looks every few seconds while it is connected.
const PICKED_UP: Duration = Duration::from_secs(45);
/// Reading the page and asking for its files; others may come first.
const ANSWER: Duration = Duration::from_secs(300);
/// New links in a row that brought nothing: then it isn't the link's age.
const TRIES: u32 = 3;

#[derive(Default)]
pub(crate) struct FreshLinks {
    /// Last time an extension that can do this asked (ms since epoch): without one, a download
    /// whose link expired just fails.
    seen: i64,
    asks: HashMap<String, Ask>,
}

struct Ask {
    tries: u32,
    /// What was there when the link failed: more of it since then means that the new one worked.
    downloaded: u64,
    /// Which question this is: a timer or a "none" for an earlier one says nothing about it.
    n: u64,
    /// Whether the browser has it.
    told: bool,
    waiting: bool,
    /// What the download failed with, for when there is no new link.
    error: String,
}

fn refused(error: &str) -> bool {
    [
        EngineError::LinkExpired,
        EngineError::Http { status: 403 },
        EngineError::Http { status: 410 },
    ]
    .iter()
    .any(|e| e.user_message() == error)
}

/// The page to ask, for a file the video button found on one and whose link did work. Never for a
/// private window, and not without a size, which tells that the new link is for the same file.
fn page_of(item: &DownloadItem) -> Option<&str> {
    let media = item.media.as_ref().filter(|m| !m.private)?;
    let page = media.page_url.as_deref()?;
    let u = url::Url::parse(page).ok()?;
    (item.kind == ItemKind::Http
        && item.downloaded > 0
        && item.size.is_some()
        && matches!(u.scheme(), "http" | "https")
        && page != item.url)
        .then_some(page)
}

impl Core {
    /// Whether a download that just failed gets another link; else it has failed for good.
    pub(super) fn asks_for_link(&self, id: &str) -> bool {
        static QUESTIONS: AtomicU64 = AtomicU64::new(1);
        let Some(item) = self.item(id).filter(|i| {
            !i.trashed
                && i.status == Status::Failed
                && i.error.as_deref().is_some_and(refused)
                && page_of(i).is_some_and(|p| !self.excluded_site(&[Some(p), Some(&i.url)]))
        }) else {
            return false;
        };
        let n = QUESTIONS.fetch_add(1, Ordering::Relaxed);
        {
            let mut links = self.0.fresh_links.lock();
            let tries = links
                .asks
                .get(id)
                .filter(|a| a.downloaded == item.downloaded)
                .map_or(0, |a| a.tries);
            if tries >= TRIES || now_ms() - links.seen > PICKED_UP.as_millis() as i64 {
                links.asks.remove(id);
                return false;
            }
            links.asks.insert(
                id.into(),
                Ask {
                    tries: tries + 1,
                    downloaded: item.downloaded,
                    n,
                    told: false,
                    waiting: true,
                    error: item.error.clone().unwrap_or_default(),
                },
            );
        }
        tracing::info!("the link of {id} stopped working: asking the browser for a new one");
        // It waits, as one in a queue does; nothing starts it before the answer.
        self.with_item(id, |i| {
            i.status = Status::Queued;
            i.error = None;
            i.link_step = Some(1);
        });
        let (core, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            for (wait, told) in [(PICKED_UP, false), (ANSWER, true)] {
                tokio::time::sleep(wait).await;
                let open = core
                    .0
                    .fresh_links
                    .lock()
                    .asks
                    .get(&id)
                    .is_some_and(|a| a.waiting && a.n == n && a.told == told);
                if open {
                    core.no_new_link(&id, "the browser didn't answer");
                    return;
                }
            }
        });
        true
    }

    fn no_new_link(&self, id: &str, why: &str) {
        let Some(ask) = self.0.fresh_links.lock().asks.remove(id) else {
            return;
        };
        tracing::info!("no new link for {id}: {why}");
        let item = self.with_item(id, |i| {
            i.link_step = None;
            // Not paused or started meanwhile.
            (i.status == Status::Queued).then(|| {
                i.status = Status::Failed;
                i.error = Some(ask.error);
                i.clone()
            })
        });
        if let Some(item) = item.flatten() {
            self.tell_failed(item);
        }
    }

    /// Those that wait for an answer: no queue starts them.
    pub(super) fn waiting_for_links(&self) -> HashSet<String> {
        let links = self.0.fresh_links.lock();
        links
            .asks
            .iter()
            .filter(|(_, a)| a.waiting)
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Paused, or started by hand while it waits: that counts anew.
    pub(super) fn forget_question(&self, id: &str) {
        let mut links = self.0.fresh_links.lock();
        if links.asks.get(id).is_some_and(|a| a.waiting) {
            links.asks.remove(id);
        }
    }

    /// For the extension: the pages it should get a new link from. Each is told once.
    pub(super) fn links_wanted(&self) -> Value {
        let ids: Vec<String> = {
            let mut links = self.0.fresh_links.lock();
            links.seen = now_ms();
            links
                .asks
                .iter()
                .filter(|(_, a)| a.waiting && !a.told)
                .map(|(id, _)| id.clone())
                .collect()
        };
        let wanted: Vec<Value> = ids
            .into_iter()
            .filter_map(|id| {
                let item = self
                    .item(&id)
                    .filter(|i| !i.trashed && i.status == Status::Queued);
                let n = {
                    let mut links = self.0.fresh_links.lock();
                    if item.is_none() {
                        links.asks.remove(&id);
                    }
                    let ask = links.asks.get_mut(&id)?;
                    ask.told = true;
                    ask.n
                };
                let item = item?;
                self.with_item(&id, |i| i.link_step = Some(2));
                Some(json!({
                    "id": id, "n": n, "pageUrl": page_of(&item)?, "url": item.url, "size": item.size,
                    "quality": item.media.as_ref().and_then(|m| m.quality.clone()),
                }))
            })
            .collect();
        json!({"ok": true, "wanted": wanted})
    }

    /// The new link, or that the page gave none.
    pub(super) fn new_link(&self, msg: &Value) -> Value {
        let s = |key: &str| {
            msg.get(key)
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
        };
        let gone = json!({"ok": false, "error": {"code": "not_wanted", "message": "Prism doesn't wait for this link"}});
        let Some(id) = s("downloadId") else {
            return gone;
        };
        let n = msg.get("n").and_then(Value::as_u64);
        if !self
            .0
            .fresh_links
            .lock()
            .asks
            .get(id)
            .is_some_and(|a| a.waiting && n == Some(a.n))
        {
            return gone;
        }
        let url = s("url")
            .filter(|u| url::Url::parse(u).is_ok_and(|u| matches!(u.scheme(), "http" | "https")));
        let Some(url) = url else {
            let why: String = s("why").unwrap_or("no link").chars().take(200).collect();
            self.no_new_link(id, &why);
            return json!({"ok": true});
        };
        if self
            .item(id)
            .is_none_or(|i| i.trashed || i.status != Status::Queued)
        {
            self.forget_question(id);
            return gone;
        }
        let patch = ItemPatch {
            url: Some(url.into()),
            ..Default::default()
        };
        if let Err(e) = self.update_item(id, patch) {
            self.no_new_link(id, &format!("{e:#}"));
            return gone;
        }
        self.with_item(id, |i| {
            i.link_step = Some(3);
            if let Some(r) = i.request.as_mut().and_then(Value::as_object_mut) {
                r.insert("cookies".into(), json!(s("cookies")));
                if let Some(ua) = s("userAgent") {
                    r.insert("user_agent".into(), json!(ua));
                }
            }
        });
        if let Some(a) = self.0.fresh_links.lock().asks.get_mut(id) {
            a.waiting = false;
        }
        tracing::info!("{id} goes on with a new link");
        self.start_items(&[id.to_string()]);
        json!({"ok": true})
    }

    pub(super) fn tell_failed(&self, item: DownloadItem) {
        let s = self.settings();
        if s.sounds.enabled && s.sounds.on_failed {
            self.emit(CoreEvent::PlaySound {
                kind: "failed".into(),
            });
        }
        self.emit(CoreEvent::Failed(item));
    }
}
