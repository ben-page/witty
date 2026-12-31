//! The JSON-backed [`ConsentStore`].

use crate::versioned::{JsonFormat, VersionedJsonFile, no_older_version};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use witty_core::AdapterId;
use witty_core::{ConsentState, ConsentStore, StoreError};

const FILE_NAME: &str = "agent-consent.json";

/// Stores the user's answers about agents' global integrations in `<dir>/agent-consent.json`
/// (`{"version":1,"items":[{"adapter":"claude-code","state":"never"}]}`). A missing file loads
/// empty; an unreadable one is moved aside and reported as [`StoreError::Corrupt`]. An answer whose
/// adapter id core rejects is dropped and logged; the other answers load.
pub struct JsonConsentStore {
    file: VersionedJsonFile<ConsentFormat>,
}

impl JsonConsentStore {
    /// A store keeping its file in `dir`.
    #[must_use]
    pub fn new(dir: &Path) -> Self {
        Self {
            file: VersionedJsonFile::new(dir.join(FILE_NAME)),
        }
    }
}

/// `agent-consent.json`, at version 1.
struct ConsentFormat;

impl JsonFormat for ConsentFormat {
    const VERSION: u32 = 1;
    const SAVES_BESIDE: bool = true;
    const MERGE: Option<crate::versioned::Merge<BodyDto>> = Some(merge_answers);
    type Body = BodyDto;

    fn migrate(from: u32, _body: Value) -> Result<Value, serde_json::Error> {
        // Version 1 is the first: no older version exists.
        Err(no_older_version(from))
    }
}

#[derive(Serialize, Deserialize)]
struct BodyDto {
    items: Vec<ItemDto>,
}

#[derive(Serialize, Deserialize)]
struct ItemDto {
    adapter: String,
    state: StateDto,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum StateDto {
    Added,
    Never,
}

/// Keep each answer unless the user answered the same question during the downgrade.
fn merge_answers(earlier: BodyDto, mut later: BodyDto) -> BodyDto {
    let mut answered = std::collections::HashSet::new();
    later.items.extend(earlier.items);
    later
        .items
        .retain(|item| answered.insert(item.adapter.clone()));
    later
}

impl From<ConsentState> for StateDto {
    fn from(s: ConsentState) -> Self {
        match s {
            ConsentState::Added => Self::Added,
            ConsentState::Never => Self::Never,
        }
    }
}

impl From<StateDto> for ConsentState {
    fn from(s: StateDto) -> Self {
        match s {
            StateDto::Added => Self::Added,
            StateDto::Never => Self::Never,
        }
    }
}

/// Most characters of a rejected adapter id written to the log.
const LOGGED_ID_CHARS: usize = 64;

/// A stored adapter id, if core accepts it; a rejected one is logged, for its answer is dropped.
pub(crate) fn adapter_id(stored: &str) -> Option<AdapterId> {
    AdapterId::new(stored)
        .inspect_err(|e| {
            // File text: Debug-quoted (it may hold control characters) and capped.
            let shown: String = stored.chars().take(LOGGED_ID_CHARS).collect();
            tracing::warn!(
                adapter = ?shown,
                adapter_bytes = stored.len(),
                error = %e,
                "dropped a stored consent answer core rejects"
            );
        })
        .ok()
}

impl ItemDto {
    /// The answer, if core accepts its adapter id.
    fn into_core(self) -> Option<(AdapterId, ConsentState)> {
        Some((adapter_id(&self.adapter)?, self.state.into()))
    }
}

impl ConsentStore for JsonConsentStore {
    fn load(&self) -> Result<Vec<(AdapterId, ConsentState)>, StoreError> {
        Ok(self.file.load()?.map_or_else(Vec::new, |b| {
            b.items.into_iter().filter_map(ItemDto::into_core).collect()
        }))
    }

    fn save(&self, items: &[(AdapterId, ConsentState)]) -> Result<(), StoreError> {
        self.file.save(&BodyDto {
            items: items
                .iter()
                .map(|(adapter, state)| ItemDto {
                    adapter: adapter.as_str().to_owned(),
                    state: (*state).into(),
                })
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests;
