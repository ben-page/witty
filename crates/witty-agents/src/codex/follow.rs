//! Resolve a single dated rollout under the configured sessions directory.

use std::path::Path;
use witty_core::{AgentInput, AgentOutput, AgentSessionId};

use super::rollout::Rollout;

const DEPTH: u8 = 3;

#[derive(Default)]
pub(super) enum Follow {
    #[default]
    Idle,
    Searching(Search),
    Watching {
        path: String,
        parser: Rollout,
        offset: u64,
        replay_until: u64,
    },
}

pub(super) struct Search {
    root: String,
    suffix: String,
    id: AgentSessionId,
    tool_retries: u8,
    pending: bool,
}

impl Search {
    fn request(&self) -> AgentOutput {
        AgentOutput::FindNested {
            root: self.root.clone(),
            depth: DEPTH,
            suffix: self.suffix.clone(),
        }
    }
}

impl Follow {
    pub(super) fn find(&mut self, sessions: &Path, id: AgentSessionId, out: &mut Vec<AgentOutput>) {
        let Some(root) = sessions.to_str() else {
            return;
        };
        let search = Search {
            root: root.to_owned(),
            suffix: format!("-{id}.jsonl"),
            id,
            // Allow a pre/post pair to race file creation. A one-time title
            // confirmation can still retry after the tool budget runs out.
            tool_retries: 2,
            pending: true,
        };
        out.push(search.request());
        *self = Self::Searching(search);
    }

    pub(super) fn retry(&mut self, tool: bool, out: &mut Vec<AgentOutput>) {
        if let Self::Searching(search) = self
            && !search.pending
        {
            if tool {
                if search.tool_retries == 0 {
                    return;
                }
                search.tool_retries -= 1;
            }
            out.push(search.request());
            search.pending = true;
        }
    }

    pub(super) fn stop(&mut self, out: &mut Vec<AgentOutput>) {
        if let Self::Watching { path, .. } = std::mem::take(self) {
            out.push(AgentOutput::Unwatch { path });
        }
    }

    pub(super) fn active(&self) -> bool {
        matches!(self,Self::Watching{parser,..} if parser.active())
    }

    pub(super) fn replaying(&self) -> bool {
        matches!(self, Self::Watching { offset, replay_until, .. } if offset < replay_until)
    }

    pub(super) fn replay(&mut self, out: &mut Vec<AgentOutput>) {
        if let Self::Watching {
            path,
            parser,
            offset,
            replay_until,
        } = self
        {
            parser.reset();
            // A watch reads one chunk per poll. Restore live hooks only once
            // the parser has caught up to the old position.
            *replay_until = std::mem::take(offset);
            out.push(AgentOutput::Watch { path: path.clone() });
        }
    }

    pub(super) fn handle(&mut self, input: AgentInput) -> Vec<AgentOutput> {
        match (&mut *self, input) {
            (
                Self::Searching(search),
                AgentInput::FoundNested {
                    root,
                    depth: DEPTH,
                    suffix,
                    paths,
                },
            ) if search.pending && search.root == root && search.suffix == suffix => {
                if paths.is_empty() {
                    search.pending = false;
                    return vec![];
                }
                let mut matches = paths.into_iter().filter(|p| valid_path(p, &root, &suffix));
                let Some(path) = matches.next().filter(|_| matches.next().is_none()) else {
                    *self = Self::Idle;
                    return vec![];
                };
                *self = Self::Watching {
                    path: path.clone(),
                    parser: Rollout::new(search.id.clone()),
                    offset: 0,
                    replay_until: 0,
                };
                vec![AgentOutput::Watch { path }]
            }
            (
                Self::Watching {
                    path,
                    parser,
                    offset,
                    replay_until,
                },
                AgentInput::FileAppended { path: file, bytes },
            ) if *path == file => {
                *offset += bytes.len() as u64;
                let events = parser.feed(&bytes).into_iter();
                let mut out: Vec<_> = events.map(AgentOutput::Activity).collect();
                // What is read again was told the first time.
                if *offset > *replay_until {
                    let idle = parser.idle_changes().iter();
                    out.extend(idle.map(|i| AgentOutput::Idle(*i)));
                }
                out
            }
            (
                Self::Watching {
                    path,
                    parser,
                    offset,
                    replay_until,
                },
                AgentInput::FileReset { path: file },
            ) if *path == file => {
                *offset = 0;
                *replay_until = 0;
                parser.reset();
                vec![AgentOutput::ActivityReset]
            }
            _ => vec![],
        }
    }
}

// YYYY/MM/DD/rollout-YYYY-MM-DDTHH-MM-SS-<thread>.jsonl
fn valid_path(path: &str, root: &str, suffix: &str) -> bool {
    let Some(relative) = path.strip_prefix(root).and_then(|s| s.strip_prefix('/')) else {
        return false;
    };
    let mut parts = relative.split('/');
    let (Some(y), Some(m), Some(d), Some(file), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return false;
    };
    let Some(time) = file
        .strip_prefix(&format!("rollout-{y}-{m}-{d}T"))
        .and_then(|s| s.strip_suffix(suffix))
    else {
        return false;
    };
    let number = |s: &str, lo: u8, hi: u8| {
        s.len() == 2
            && s.as_bytes()[0].is_ascii_digit()
            && s.parse::<u8>().is_ok_and(|n| (lo..=hi).contains(&n))
    };
    let mut clock = time.split('-');
    y.len() == 4
        && y.bytes().all(|b| b.is_ascii_digit())
        && number(m, 1, 12)
        && number(d, 1, 31)
        && clock.next().is_some_and(|v| number(v, 0, 23))
        && clock.next().is_some_and(|v| number(v, 0, 59))
        && clock.next().is_some_and(|v| number(v, 0, 59))
        && clock.next().is_none()
}
