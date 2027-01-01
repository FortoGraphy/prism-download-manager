//! Reading YouTube's answers by the names of their parts instead of by exact paths. The layout
//! around the parts changes often, their names rarely.

use serde_json::Value;

/// About how many bytes a text takes once it's read into a [`Value`]. An object needs hundreds of
/// them even when it's empty, so a prepared file can be a hundred times larger in the memory than
/// on the disk; the system would end the app with everything that runs.
pub(crate) fn weight(text: &[u8]) -> usize {
    const OBJECT: usize = 650;
    const VALUE: usize = 100;
    let mut sum = text.len();
    let (mut quoted, mut escaped) = (false, false);
    for byte in text {
        match byte {
            // No text goes over a line: an open quote ends the reading, and what is read line by
            // line (FreeTube) starts anew.
            b'\n' => (quoted, escaped) = (false, false),
            _ if escaped => escaped = false,
            b'\\' if quoted => escaped = true,
            b'"' => quoted = !quoted,
            _ if quoted => {}
            b'{' => sum += OBJECT,
            b'[' | b',' | b':' => sum += VALUE,
            _ => {}
        }
    }
    sum
}

/// Reads an answer from the network. None when it isn't JSON or is a trap, see [`weight`].
pub(crate) fn read(text: &[u8]) -> Option<Value> {
    /// A real page of 2.5 MB takes about a quarter.
    const MOST: usize = 256 * 1024 * 1024;
    if weight(text) > MOST {
        return None;
    }
    serde_json::from_slice(text).ok()
}

/// The value behind a chain of keys.
pub(crate) fn at<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().try_fold(v, |v, key| v.get(key))
}

/// The first value called `key`, at any depth.
pub(crate) fn find<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(map) => map
            .get(key)
            .or_else(|| map.values().find_map(|x| find(x, key))),
        Value::Array(list) => list.iter().find_map(|x| find(x, key)),
        _ => None,
    }
}

/// Every value called `key`, at any depth but not inside one another.
pub(crate) fn find_all<'a>(v: &'a Value, key: &str) -> Vec<&'a Value> {
    fn go<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
        match v {
            Value::Object(map) => {
                for (k, x) in map {
                    if k == key {
                        out.push(x);
                    } else {
                        go(x, key, out);
                    }
                }
            }
            Value::Array(list) => list.iter().for_each(|x| go(x, key, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    go(v, key, &mut out);
    out
}

pub(crate) fn find_str<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    find(v, key).and_then(Value::as_str)
}

/// A string field right in `v`.
pub(crate) fn str_of(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).and_then(tidy)
}

/// Text in any of YouTube's shapes: a plain string, `simpleText`, `content` or `runs`.
pub(crate) fn text(v: &Value) -> Option<String> {
    if let Some(s) = v.as_str() {
        return tidy(s);
    }
    for key in ["simpleText", "content"] {
        if let Some(s) = v.get(key).and_then(Value::as_str) {
            return tidy(s);
        }
    }
    let runs = v.get("runs")?.as_array()?;
    let joined: String = runs
        .iter()
        .filter_map(|r| r.get("text").and_then(Value::as_str))
        .collect();
    tidy(&joined)
}

/// The text of the field `key`.
pub(crate) fn text_of(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(text)
}

fn tidy(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

/// A number YouTube sends as a number or as a string.
pub(crate) fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.trim().parse().ok())
}

/// A channel id from a link in `v`.
pub(crate) fn channel_id(v: &Value) -> Option<String> {
    find_all(v, "browseEndpoint")
        .into_iter()
        .filter_map(|b| b.get("browseId")?.as_str())
        .find(|id| crate::link::is_channel_id(id))
        .map(str::to_string)
}

/// The token of a "show more" row, whichever of its shapes YouTube used.
pub(crate) fn token_in(v: &Value) -> Option<String> {
    let token = at(find(v, "continuationCommand")?, &["token"])
        // `continuationItemViewModel` nests one command in another of the same name.
        .or_else(|| {
            find(
                find(v, "continuationCommand")?.get("innertubeCommand")?,
                "token",
            )
        })?
        .as_str()?;
    (!token.is_empty()).then(|| token.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn text_in_every_shape() {
        assert_eq!(text(&json!(" a ")).as_deref(), Some("a"));
        assert_eq!(text(&json!({"simpleText": "b"})).as_deref(), Some("b"));
        assert_eq!(text(&json!({"content": "c"})).as_deref(), Some("c"));
        assert_eq!(
            text(&json!({"runs": [{"text": "1,599"}, {"text": " videos"}]})).as_deref(),
            Some("1,599 videos")
        );
        for empty in [json!({}), json!({"runs": []}), json!(3), json!("  ")] {
            assert_eq!(text(&empty), None);
        }
    }

    #[test]
    fn a_trap_weighs_what_it_takes() {
        // Seven bytes in the file, hundreds in the memory.
        let trap = format!("[{}]", vec![r#"{"":0}"#; 1000].join(","));
        assert!(weight(trap.as_bytes()) > 100 * trap.len());
        // Inside a text it's only a text, also behind an escaped quote.
        let text = r#"{"a":"{{{[[[,,,\\\"{{{"}"#;
        assert!(weight(text.as_bytes()) < 1000);
        // As large as a page may be.
        let page = format!("[{}]", vec![r#"{"":0}"#; 1_500_000].join(","));
        assert!(page.len() <= crate::net::PAGE);
        assert_eq!(read(page.as_bytes()), None);
        // FreeTube's files are read line by line, so a quote left open says nothing about the
        // lines behind it.
        let open = format!("{{\"\n{trap}");
        assert!(weight(open.as_bytes()) > 100 * trap.len());
        let real = include_bytes!("../tests/data/search.json");
        assert!(weight(real) < 25 * real.len());
        assert!(read(real).is_some());
        assert_eq!(read(b"{\"a\":"), None);
        assert_eq!(read(&b"{},".repeat(500_000)), None);
    }

    #[test]
    fn tokens_of_both_kinds_of_rows() {
        let old = json!({"continuationEndpoint": {"continuationCommand": {"token": "a"}}});
        let new = json!({"continuationCommand": {"innertubeCommand": {
            "continuationCommand": {"token": "b"}}}});
        let transcript =
            json!({"continuationEndpoint": {"getTranscriptEndpoint": {"params": "x"}}});
        assert_eq!(token_in(&old).as_deref(), Some("a"));
        assert_eq!(token_in(&new).as_deref(), Some("b"));
        assert_eq!(token_in(&transcript), None);
    }
}
