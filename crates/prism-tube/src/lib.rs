//! # prism-tube
//!
//! Everything Prism Tube shows, without an account:
//!
//! * [`Client`]: search, videos, comments, channels, playlists and music from YouTube's public
//!   web interface, the feed of subscribed channels, and SponsorBlock segments.
//! * [`Library`]: subscriptions, watch and search history and playlists on the device (SQLite),
//!   with import from Google Takeout, NewPipe, FreeTube and OPML.
//!
//! Stream addresses are not part of it, yt-dlp finds those elsewhere. When YouTube asks for a
//! sign-in, an age check or proof that a person is asking, the crate reports it and stops there.
//!
//! All public types are plain (owned fields, simple enums), so UniFFI can pass them on as they
//! are. Times are Unix milliseconds, durations and positions whole seconds.

mod client;
mod complete;
mod error;
mod feed;
mod json;
pub mod library;
mod link;
mod model;
mod net;
mod next;
mod numbers;
mod params;
mod parse;
mod sponsorblock;
#[cfg(test)]
mod testserver;
mod thumbs;

pub use client::{Client, ClientConfig};
pub use error::{LibraryError, Result, TubeError};
pub use library::Library;
pub use link::{Target, is_youtube_link, parse_link};
pub use model::*;
pub use net::http_builder;
pub use thumbs::video_thumbnail;

/// Now, as Unix milliseconds.
pub(crate) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
