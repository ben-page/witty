//! The JSON-backed [`MessagingStore`].

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use witty_core::{MessagingAnswer, MessagingStore, ProcessClock, StoreError};

use crate::consent::{StateDto, adapter_id};
use crate::versioned::{JsonFormat, VersionedJsonFile, no_older_version};

const FILE_NAME: &str = "agent-messaging-consent.json";

/// Stores the user's answers about messages between agents in `<dir>/agent-messaging-consent.json`
/// (`{"version":1,"items":[{"adapter":"codex","state":"added","since":{"boot":"…","ticks":7},"reloaded":true}]}`).
/// The rules are those of [`JsonConsentStore`](crate::JsonConsentStore), whose file it never touches.
pub struct JsonMessagingStore {
    file: VersionedJsonFile<AnswersFormat>,
}

impl JsonMessagingStore {
    /// A store keeping its file in `dir`.
    #[must_use]
    pub fn new(dir: &Path) -> Self {
        Self {
            file: VersionedJsonFile::new(dir.join(FILE_NAME)),
        }
    }
}

/// `agent-messaging-consent.json`, at version 1.
struct AnswersFormat;

impl JsonFormat for AnswersFormat {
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    since: Option<ClockDto>,
    #[serde(default)]
    reloaded: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    users_rules: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct ClockDto {
    boot: String,
    ticks: u64,
}

/// Keeps each answer unless the user answered the same question during the downgrade.
fn merge_answers(earlier: BodyDto, mut later: BodyDto) -> BodyDto {
    let mut answered = std::collections::HashSet::new();
    later.items.extend(earlier.items);
    later
        .items
        .retain(|item| answered.insert(item.adapter.clone()));
    later
}

impl ItemDto {
    /// The answer, if core accepts its adapter id.
    fn into_core(self) -> Option<MessagingAnswer> {
        Some(MessagingAnswer {
            adapter: adapter_id(&self.adapter)?,
            state: self.state.into(),
            since: self.since.map(|c| ProcessClock {
                boot: c.boot,
                ticks: c.ticks,
            }),
            reloaded: self.reloaded,
            users_rules: self.users_rules,
        })
    }
}

impl From<&MessagingAnswer> for ItemDto {
    fn from(a: &MessagingAnswer) -> Self {
        Self {
            adapter: a.adapter.as_str().to_owned(),
            state: a.state.into(),
            since: a.since.as_ref().map(|c| ClockDto {
                boot: c.boot.clone(),
                ticks: c.ticks,
            }),
            reloaded: a.reloaded,
            users_rules: a.users_rules.clone(),
        }
    }
}

impl MessagingStore for JsonMessagingStore {
    fn load(&self) -> Result<Vec<MessagingAnswer>, StoreError> {
        Ok(self.file.load()?.map_or_else(Vec::new, |b| {
            b.items.into_iter().filter_map(ItemDto::into_core).collect()
        }))
    }

    fn save(&self, answers: &[MessagingAnswer]) -> Result<(), StoreError> {
        self.file.save(&BodyDto {
            items: answers.iter().map(ItemDto::from).collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use witty_core::conformance::{Retention, messaging_store_conformance};
    use witty_core::{AdapterId, ConsentState, ConsentStore};

    use super::*;
    use crate::JsonConsentStore;
    use crate::versioned::Future;

    fn answer(adapter: &str, state: ConsentState) -> MessagingAnswer {
        MessagingAnswer {
            adapter: AdapterId::new(adapter).unwrap(),
            state,
            since: None,
            reloaded: false,
            users_rules: Vec::new(),
        }
    }

    #[test]
    fn it_meets_the_store_contract() {
        let mut dirs = Vec::new();
        messaging_store_conformance(
            || {
                let dir = tempfile::tempdir().unwrap();
                let store = JsonMessagingStore::new(dir.path());
                dirs.push(dir);
                store
            },
            Retention::Keeps,
        );
    }

    /// The answers about messages are kept apart from those about the global integrations. No answer is read out of a
    /// file that is missing, damaged or newer.
    #[test]
    fn the_answers_have_a_file_of_their_own() {
        let dir = tempfile::tempdir().unwrap();
        let store = JsonMessagingStore::new(dir.path());
        assert_eq!(store.load().unwrap(), Vec::new(), "missing");
        let answers = vec![
            answer("claude-code", ConsentState::Added),
            answer("codex", ConsentState::Never),
        ];
        store.save(&answers).unwrap();
        assert_eq!(store.load().unwrap(), answers);
        let hooks = JsonConsentStore::new(dir.path());
        assert_eq!(hooks.load().unwrap(), Vec::new(), "the other answers");

        let file = dir.path().join(FILE_NAME);
        fs::write(&file, "{ not json").unwrap();
        assert!(matches!(store.load(), Err(StoreError::Corrupt(_))));
        let newer = r#"{"version": 2, "items": [{"adapter": "codex", "state": "added"}]}"#;
        fs::write(&file, newer).unwrap();
        assert_eq!(store.load().unwrap(), Vec::new(), "newer");
    }

    /// Only the answer has to be there. An id that core rejects drops its answer alone.
    #[test]
    fn an_answer_without_the_rest_loads() {
        let dir = tempfile::tempdir().unwrap();
        let bare = r#"{"version": 1, "items": [{"adapter": "Bad Id", "state": "added"},
            {"adapter": "codex", "state": "added"}]}"#;
        fs::write(dir.path().join(FILE_NAME), bare).unwrap();
        let loaded = JsonMessagingStore::new(dir.path()).load().unwrap();
        assert_eq!(loaded, [answer("codex", ConsentState::Added)]);
    }

    #[test]
    fn an_answer_given_in_a_downgrade_wins() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join(FILE_NAME);
        let first = r#"{"version":2,"generation":5,"items":[
            {"adapter":"keep","state":"added"},{"adapter":"change","state":"added"}]}"#;
        fs::write(&main, first).unwrap();
        let off = answer("change", ConsentState::Never);
        JsonMessagingStore::new(dir.path())
            .save(std::slice::from_ref(&off))
            .unwrap();
        let newer = VersionedJsonFile::<Future<AnswersFormat, 2>>::new(main);
        let merged = newer.load().unwrap().unwrap().items;
        let merged: Vec<_> = merged.into_iter().filter_map(ItemDto::into_core).collect();
        assert_eq!(merged, [off, answer("keep", ConsentState::Added)]);
    }
}
