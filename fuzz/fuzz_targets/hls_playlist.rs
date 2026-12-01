//! An HLS playlist, as a site serves it, through variant listing, variant choice and track
//! building.
#![no_main]

use libfuzzer_sys::fuzz_target;
use prism_engine::Url;
use prism_engine::fuzzing::hls_playlist;

fuzz_target!(|text: &str| {
    let url = Url::parse("https://cdn.example.com/video/index.m3u8").expect("valid URL");
    hls_playlist(text, &url);
});
