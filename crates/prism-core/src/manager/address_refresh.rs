use super::{Core, jobs};
use crate::model::{DownloadItem, ItemKind, Status, now_ms};
use anyhow::{Result, anyhow};
use prism_engine::{HttpMethod, ResumeState};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use url::Url;

const CLAIM_TIMEOUT: Duration = Duration::from_secs(15);
const SESSION_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(PartialEq, Eq)]
enum Phase {
    Opening,
    Waiting,
    Unmatched,
    Checking(String),
    Accepted(String),
    Failed,
}

pub(super) struct Session {
    token: String,
    browser: Option<String>,
    item: DownloadItem,
    page: Url,
    expires: Instant,
    phase: Phase,
}

impl Session {
    fn active(&self) -> bool {
        self.expires > Instant::now()
            && matches!(
                self.phase,
                Phase::Opening | Phase::Waiting | Phase::Unmatched | Phase::Checking(_)
            )
    }
}

fn http_url(value: &str) -> Option<Url> {
    let mut url = Url::parse(value).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    url.set_fragment(None);
    Some(url)
}

fn same_resource(old: &Url, new: &Url) -> bool {
    if old.origin() != new.origin() || old.path() != new.path() {
        return false;
    }
    if old.query() == new.query() {
        return true;
    }
    let Some(host) = old.host_str() else {
        return false;
    };
    let prefix = if host == "storage.googleapis.com" || host.ends_with(".storage.googleapis.com") {
        "X-Goog-"
    } else if host.strip_suffix(".amazonaws.com").is_some_and(|endpoint| {
        let mut labels = endpoint.rsplit('.');
        labels.next() == Some("s3") || labels.next() == Some("s3")
    }) {
        "X-Amz-"
    } else {
        return false;
    };
    {
        let signature = format!("{prefix}Signature");
        let parameters = [
            "Algorithm",
            "Credential",
            "Date",
            "Expires",
            "Signature",
            "SignedHeaders",
            "Security-Token",
        ]
        .map(|field| format!("{prefix}{field}"));
        let unsigned = |url: &Url| -> Option<Vec<String>> {
            let mut has_signature = false;
            let mut resource = Vec::new();
            for piece in url.query()?.split('&') {
                let name = piece.split_once('=').map_or(piece, |(name, _)| name);
                has_signature |= name == signature;
                if !parameters.iter().any(|parameter| parameter == name) {
                    resource.push(piece.to_owned());
                }
            }
            has_signature.then_some(resource)
        };
        if let (Some(old), Some(new)) = (unsigned(old), unsigned(new))
            && old == new
        {
            return true;
        }
    }
    false
}

fn eligible(item: &DownloadItem) -> bool {
    !item.trashed
        && item.kind == ItemKind::Http
        && matches!(item.status, Status::Paused | Status::Failed)
        && item.resume.is_some()
}

impl Core {
    /// Returns the session token and opens only a static loopback landing page.
    pub fn begin_address_refresh(&self, id: &str) -> Result<(String, String)> {
        let port = self
            .ipc_port()
            .ok_or_else(|| anyhow!("Browser integration is unavailable"))?;
        let mut state = self.0.state.lock();
        if state.address_refresh.as_ref().is_some_and(|session| {
            session.active() && state.items.get(&session.item.id) == Some(&session.item)
        }) {
            return Err(anyhow!("Another address refresh is already waiting"));
        }
        let item = state
            .items
            .get(id)
            .filter(|item| eligible(item))
            .filter(|_| !state.jobs.contains_key(id) && !state.starting.contains(id))
            .ok_or_else(|| anyhow!("This download needs a manually entered address"))?;
        let req = item
            .request
            .as_ref()
            .ok_or_else(|| anyhow!("No source page is available"))?;
        let page = req
            .get("sourcePage")
            .and_then(Value::as_str)
            .and_then(|s| http_url(s).map(|_| Url::parse(s).expect("validated URL")))
            .ok_or_else(|| anyhow!("No source page is available"))?;
        let resume: ResumeState = serde_json::from_value(item.resume.clone().unwrap())?;
        if !state.settings.capture.enabled
            || !resume.resumable
            || resume
                .etag
                .as_deref()
                .is_none_or(|tag| !tag.starts_with('"') || !tag.ends_with('"'))
        {
            return Err(anyhow!("This download needs a manually entered address"));
        }
        let token = uuid::Uuid::new_v4().simple().to_string();
        let landing = format!("http://127.0.0.1:{port}/v1/address-refresh#{token}");
        state.address_refresh = Some(Session {
            token: token.clone(),
            browser: None,
            item: item.clone(),
            page,
            expires: Instant::now() + CLAIM_TIMEOUT,
            phase: Phase::Opening,
        });
        Ok((token, landing))
    }

