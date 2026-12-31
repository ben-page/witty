//! The JSON-backed [`MessagingStore`].

use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use witty_core::messaging::AgentProcess;
use witty_core::{
    MessagingAnswer, MessagingAnswers, MessagingStore, ProcessClock, ServerEntry, StoreError,
};

use crate::consent::{StateDto, adapter_id};
use crate::versioned::{JsonFormat, VersionedJsonFile, no_older_version};

const FILE_NAME: &str = "agent-messaging-consent.json";

/// Stores the user's answers about messages between agents in `<dir>/agent-messaging-consent.json`
/// (`{"version":1,"items":[{"adapter":"codex","state":"added","set_up":{"command":["/usr/bin/witty-server","mcp",
/// "codex"]},"since":{"boot":"…","ticks":7},"reloaded":true}]}`).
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    handed_over_by: Option<ProcessDto>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    missed: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct ProcessDto {
    pid: u32,
    start_ticks: u64,
}

#[derive(Serialize, Deserialize)]
struct ItemDto {
    adapter: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    state: Option<StateDto>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    changing: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    told: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    set_up: Option<EntryDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    since: Option<ClockDto>,
    #[serde(default)]
    reloaded: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    users_rules: Vec<String>,
}

#[derive(Serialize, Deserialize)]
struct EntryDto {
    command: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    runtime_dir: Option<String>,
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
            state: self.state.map(Into::into),
            changing: self.changing,
            told: self.told,
            set_up: self.set_up.map(|e| ServerEntry {
                command: e.command,
                runtime_dir: e.runtime_dir,
            }),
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
            state: a.state.map(Into::into),
            changing: a.changing,
            told: a.told,
            set_up: a.set_up.as_ref().map(|e| EntryDto {
                command: e.command.clone(),
                runtime_dir: e.runtime_dir.clone(),
            }),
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
    fn load(&self) -> Result<MessagingAnswers, StoreError> {
        let Some(body) = self.file.load()? else {
            return Ok(MessagingAnswers::default());
        };
        let items = body.items.into_iter().filter_map(ItemDto::into_core);
        Ok(MessagingAnswers {
            items: items.collect(),
            handed_over_by: body.handed_over_by.map(|p| AgentProcess {
                pid: p.pid,
                start_ticks: p.start_ticks,
            }),
            missed: body.missed.iter().filter_map(|a| adapter_id(a)).collect(),
        })
    }

    fn save(&self, answers: &MessagingAnswers) -> Result<(), StoreError> {
        self.file.save(&BodyDto {
            items: answers.items.iter().map(ItemDto::from).collect(),
            handed_over_by: answers.handed_over_by.map(|p| ProcessDto {
                pid: p.pid,
                start_ticks: p.start_ticks,
            }),
            missed: answers
                .missed
                .iter()
                .map(|a| a.as_str().to_owned())
                .collect(),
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
            state: Some(state),
            ..MessagingAnswer::new(AdapterId::new(adapter).unwrap())
        }
    }

    fn answers(items: Vec<MessagingAnswer>) -> MessagingAnswers {
        MessagingAnswers {
            items,
            ..MessagingAnswers::default()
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
        assert_eq!(
            store.load().unwrap(),
            MessagingAnswers::default(),
            "missing"
        );
        let answers = answers(vec![
            answer("claude-code", ConsentState::Added),
            answer("codex", ConsentState::Never),
        ]);
        store.save(&answers).unwrap();
        assert_eq!(store.load().unwrap(), answers);
        let hooks = JsonConsentStore::new(dir.path());
        assert_eq!(hooks.load().unwrap(), Vec::new(), "the other answers");

        let file = dir.path().join(FILE_NAME);
        fs::write(&file, "{ not json").unwrap();
        assert!(matches!(store.load(), Err(StoreError::Corrupt(_))));
        let newer = r#"{"version": 2, "items": [{"adapter": "codex", "state": "added"}]}"#;
        fs::write(&file, newer).unwrap();
        assert_eq!(store.load().unwrap(), MessagingAnswers::default(), "newer");
    }

    /// Only the kind has to be there. An id that core rejects drops its answer alone.
    #[test]
    fn an_answer_without_the_rest_loads() {
        let dir = tempfile::tempdir().unwrap();
        let bare = r#"{"version": 1, "items": [{"adapter": "Bad Id", "state": "added"},
            {"adapter": "codex", "state": "added"}, {"adapter": "pi", "changing": true}]}"#;
        fs::write(dir.path().join(FILE_NAME), bare).unwrap();
        let loaded = JsonMessagingStore::new(dir.path()).load().unwrap();
        let changing = MessagingAnswer {
            changing: true,
            ..MessagingAnswer::new(AdapterId::new("pi").unwrap())
        };
        assert_eq!(
            loaded.items,
            [answer("codex", ConsentState::Added), changing]
        );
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
            .save(&answers(vec![off.clone()]))
            .unwrap();
        let newer = VersionedJsonFile::<Future<AnswersFormat, 2>>::new(main);
        let merged = newer.load().unwrap().unwrap().items;
        let merged: Vec<_> = merged.into_iter().filter_map(ItemDto::into_core).collect();
        assert_eq!(merged, [off, answer("keep", ConsentState::Added)]);
    }
}
