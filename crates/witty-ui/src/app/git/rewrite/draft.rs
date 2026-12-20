//! Editable rows keep their identity and replacement messages while moving.
//! Suggestions never override a user's choice or ambiguous commit subject.
use super::{Action, Details, Oid, Request};
use witty_protocol::{
    WireVec,
    write::rewrite::{Commit, Message, Step},
};

pub(super) struct Row {
    pub commit: Commit,
    pub action: Action,
    pub reword: String,
    pub squash: Option<String>,
}

impl Row {
    pub fn subject(&self) -> &str {
        self.commit.message.lines().next().unwrap_or("")
    }

    fn edited(&self) -> bool {
        self.action != Action::Pick
            || self.squash.is_some()
            || self.reword != self.commit.message.as_str()
    }

    pub fn combined(&self, previous: &str) -> String {
        self.squash.clone().unwrap_or_else(|| {
            format!(
                "{}\n\n{}",
                previous.trim_end(),
                self.commit.message.trim_end()
            )
        })
    }

    pub fn result(&self, previous: &mut String) {
        match self.action {
            Action::Pick | Action::Edit => self.commit.message.as_str().clone_into(previous),
            Action::Reword => previous.clone_from(&self.reword),
            Action::Squash => *previous = self.combined(previous),
            Action::Drop | Action::Fixup => (),
        }
    }
}

pub(super) struct Draft {
    pub original: Details,
    pub rows: Vec<Row>,
    pub onto: Option<Oid>,
    pub merges: bool,
}

impl Draft {
    pub fn new(details: &Details) -> Self {
        Self {
            original: details.clone(),
            rows: details
                .commits
                .iter()
                .map(|commit| Row {
                    commit: commit.clone(),
                    action: Action::Pick,
                    reword: commit.message.to_string(),
                    squash: None,
                })
                .collect(),
            onto: None,
            merges: details.commits.iter().any(|c| c.parents.len() > 1),
        }
    }

    // Validate the complete selection before changing any row. A range can
    // include the parent without including the clicked commit.
    pub fn preselect(&mut self, action: Action, ids: &[Oid]) -> bool {
        let allowed = |oid: &Oid| {
            let Some(i) = self.rows.iter().position(|r| r.commit.oid == *oid) else {
                return false;
            };
            let parents = &self.rows[i].commit.parents;
            match action {
                Action::Squash | Action::Fixup => {
                    !self.merges && i > 0 && parents.first() == Some(&self.rows[i - 1].commit.oid)
                }
                Action::Edit | Action::Reword => parents.len() < 2,
                Action::Drop => !self.merges,
                Action::Pick => false,
            }
        };
        if !ids.iter().all(allowed) {
            return false;
        }
        for row in &mut self.rows {
            if ids.contains(&row.commit.oid) {
                row.action = action;
            }
        }
        true
    }

    pub fn dirty(&self) -> bool {
        self.onto.is_some()
            || self
                .rows
                .iter()
                .zip(&self.original.commits)
                .any(|(r, c)| r.edited() || c.oid != r.commit.oid)
    }

    pub fn request(&self) -> Result<Request, &'static str> {
        let missing = "Reload the range to see the current commits.";
        let mut previous = String::new();
        let mut steps = WireVec::default();
        let mut kept = false;
        for row in &self.rows {
            if !kept && matches!(row.action, Action::Squash | Action::Fixup) {
                return Err("Keep a commit before using Squash or Fixup.");
            }
            kept |= row.action != Action::Drop;
            row.result(&mut previous);
            let text = if row.action.needs_message() {
                previous.as_str()
            } else {
                ""
            };
            if row.action.needs_message() && !witty_core::git::stage::valid_text(text) {
                return Err("Enter a nonempty message without control characters.");
            }
            steps
                .try_push(Step {
                    oid: row.commit.oid.clone(),
                    action: row.action,
                    message: Message::try_new(text)
                        .map_err(|_| "Shorten the replacement message to 8 KiB or less.")?,
                })
                .map_err(|_| missing)?;
        }
        if !kept {
            return Err("Keep at least one commit.");
        }
        Ok(Request::Start {
            first: self.original.commits.first().ok_or(missing)?.oid.clone(),
            head: self.original.commits.last().ok_or(missing)?.oid.clone(),
            onto: self.onto.clone(),
            steps,
        })
    }

    pub fn autosquash(&mut self) -> usize {
        if self.merges {
            return 0;
        }
        let mut updated = 0;
        for i in 1..self.rows.len() {
            let row = &self.rows[i];
            if row.edited() {
                continue;
            }
            let Some((kind, target)) = row.subject().split_once("! ") else {
                continue;
            };
            let (action, message) = match kind {
                "fixup" => (Action::Fixup, None),
                "squash" => (Action::Squash, None),
                "amend" => {
                    let Some((_, body)) = row.commit.message.split_once("\n\n") else {
                        continue;
                    };
                    (Action::Squash, Some(body.to_owned()))
                }
                _ => continue,
            };
            let Some(base) = target_index(&self.rows[..i], target) else {
                continue;
            };
            let mut pos = base + 1;
            while pos < i && matches!(self.rows[pos].action, Action::Squash | Action::Fixup) {
                pos += 1;
            }
            let mut change = self.rows.remove(i);
            change.action = action;
            change.squash = message;
            self.rows.insert(pos, change);
            updated += 1;
        }
        updated
    }
}

fn target_index(rows: &[Row], target: &str) -> Option<usize> {
    let mut name = target.trim();
    while let Some(inner) = name
        .strip_prefix("fixup! ")
        .or_else(|| name.strip_prefix("squash! "))
    {
        name = inner;
    }
    if name.is_empty() {
        return None;
    }
    for exact in [true, false] {
        let mut hits = rows.iter().enumerate().filter(|(_, row)| {
            matches!(row.action, Action::Pick | Action::Edit | Action::Reword)
                && if exact {
                    row.subject() == name || (name.len() >= 4 && row.commit.oid.starts_with(name))
                } else {
                    row.subject().starts_with(name)
                }
        });
        if let Some((index, _)) = hits.next() {
            return hits.next().is_none().then_some(index);
        }
    }
    None
}
