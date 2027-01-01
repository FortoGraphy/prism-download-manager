//! Prism Send: files, folders and text to nearby devices on the same network.
//!
//! Speaks the open LocalSend protocol (v2) over HTTPS, so phones and computers with any app that
//! speaks it can send and receive; between two Prisms big files also go over several connections
//! at once.

mod client;
mod discovery;
pub mod fsutil;
mod history;
pub mod identity;
pub mod model;
pub mod names;
pub mod net;
mod outgoing;
pub mod proto;
mod server;
mod service;
#[cfg(test)]
extern crate self as prism_send; // for examples/common, which the tests use
#[cfg(test)]
mod tests;
mod unfinished;

pub use model::*;
pub use service::{Events, SendConfig, SendItem, SendService};
