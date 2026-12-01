//! Entry points for the fuzz targets in `fuzz/`, behind the `fuzzing` feature. The manifest
//! parsers are crate-private: these functions reach them the way a media job does, without
//! making them part of the public API. Each one panics when a result breaks a bound the
//! engine promises, so the fuzzer reports it like any other crash.

use url::Url;

use crate::VariantSelection;
use crate::media::limits::MAX_TRACK_URL_BYTES;
use crate::media::{MediaPlan, Track, TrackKind, dash, hls};

/// One selection per branch of the variant choice.
fn selections() -> [VariantSelection; 4] {
    [
        VariantSelection::Best,
        VariantSelection::MaxHeight(480),
        VariantSelection::Index(0),
        VariantSelection::Index(1),
    ]
}

/// The URL budget is what keeps a small manifest from expanding into gigabytes of segment
/// URLs; a track that holds more than it means a code path no longer charges it.
fn check_track(track: &Track) {
    let bytes: usize = track.segments.iter().map(|s| s.url.as_str().len()).sum();
    assert!(
        bytes <= MAX_TRACK_URL_BYTES,
        "track {:?} holds {bytes} bytes of segment URLs",
        track.id
    );
}

fn check_plan(plan: &MediaPlan) {
    plan.tracks.iter().for_each(check_track);
}

/// Lists the variants of an MPD, then plans a download of it for each selection.
pub fn dash_manifest(text: &str, url: &Url) {
    let _ = dash::list_variants(text, url);
    if let Ok(mpd) = dash_mpd_core::parse(text) {
        for sel in selections() {
            if let Ok(plan) = dash::plan_from_mpd(&mpd, url, sel) {
                check_plan(&plan);
            }
        }
    }
}

/// Expands a `SegmentTemplate` string. A number identifier takes at least six bytes of the
/// template (`$Time$`) and prints at most the widest field, and `$RepresentationID$` takes
/// eighteen, so the expansion grows by a fixed factor whatever the format widths say.
pub fn dash_template(tpl: &str, rep_id: &str, number: u64, time: u64, bandwidth: u64) {
    let Ok(out) = dash::fill_template(tpl, rep_id, number, time, bandwidth) else {
        return;
    };
    // `u64::MAX` has 20 digits, the most an unpadded number field can print.
    let field = dash::MAX_FORMAT_WIDTH.max(20);
    let bound = tpl.len() * field.div_ceil(6) + tpl.len() / 18 * rep_id.len();
    assert!(
        out.len() <= bound,
        "template of {} bytes expanded to {} bytes",
        tpl.len(),
        out.len()
    );
}

/// Lists the variants of an HLS playlist, then either picks a variant (master playlist) or
/// builds the track (media playlist), as an HLS job does once the playlist is fetched.
pub fn hls_playlist(text: &str, url: &Url) {
    let _ = hls::list_variants(text, url);
    match m3u8_rs::parse_playlist_res(text.as_bytes()) {
        Ok(m3u8_rs::Playlist::MasterPlaylist(master)) => {
            let variants: Vec<_> = master.variants.iter().filter(|v| !v.is_i_frame).collect();
            for sel in selections() {
                if let Ok(i) = hls::choose_variant(&variants, sel) {
                    assert!(i < variants.len(), "variant {i} of {}", variants.len());
                }
            }
        }
        Ok(m3u8_rs::Playlist::MediaPlaylist(media)) => {
            if let Ok(track) = hls::build_track(url.to_string(), TrackKind::Main, text, &media, url)
            {
                check_track(&track);
            }
        }
        Err(_) => {}
    }
}
