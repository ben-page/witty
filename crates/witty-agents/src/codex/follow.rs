//! Resolve a single dated rollout under the configured sessions directory.

use std::path::Path;
use witty_core::{AgentInput, AgentOutput, AgentSessionId};

use super::rollout::Rollout;

const DEPTH: u8 = 3;

#[derive(Default)]
pub(super) enum Follow {
    #[default]
    Idle,
    Pending {
        root: String,
        suffix: String,
        id: AgentSessionId,
    },
    Watching {
        path: String,
        parser: Rollout,
    },
}

impl Follow {
    pub(super) fn find(&mut self, sessions: &Path, id: AgentSessionId, out: &mut Vec<AgentOutput>) {
        let Some(root) = sessions.to_str() else {
            return;
        };
        let suffix = format!("-{id}.jsonl");
        out.push(AgentOutput::FindNested {
            root: root.to_owned(),
            depth: DEPTH,
            suffix: suffix.clone(),
        });
        *self = Self::Pending {
            root: root.to_owned(),
            suffix,
            id,
        };
    }

    pub(super) fn stop(&mut self, out: &mut Vec<AgentOutput>) {
        if let Self::Watching { path, .. } = std::mem::take(self) {
            out.push(AgentOutput::Unwatch { path });
        }
    }

    pub(super) fn active(&self) -> bool {
        matches!(self,Self::Watching{parser,..} if parser.active())
    }

    pub(super) fn replay(&mut self, out: &mut Vec<AgentOutput>) {
        if let Self::Watching { path, parser } = self {
            parser.reset();
            out.push(AgentOutput::Watch { path: path.clone() });
        }
    }

    pub(super) fn handle(&mut self, input: AgentInput) -> Vec<AgentOutput> {
        match (&mut *self, input) {
            (
                Self::Pending { root, suffix, id },
                AgentInput::FoundNested {
                    root: dir,
                    depth: DEPTH,
                    suffix: end,
                    paths,
                },
            ) if *root == dir && *suffix == end => {
                let mut matches = paths.into_iter().filter(|p| valid_path(p, root, suffix));
                let Some(path) = matches.next().filter(|_| matches.next().is_none()) else {
                    *self = Self::Idle;
                    return vec![];
                };
                *self = Self::Watching {
                    path: path.clone(),
                    parser: Rollout::new(id.clone()),
                };
                vec![AgentOutput::Watch { path }]
            }
            (Self::Watching { path, parser }, AgentInput::FileAppended { path: file, bytes })
                if *path == file =>
            {
                parser
                    .feed(&bytes)
                    .into_iter()
                    .map(AgentOutput::Activity)
                    .collect()
            }
            (Self::Watching { path, parser }, AgentInput::FileReset { path: file })
                if *path == file =>
            {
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
