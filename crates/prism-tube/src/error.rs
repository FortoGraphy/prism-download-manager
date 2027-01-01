//! What can go wrong, each with a sentence the app can show as it is.

use crate::library::file;
use serde::{Deserialize, Serialize};

pub type Result<T> = std::result::Result<T, TubeError>;

/// Why the online part couldn't answer.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum TubeError {
    #[error("Prism can't reach YouTube. Check the internet connection.")]
    Offline,
    #[error("The answer took too long. Try it again.")]
    Timeout,
    /// A bot check, a consent page or a sign-in for everything. Prism only reports it.
    #[error(
        "YouTube wants to confirm that you're not a bot or asks you to sign in. Try again later or on another network."
    )]
    Blocked,
    #[error("This doesn't exist on YouTube, or it was removed.")]
    NotFound,
    #[error("This is private. Only people the owner invited can see it.")]
    Private,
    #[error("This video is age-restricted. YouTube shows it only to signed-in adults.")]
    AgeRestricted,
    /// Blocked in the country, members only, removed for copyright… `reason` is YouTube's own
    /// sentence in the content language.
    #[error("YouTube doesn't offer this: {reason}")]
    Unavailable { reason: String },
    #[error("YouTube has a problem right now (error {status}). Try again in a moment.")]
    Server { status: u16 },
    /// The answer came but Prism couldn't read it.
    #[error("YouTube changed something and Prism couldn't read the answer. An update may help.")]
    Changed,
}

/// Why the library on the device couldn't do something.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum LibraryError {
    #[error("The library of Prism Tube couldn't be read or saved: {detail}")]
    Storage { detail: String },
    /// The file itself is broken. Nothing else is reported this way: only such a file may be
    /// replaced by a new one.
    #[error("The file with the library of Prism Tube is damaged: {detail}")]
    Damaged { detail: String },
    #[error("There isn't enough space on the device to save the library of Prism Tube.")]
    NoSpace,
    #[error("This playlist no longer exists.")]
    NoSuchPlaylist,
    #[error("This group no longer exists.")]
    NoSuchGroup,
    #[error("Enter a name.")]
    EmptyName,
    #[error("A group with this name already exists.")]
    NameTaken,
    #[error("The built-in playlists can't be renamed or deleted.")]
    BuiltIn,
    #[error("The file couldn't be opened: {detail}")]
    Open { detail: String },
    #[error("The file is too big to be a list of subscriptions or playlists.")]
    TooLarge,
    /// Not a format Prism knows; `hint` says why and what to do instead.
    #[error("{hint}")]
    Unreadable { hint: String },
}

impl From<rusqlite::Error> for LibraryError {
    fn from(e: rusqlite::Error) -> Self {
        let detail = e.to_string();
        match e.sqlite_error_code() {
            _ if file::is_damaged(&e) => LibraryError::Damaged { detail },
            Some(rusqlite::ErrorCode::DiskFull) => LibraryError::NoSpace,
            _ => LibraryError::Storage { detail },
        }
    }
}
