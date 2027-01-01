//! # prism-engine
//!
//! The download engine of Prism: dynamic multi-connection HTTP(S) and FTP(S) downloads with
//! IDM-style work stealing, crash-safe resume, live speed limiting, mirrors, authentication,
//! proxies, checksums, plus HLS and DASH stream downloads.
//!
//! ```no_run
//! # async fn demo() -> Result<(), prism_engine::EngineError> {
//! use prism_engine::{DownloadRequest, Engine, EngineConfig};
//!
//! let engine = Engine::new(EngineConfig::default());
//! let req = DownloadRequest::new("https://example.com/file.zip".parse().unwrap(), "/downloads");
//! let handle = engine.start(req, None, vec![]);
//! let mut events = handle.events();
//! tokio::spawn(async move { while let Ok(ev) = events.recv().await { println!("{ev:?}") } });
//! // Persist `handle.checkpoint().await` every few seconds for crash safety.
//! let done = handle.wait().await?;
//! println!("saved {} ({} bytes)", done.path.display(), done.size);
//! # Ok(()) }
//! ```
//!
//! See the crate README for the design (segmentation, connection handling, resume contract).

#![warn(missing_docs)]

mod adopt;
mod backoff;
mod checksum;
mod config;
mod encoding;
mod engine;
mod error;
pub mod filename;
mod ftp;
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;
mod handoff;
mod hostlimits;
mod http;
mod job;
mod limiter;
mod media;
mod parts;
mod progress;
mod request;
mod resume;
mod segmented;
pub mod site;
mod small;
mod space;
mod speed;
mod storage;
pub mod toolhost;
mod transfer;
pub mod util;
pub mod zone;

pub use config::EngineConfig;
pub use engine::{Engine, OpenAnswer};
pub use error::EngineError;
pub use handoff::DirectRequest;
pub use hostlimits::HostLimit;
pub use http::one_request_only;
pub use http::remote::{RemoteFile, RemoteStream};
pub use job::DownloadHandle;
pub use limiter::{MAX_ACQUIRE, RateLimiter};
pub use media::{FindFfmpeg, VariantInfo, chosen_variant, list_variants};
pub use parts::remove_part_file;
pub use progress::{
    Completed, DownloadEvent, DownloadState, ProbeInfo, ProgressSnapshot, SegmentStatus,
    SegmentView,
};
pub use request::{
    AuthScheme, ChecksumAlgo, ConflictPolicy, Credentials, Destination, DownloadRequest,
    ExpectedChecksum, HttpMethod, HttpPreference, MediaKind, MediaRequest, ProxyConfig,
    VariantProbeRequest, VariantSelection,
};
pub use resume::{MediaResumeState, RESUME_STATE_VERSION, ResumeKind, ResumeState, SegmentState};
#[cfg(debug_assertions)]
#[doc(hidden)]
pub use segmented::disk::pretend;
pub use segmented::disk::{nothing_lost, read_from_the_disk};
pub use small::{SmallFile, SmallResponse, fetch_small, fetch_small_file};
pub use space::SpaceClaim;
pub use storage::{
    FileMark, file_mark, name_when_free, rename_no_replace, rename_numbered, rename_over,
    same_file, same_place, sync_dir_of, when_free, without_case,
};
pub use url::Url;