    pub fn address_refresh_status(&self, token: &str) -> &'static str {
        let state = self.0.state.lock();
        let Some(session) = state
            .address_refresh
            .as_ref()
            .filter(|session| session.token == token)
        else {
            return "failed";
        };
        if matches!(session.phase, Phase::Accepted(_)) {
            return "accepted";
        }
        if !session.active() || state.items.get(&session.item.id) != Some(&session.item) {
            return "failed";
        }
        match session.phase {
            Phase::Opening => "opening",
            Phase::Waiting => "waiting",
            Phase::Unmatched => "unmatched",
            Phase::Checking(_) => "checking",
            _ => "failed",
        }
    }

    /// Cancel the session. Returns true if the browser already handed off the replacement.
    pub fn cancel_address_refresh(&self, token: &str) -> bool {
        let mut state = self.0.state.lock();
        if let Some(session) = state
            .address_refresh
            .as_mut()
            .filter(|session| session.token == token)
        {
            if matches!(session.phase, Phase::Accepted(_)) {
                return true;
            }
            if session.active() {
                session.phase = Phase::Failed;
            }
        }
        false
    }

    pub(super) async fn handle_address_refresh(&self, msg: &Value) -> Value {
        let get = |key| msg.get(key).and_then(Value::as_str).unwrap_or_default();
        let token = get("token");
        let browser = get("browserClaim");
        let attempt = get("id");
        let declined = |matched| json!({"ok": true, "accepted": false, "matched": matched});
        if browser.len() != 36
            || uuid::Uuid::parse_str(browser).is_err()
            || attempt.is_empty()
            || msg.get("incognito").and_then(Value::as_bool) != Some(false)
        {
            return declined(true);
        }
        let settings = self.settings();
        let (page, item) = {
            let mut state = self.0.state.lock();
            let Some(session) = state
                .address_refresh
                .as_mut()
                .filter(|session| session.token == token)
            else {
                return declined(true);
            };
            if get("type") == "refreshOpen" {
                if session.active() && session.phase == Phase::Opening {
                    session.phase = Phase::Waiting;
                    session.browser = Some(browser.to_owned());
                    session.expires = Instant::now() + SESSION_TIMEOUT;
                    return json!({"ok": true, "pageUrl": session.page});
                }
                return declined(true);
            }
            if session.browser.as_deref() != Some(browser) {
                return declined(true);
            }
            if get("type") == "refreshCancel" {
                if session.active() {
                    session.phase = Phase::Failed;
                }
                return declined(true);
            }
            if session.expires > Instant::now()
                && matches!(&session.phase, Phase::Accepted(id) if id == attempt)
            {
                return json!({"ok": true, "accepted": true, "matched": true});
            }
            if !session.active() || !matches!(session.phase, Phase::Waiting | Phase::Unmatched) {
                return declined(true);
            }
            (session.page.clone(), session.item.clone())
        };

        let Some(page_url) = http_url(get("pageUrl")) else {
            return declined(true);
        };
        let Some(original) = http_url(get("url")) else {
            return declined(false);
        };
        let effective = if get("finalUrl").is_empty() {
            original.clone()
        } else if let Some(url) = http_url(get("finalUrl")) {
            url
        } else {
            return declined(true);
        };
        let Ok(resume) = serde_json::from_value::<ResumeState>(item.resume.clone().unwrap()) else {
            return declined(true);
        };
        let previous = resume.final_url.as_ref().unwrap_or(&resume.url);
        if page_url.origin() != page.origin() || !same_resource(previous, &effective) {
            if let Some(session) = self
                .0
                .state
                .lock()
                .address_refresh
                .as_mut()
                .filter(|s| s.token == token && s.active() && s.phase == Phase::Waiting)
            {
                session.phase = Phase::Unmatched;
            }
            return declined(false);
        }
        let deadline = msg.get("deadline").and_then(Value::as_i64).unwrap_or(0);
        let remaining = deadline.saturating_sub(now_ms()).min(6000);
        if remaining <= 0
            || get("method") != "GET"
            || !settings.capture.enabled
            || self.excluded_site(&[
                Some(page_url.as_str()),
                Some(original.as_str()),
                Some(effective.as_str()),
            ])
        {
            return declined(true);
        }
        let mut replacement = item.clone();
        let Some(request) = replacement.request.as_mut().and_then(Value::as_object_mut) else {
            return declined(true);
        };
        let cookies = if original == effective {
            get("cookies")
        } else {
            get("finalUrlCookies")
        };
        let referrer = http_url(get("referrer")).filter(|url| url.origin() == page.origin());
        let origin = msg
            .pointer("/headers/Origin")
            .and_then(Value::as_str)
            .filter(|origin| *origin == page.origin().ascii_serialization());
        let headers: Vec<_> = origin.into_iter().map(|value| ("Origin", value)).collect();
        request.insert("url".into(), json!(effective));
        request.insert(
            "cookies".into(),
            json!(Some(cookies).filter(|value| !value.is_empty())),
        );
        request.insert("referer".into(), json!(referrer));
        request.insert(
            "user_agent".into(),
            json!(Some(get("userAgent")).filter(|value| !value.is_empty())),
        );
        request.insert("headers".into(), json!(headers));
        request.insert("strict_resume".into(), json!(true));
        if previous.origin() != resume.url.origin() {
            request.remove("auth");
        }
        replacement.url = effective.to_string();
        replacement.final_url = None;
        replacement.referer = referrer.map(Into::into);
        replacement.resume = Some(json!(resume.clone().with_url(effective)));
        let Ok(req) = jobs::build_request(&replacement, &settings) else {
            return declined(true);
        };
        if req.method != HttpMethod::Get {
            return declined(true);
        }

        {
            let mut state = self.0.state.lock();
            if !state
                .items
                .get(&item.id)
                .is_some_and(|current| current == &item)
                || state.jobs.contains_key(&item.id)
                || state.starting.contains(&item.id)
            {
                return declined(true);
            }
            let Some(session) = state.address_refresh.as_mut().filter(|s| {
                s.token == token
                    && s.active()
                    && matches!(s.phase, Phase::Waiting | Phase::Unmatched)
            }) else {
                return declined(true);
            };
            session.phase = Phase::Checking(attempt.to_owned());
        }
        let resume = resume.with_url(req.url.clone());
        let prepared = tokio::time::timeout(
            Duration::from_millis(remaining as u64),
            self.0.engine.prepare_refresh(req, resume),
        )
        .await
        .ok()
        .and_then(Result::ok);
        let limiters = jobs::limiters_for(self, &replacement);
        replacement.status = Status::Connecting;
        replacement.error = None;
        replacement.last_try_at = Some(now_ms());
        {
            let mut state = self.0.state.lock();
            let current = state.settings.capture.enabled
                && state.items.get(&item.id) == Some(&item)
                && !state.jobs.contains_key(&item.id)
                && !state.starting.contains(&item.id);
            let limit = state.settings.downloads.max_simultaneous as usize;
            let slot = limit == 0
                || state
                    .items
                    .values()
                    .filter(|item| item.status.is_active() || state.jobs.contains_key(&item.id))
                    .count()
                    < limit;
            let Some(session) = state.address_refresh.as_mut().filter(|s| {
                s.token == token
                    && s.active()
                    && matches!(&s.phase, Phase::Checking(id) if id == attempt)
            }) else {
                return declined(true);
            };
            let Some(prepared) = prepared
                .filter(|_| current && slot && now_ms() < deadline)
                .and_then(prism_engine::PreparedRefresh::reserve_part)
            else {
                session.phase = Phase::Failed;
                return declined(true);
            };
            if self.0.db.upsert_download(&replacement).is_err() {
                session.phase = Phase::Failed;
                return declined(true);
            }
            session.phase = Phase::Accepted(attempt.to_owned());
            state.items.insert(item.id.clone(), replacement.clone());
            self.emit(crate::events::CoreEvent::ItemUpdated(replacement.clone()));
            let job = jobs::track_engine(self, &replacement, prepared.start(limiters));
            state.jobs.insert(item.id.clone(), job);
        }
        super::platform_keep_awake(self);
        json!({"ok": true, "accepted": true, "matched": true})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signing_parameters_do_not_hide_a_different_resource() {
        let old = Url::parse(
            "https://bucket.s3.us-west-2.amazonaws.com/file?versionId=1&X-Amz-Signature=old",
        )
        .unwrap();
        let new = Url::parse(
            "https://bucket.s3.us-west-2.amazonaws.com/file?versionId=1&X-Amz-Signature=new",
        )
        .unwrap();
        assert!(same_resource(&old, &new));
        assert!(!same_resource(
            &old,
            &Url::parse(
                "https://bucket.s3.us-west-2.amazonaws.com/file?versionId=2&X-Amz-Signature=new"
            )
            .unwrap()
        ));
        assert!(!same_resource(
            &old,
            &Url::parse("https://other.test/file?versionId=1&X-Amz-Signature=new").unwrap()
        ));
    }
}
