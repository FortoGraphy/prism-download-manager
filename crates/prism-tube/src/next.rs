//! The `next` tokens the app holds between two pages. YouTube has a token per kind of list, each
//! for another address, so the kind is written in front and one method can continue them all.

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Next {
    Search(String),
    MusicSearch(String),
    Browse(String),
    MusicBrowse(String),
    /// The rest of a channel's tab. Its rows don't say whose they are, so the token does.
    Channel {
        id: String,
        name: String,
        token: String,
    },
    /// Related videos.
    Watch(String),
    /// The queue of YouTube Music.
    MusicWatch(String),
    /// A whole page of YouTube Music behind the "More" of a shelf.
    MusicPage {
        id: String,
        params: String,
    },
    /// A mix goes on from its last video.
    Mix {
        id: String,
        last: String,
        index: u32,
    },
}

impl Next {
    pub fn encode(&self) -> String {
        match self {
            Next::Search(t) => format!("s|{t}"),
            Next::MusicSearch(t) => format!("ms|{t}"),
            Next::Browse(t) => format!("b|{t}"),
            Next::MusicBrowse(t) => format!("mb|{t}"),
            Next::Channel { id, name, token } => {
                format!("c|{id}|{}|{token}", name.replace('|', " "))
            }
            Next::Watch(t) => format!("w|{t}"),
            Next::MusicPage { id, params } => format!("mp|{id}|{params}"),
            Next::MusicWatch(t) => format!("mw|{t}"),
            Next::Mix { id, last, index } => format!("q|{id}|{last}|{index}"),
        }
    }

    pub fn decode(text: &str) -> Option<Self> {
        let (kind, rest) = text.split_once('|')?;
        let token = || rest.to_string();
        Some(match kind {
            "s" => Next::Search(token()),
            "ms" => Next::MusicSearch(token()),
            "b" => Next::Browse(token()),
            "mb" => Next::MusicBrowse(token()),
            "c" => {
                let mut parts = rest.splitn(3, '|');
                Next::Channel {
                    id: parts.next()?.to_string(),
                    name: parts.next()?.to_string(),
                    token: parts.next()?.to_string(),
                }
            }
            "w" => Next::Watch(token()),
            "mw" => Next::MusicWatch(token()),
            "mp" => {
                let (id, params) = rest.split_once('|')?;
                Next::MusicPage {
                    id: id.to_string(),
                    params: params.to_string(),
                }
            }
            "q" => {
                let mut parts = rest.split('|');
                Next::Mix {
                    id: parts.next()?.to_string(),
                    last: parts.next()?.to_string(),
                    index: parts.next()?.parse().ok()?,
                }
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        for next in [
            Next::Search("a|b".into()),
            Next::MusicSearch("t".into()),
            Next::Browse("4qmF".into()),
            Next::MusicBrowse("t".into()),
            Next::Channel {
                id: "UCx".into(),
                name: "Živě a česky".into(),
                token: "4qm%3D".into(),
            },
            Next::Watch("t".into()),
            Next::MusicWatch("t".into()),
            Next::MusicPage {
                id: "MPADUC".into(),
                params: "ggMI%3D".into(),
            },
            Next::Mix {
                id: "RDx".into(),
                last: "dQw4w9WgXcQ".into(),
                index: 25,
            },
        ] {
            assert_eq!(Next::decode(&next.encode()), Some(next));
        }
        for odd in ["", "s", "x|y", "q|a|b", "q|a|b|c", "c|a|b"] {
            assert_eq!(Next::decode(odd), None, "{odd}");
        }
    }
}
