//! Bounds on what a manifest can make Prism hold in memory. The manifest itself is at most
//! `MAX_MANIFEST` bytes, but a plan copies parts of it into every segment (the base URL, the
//! expansion of a template), so the plan needs bounds of its own.

use url::Url;

use crate::error::EngineError;

/// Most segments in one track. Real streams have a few thousand.
pub(crate) const MAX_SEGMENTS: u64 = 200_000;

/// Most bytes of URLs one track may hold: 200,000 segments with 300-byte URLs still fit.
pub(crate) const MAX_TRACK_URL_BYTES: usize = 64 << 20;

pub(crate) fn too_many_segments() -> EngineError {
    EngineError::Unsupported {
        message: format!("more than {MAX_SEGMENTS} segments"),
    }
}

/// Running total of the URL bytes a track holds, checked against [`MAX_TRACK_URL_BYTES`].
#[derive(Debug, Default)]
pub(crate) struct UrlBudget {
    used: usize,
}

impl UrlBudget {
    /// Counts `url` against the budget; fails once the track would go past it.
    pub(crate) fn charge(&mut self, url: &Url) -> Result<(), EngineError> {
        self.used = self.used.saturating_add(url.as_str().len());
        if self.used > MAX_TRACK_URL_BYTES {
            return Err(EngineError::Unsupported {
                message: format!(
                    "segment URLs taking more than {} MiB",
                    MAX_TRACK_URL_BYTES >> 20
                ),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_fails_past_the_limit() {
        let url = Url::parse(&format!("https://h/{}", "a".repeat(1 << 20))).unwrap();
        let mut budget = UrlBudget::default();
        for _ in 0..MAX_TRACK_URL_BYTES / url.as_str().len() {
            budget.charge(&url).unwrap();
        }
        assert!(matches!(
            budget.charge(&url),
            Err(EngineError::Unsupported { .. })
        ));
    }
}
