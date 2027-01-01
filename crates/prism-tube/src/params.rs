//! The filter parameters of a search. YouTube packs them as a small protobuf message in base64.

use crate::model::*;
use base64::Engine;

/// Parameters for the search, None when nothing is filtered.
pub(crate) fn search(filter: &SearchFilter) -> Option<String> {
    let mut inner = Vec::new();
    let mut field = |number: u32, value: u8| {
        varint(&mut inner, number << 3);
        inner.push(value);
    };
    match filter.date {
        SearchDate::Any => {}
        SearchDate::Today => field(1, 2),
        SearchDate::ThisWeek => field(1, 3),
        SearchDate::ThisMonth => field(1, 4),
        SearchDate::ThisYear => field(1, 5),
    }
    match filter.kind {
        SearchKind::All => {}
        SearchKind::Videos => field(2, 1),
        SearchKind::Channels => field(2, 2),
        SearchKind::Playlists => field(2, 3),
        SearchKind::Movies => field(2, 4),
        SearchKind::Shorts => field(2, 9),
    }
    match filter.duration {
        SearchDuration::Any => {}
        SearchDuration::Short => field(3, 4),
        SearchDuration::Medium => field(3, 5),
        SearchDuration::Long => field(3, 2),
    }
    for feature in &filter.features {
        let number = match feature {
            SearchFeature::Hd => 4,
            SearchFeature::Subtitles => 5,
            SearchFeature::CreativeCommons => 6,
            SearchFeature::Live => 8,
            SearchFeature::FourK => 14,
            SearchFeature::Hdr => 25,
        };
        field(number, 1);
    }
    let mut message = Vec::new();
    if filter.sort == SearchSort::Popularity {
        message.extend([0x08, 3]);
    }
    if !inner.is_empty() {
        message.extend([0x12, inner.len() as u8]);
        message.extend(inner);
    }
    (!message.is_empty()).then(|| {
        base64::engine::general_purpose::URL_SAFE
            .encode(message)
            .replace('=', "%3D")
    })
}

fn varint(out: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Which rows a search of YouTube Music returns. The same values the site's own chips send.
pub(crate) fn music(kind: MusicKind) -> Option<&'static str> {
    Some(match kind {
        MusicKind::All => return None,
        MusicKind::Songs => "EgWKAQIIAWoSEAUQCRADEA4QBBAKEBUQEBAR",
        MusicKind::Videos => "EgWKAQIQAWoSEAUQCRADEA4QBBAKEBUQEBAR",
        MusicKind::Albums => "EgWKAQIYAWoSEAUQCRADEA4QBBAKEBUQEBAR",
        MusicKind::Artists => "EgWKAQIgAWoSEAUQCRADEA4QBBAKEBUQEBAR",
        MusicKind::FeaturedPlaylists => "EgeKAQQoADgBahIQBRAJEAMQDhAEEAoQFRAQEBE%3D",
        MusicKind::Playlists => "EgeKAQQoAEABahIQBRAJEAMQDhAEEAoQFRAQEBE%3D",
    })
}

/// The tab of a channel page.
pub(crate) fn tab(tab: ChannelTab) -> &'static str {
    match tab {
        ChannelTab::Home => "EghmZWF0dXJlZPIGBAoCMgA%3D",
        ChannelTab::Videos => "EgZ2aWRlb3PyBgQKAjoA",
        ChannelTab::Shorts => "EgZzaG9ydHPyBgUKA5oBAA%3D%3D",
        ChannelTab::Live => "EgdzdHJlYW1z8gYECgJ6AA%3D%3D",
        ChannelTab::Playlists => "EglwbGF5bGlzdHPyBgQKAkIA",
    }
}

/// Search inside a channel. Without a query it is the smallest page with the channel's header.
pub(crate) const TAB_SEARCH: &str = "EgZzZWFyY2jyBgQKAloA";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_values_as_the_site() {
        let kind = |kind| SearchFilter {
            kind,
            ..Default::default()
        };
        let feature = |f| SearchFilter {
            features: vec![f],
            ..Default::default()
        };
        assert_eq!(search(&SearchFilter::default()), None);
        for (filter, expected) in [
            (kind(SearchKind::Videos), "EgIQAQ%3D%3D"),
            (kind(SearchKind::Shorts), "EgIQCQ%3D%3D"),
            (kind(SearchKind::Channels), "EgIQAg%3D%3D"),
            (kind(SearchKind::Playlists), "EgIQAw%3D%3D"),
            (feature(SearchFeature::Live), "EgJAAQ%3D%3D"),
            (feature(SearchFeature::FourK), "EgJwAQ%3D%3D"),
            (feature(SearchFeature::Hdr), "EgPIAQE%3D"),
            (
                SearchFilter {
                    sort: SearchSort::Popularity,
                    ..Default::default()
                },
                "CAM%3D",
            ),
            (
                SearchFilter {
                    duration: SearchDuration::Medium,
                    ..Default::default()
                },
                "EgIYBQ%3D%3D",
            ),
            (
                SearchFilter {
                    date: SearchDate::ThisWeek,
                    ..Default::default()
                },
                "EgIIAw%3D%3D",
            ),
        ] {
            assert_eq!(search(&filter).as_deref(), Some(expected), "{filter:?}");
        }
    }
}
