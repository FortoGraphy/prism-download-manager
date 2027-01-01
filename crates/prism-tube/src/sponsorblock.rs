//! SponsorBlock, the database of sponsored parts made by viewers.
//!
//! The server is asked only for the first four characters of the video id's hash and answers
//! with all videos that share them, so it doesn't learn which one is being watched.

use crate::model::{SponsorAction, SponsorCategory, SponsorSegment};
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::Url;

fn category_id(category: SponsorCategory) -> &'static str {
    match category {
        SponsorCategory::Sponsor => "sponsor",
        SponsorCategory::SelfPromo => "selfpromo",
        SponsorCategory::Interaction => "interaction",
        SponsorCategory::Intro => "intro",
        SponsorCategory::Outro => "outro",
        SponsorCategory::Preview => "preview",
        SponsorCategory::Hook => "hook",
        SponsorCategory::Filler => "filler",
        SponsorCategory::MusicOfftopic => "music_offtopic",
        SponsorCategory::Highlight => "poi_highlight",
    }
}

pub(crate) fn address(video_id: &str, categories: &[SponsorCategory]) -> Option<Url> {
    let hash = hex::encode(Sha256::digest(video_id));
    let names: Vec<&str> = categories.iter().map(|c| category_id(*c)).collect();
    Url::parse_with_params(
        &format!("https://sponsor.ajay.app/api/skipSegments/{}", &hash[..4]),
        [
            ("categories", serde_json::to_string(&names).ok()?),
            ("actionTypes", r#"["skip","mute","poi"]"#.to_string()),
        ],
    )
    .ok()
}

/// The segments of this one video, by time.
pub(crate) fn parse(v: &Value, video_id: &str, wanted: &[SponsorCategory]) -> Vec<SponsorSegment> {
    let mut out: Vec<SponsorSegment> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter(|video| video.get("videoID").and_then(Value::as_str) == Some(video_id))
        .filter_map(|video| video.get("segments")?.as_array())
        .flatten()
        .filter_map(|s| segment(s, wanted))
        .collect();
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

fn segment(v: &Value, wanted: &[SponsorCategory]) -> Option<SponsorSegment> {
    let name = v.get("category")?.as_str()?;
    let category = *wanted.iter().find(|c| category_id(**c) == name)?;
    let times = v.get("segment")?.as_array()?;
    let (start, end) = (times.first()?.as_f64()?, times.get(1)?.as_f64()?);
    let action = match v.get("actionType").and_then(Value::as_str) {
        Some("mute") => SponsorAction::Mute,
        Some("poi") => SponsorAction::Point,
        None | Some("skip") => SponsorAction::Skip,
        Some(_) => return None,
    };
    let sane = start >= 0.0 && (end > start || action == SponsorAction::Point);
    sane.then_some(SponsorSegment {
        start,
        end,
        category,
        action,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_start_of_the_hash_leaves_the_device() {
        let url = address("dQw4w9WgXcQ", &[SponsorCategory::Sponsor]).unwrap();
        assert_eq!(url.path(), "/api/skipSegments/5f6b");
        assert!(!url.as_str().contains("dQw4w9WgXcQ"));
        assert!(url.as_str().contains("sponsor"));
    }

    #[test]
    fn other_videos_and_odd_segments_are_left_out() {
        let v = json!([
            {"videoID": "someoneelse", "segments": [{"category": "sponsor", "segment": [0, 5]}]},
            {"videoID": "dQw4w9WgXcQ", "segments": [
                {"category": "outro", "actionType": "skip", "segment": [200.5, 212]},
                {"category": "sponsor", "actionType": "skip", "segment": [10, 20.25]},
                {"category": "sponsor", "actionType": "full", "segment": [0, 0]},
                {"category": "sponsor", "actionType": "skip", "segment": [9, 3]},
                {"category": "intro", "actionType": "skip", "segment": [0, 5]},
                {"category": "poi_highlight", "actionType": "poi", "segment": [43, 43]},
                {"category": "sponsor"},
            ]},
        ]);
        let wanted = [
            SponsorCategory::Sponsor,
            SponsorCategory::Outro,
            SponsorCategory::Highlight,
        ];
        let found = parse(&v, "dQw4w9WgXcQ", &wanted);
        let starts: Vec<f64> = found.iter().map(|s| s.start).collect();
        assert_eq!(starts, [10.0, 43.0, 200.5]);
        assert_eq!(found[1].action, SponsorAction::Point);
        assert!(parse(&json!({"error": 1}), "dQw4w9WgXcQ", &wanted).is_empty());
    }
}
