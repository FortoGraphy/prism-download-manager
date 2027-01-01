//! Comments. YouTube sends the threads as a skeleton of keys and the texts next to it in one
//! big list (`frameworkUpdates`).

use super::Context;
use crate::json::*;
use crate::model::*;
use crate::numbers::count;
use crate::thumbs::thumbnail;
use serde_json::{Value, json};
use std::collections::HashMap;

/// The first page, further pages, replies and another order all have the same form.
pub(crate) fn page(v: &Value, cx: Context) -> CommentPage {
    let texts: HashMap<&str, &Value> = v
        .get("frameworkUpdates")
        .map(|f| find_all(f, "payload"))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| {
            let entity = p.as_object()?.values().next()?;
            Some((entity.get("key")?.as_str()?, entity))
        })
        .collect();

    let rows: Vec<&Value> = [
        "onResponseReceivedEndpoints",
        "onResponseReceivedActions",
        "onResponseReceivedCommands",
    ]
    .iter()
    .filter_map(|key| v.get(key))
    .flat_map(|x| find_all(x, "continuationItems"))
    .filter_map(Value::as_array)
    .flatten()
    .collect();

    let mut out = CommentPage::default();
    for row in rows {
        if let Some(header) = row.get("commentsHeaderRenderer") {
            out.count = text_of(header, "countText")
                .or_else(|| text_of(header, "commentsCount"))
                .and_then(|t| count(&t, cx.language));
            out.sorts = sorts(header);
        } else if row.get("continuationItemRenderer").is_some() {
            out.next = token_in(row);
        } else if let Some(comment) = comment(row, &texts, cx) {
            out.comments.push(comment);
        }
    }
    out
}

fn sorts(header: &Value) -> Vec<SortChoice> {
    let Some(items) = find(header, "subMenuItems").and_then(Value::as_array) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|i| {
            Some(SortChoice {
                label: text_of(i, "title")?,
                token: token_in(i)?,
                selected: i.get("selected").and_then(Value::as_bool) == Some(true),
            })
        })
        .collect()
}

/// A thread, or a single reply.
fn comment(row: &Value, texts: &HashMap<&str, &Value>, cx: Context) -> Option<Comment> {
    let thread = row.get("commentThreadRenderer");
    let mut keys = thread.unwrap_or(row).get("commentViewModel")?;
    // In threads the model is wrapped once more.
    keys = keys.get("commentViewModel").unwrap_or(keys);
    let entity = |key: &str| texts.get(keys.get(key)?.as_str()?).copied();
    let words = entity("commentKey")?;
    let properties = words.get("properties")?;
    let author = words.get("author")?;
    let toolbar = words.get("toolbar").cloned().unwrap_or_else(|| json!({}));
    let flag = |v: &Value, key: &str| v.get(key).and_then(Value::as_bool) == Some(true);
    let likes_text = str_of(&toolbar, "likeCountNotliked");
    let replies = thread.and_then(|t| t.get("replies"));
    Some(Comment {
        id: str_of(properties, "commentId").or_else(|| str_of(keys, "commentId"))?,
        text: super::video::plain_text(properties.get("content")?),
        author: str_of(author, "displayName")
            .or_else(|| {
                let address = find_str(author, "canonicalBaseUrl")?;
                Some(address.trim_start_matches('/').to_string())
            })
            .unwrap_or_default(),
        author_id: str_of(author, "channelId"),
        author_avatar: str_of(author, "avatarThumbnailUrl")
            .and_then(|url| thumbnail(&json!({"thumbnails": [{"url": url}]}))),
        author_verified: flag(author, "isVerified") || flag(author, "isArtist"),
        by_owner: flag(author, "isCreator"),
        published_text: str_of(properties, "publishedTime"),
        likes: likes_text.as_deref().and_then(|t| count(t, cx.language)),
        likes_text,
        hearted: entity("toolbarStateKey")
            .and_then(|t| t.get("heartState")?.as_str())
            .is_some_and(|s| s.ends_with("_HEARTED")),
        pinned: keys.get("pinnedText").is_some(),
        reply_count: toolbar
            .get("replyCount")
            .and_then(|n| number(n).or_else(|| count(n.as_str()?, cx.language)))
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0),
        replies: replies.and_then(token_in),
    })
}
