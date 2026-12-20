use std::collections::HashMap;

use witty_core::AgentSessionId;

use super::uuid;
use crate::jsonl::JsonLines;

const MAX_INDEX_BYTES: usize = 4 * 1024 * 1024;

/// The last complete record for each thread wins on rename. A partial index
/// cannot establish uniqueness, so exceeding the cap disables matching until reset.
#[derive(Default)]
pub(super) struct Index {
    bytes: usize,
    lines: JsonLines,
    names: HashMap<String, String>,
}

impl Index {
    pub(super) fn append(&mut self, bytes: &[u8]) {
        self.bytes = self.bytes.saturating_add(bytes.len());
        if self.bytes > MAX_INDEX_BYTES {
            self.names.clear();
            self.lines.reset();
            return;
        }
        self.lines.feed(bytes, |line| {
            if let Ok(row) = serde_json::from_slice::<serde_json::Value>(line)
                && let Some(id) = row["id"].as_str().filter(|id| uuid(id))
                && let Some(name) = row["thread_name"].as_str()
            {
                self.names.insert(id.to_owned(), name.to_owned());
            }
        });
    }

    pub(super) fn unique(&self, name: &str) -> Option<AgentSessionId> {
        let mut ids = self.names.iter().filter(|(_, n)| n.as_str() == name);
        let (id, _) = ids.next()?;
        if ids.next().is_some() {
            return None;
        }
        AgentSessionId::new(id).ok()
    }
}
