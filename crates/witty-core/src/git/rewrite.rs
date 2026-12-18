//! Typed interactive rebase. The adapter rebuilds the range from Git and checks
//! the entire proposed order, including explicitly dropped commits.

use super::{integration::MAX_SEQUENCE, write::Problem};

/// Byte limit for one original or replacement message, including its body.
pub const MESSAGE_BYTES: usize = 8192;

/// Supported choices for a single commit. There is no arbitrary command option.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Replay with the original message.
    Pick,
    /// Stop for manual changes.
    Edit,
    /// Replay with a replacement message.
    Reword,
    /// Combine with the preceding result using a replacement message.
    Squash,
    /// Combine and keep the preceding result's message.
    Fixup,
    /// Omit an explicitly named commit.
    Drop,
}

impl Action {
    /// A complete message must accompany this choice.
    #[must_use]
    pub fn needs_message(self) -> bool {
        matches!(self, Self::Reword | Self::Squash)
    }
}

/// One reviewed instruction.
#[derive(Clone, PartialEq, Eq)]
pub struct Step {
    /// Full original object name.
    pub oid: String,
    /// Treatment of this commit.
    pub action: Action,
    /// Complete replacement for reword or squash, otherwise empty.
    pub message: String,
}

/// Proposed rewrite of one attached branch.
#[derive(Clone, PartialEq, Eq)]
pub struct Plan {
    /// Oldest selected commit, inclusive.
    pub first: String,
    /// Branch tip at the time of inspection.
    pub head: String,
    /// Optional destination instead of the original parent.
    pub onto: Option<String>,
    /// Every commit in execution order, including drops.
    pub steps: Vec<Step>,
}

/// Two-phase editor workflow, followed by the ordinary write confirmation.
#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    /// Inspect this commit through the current branch tip.
    Inspect(String),
    /// Review and, after confirmation, start this plan.
    Start(Plan),
}

/// One member of a freshly enumerated range.
#[derive(Clone, PartialEq, Eq)]
pub struct Commit {
    /// Original full object name.
    pub oid: String,
    /// Original parent object names in order.
    pub parents: Vec<String>,
    /// Unabridged UTF-8 commit message.
    pub message: String,
}

/// Input to the editor. Commits are ordered parents before children.
#[derive(Clone, PartialEq, Eq)]
pub struct Details {
    /// Parent preceding the selected range, absent for a root.
    pub base: Option<String>,
    /// Oldest selected commit through HEAD.
    pub commits: Vec<Commit>,
}

impl Details {
    /// Reject stale, incomplete or unsafe plans before creating a recovery ref.
    ///
    /// # Errors
    /// A user-facing explanation of the first incompatible instruction.
    pub fn validate(&self, plan: &Plan) -> Result<(), Problem> {
        if self.commits.first().map(|c| &c.oid) != Some(&plan.first)
            || self.commits.last().map(|c| &c.oid) != Some(&plan.head)
            || self.commits.len() != plan.steps.len()
            || plan.steps.len() > MAX_SEQUENCE
            || plan
                .onto
                .as_ref()
                .is_some_and(|id| self.commits.iter().any(|c| &c.oid == id))
        {
            return Err(Problem::new(
                "Select the complete range through HEAD and a base outside it.",
            ));
        }
        let merges = self.commits.iter().any(|c| c.parents.len() > 1);
        let mut kept = false;
        for (index, step) in plan.steps.iter().enumerate() {
            let original = self.commits.iter().position(|c| c.oid == step.oid);
            if original.is_none() || plan.steps[..index].iter().any(|s| s.oid == step.oid) {
                return Err(Problem::new(
                    "Include every original commit exactly once. Choose Drop to omit a commit.",
                ));
            }
            if merges
                && (original != Some(index)
                    || !matches!(step.action, Action::Pick | Action::Edit | Action::Reword)
                    || (self.commits[index].parents.len() > 1 && step.action != Action::Pick))
            {
                return Err(Problem::new(
                    "To preserve merges, keep the original order and merge commits. Only pick, edit and reword are supported on the other commits.",
                ));
            }
            if step.action.needs_message() {
                if !super::stage::valid_text(&step.message) || step.message.len() > MESSAGE_BYTES {
                    return Err(Problem::new(
                        "Supply a valid message of at most 8 KiB for each reword or squash.",
                    ));
                }
            } else if !step.message.is_empty() {
                return Err(Problem::invalid());
            }
            if !kept && matches!(step.action, Action::Squash | Action::Fixup) {
                return Err(Problem::new(
                    "Squash and Fixup need a preceding commit to combine with.",
                ));
            }
            kept |= step.action != Action::Drop;
        }
        if !kept {
            return Err(Problem::new(
                "Keep at least one commit or use Reset to discard the entire range.",
            ));
        }
        Ok(())
    }
}
