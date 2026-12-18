//! Git labels are display-only. Row indices address the server's exact Git paths.

use std::fmt::Write as _;

use crate::{
    GitAnswer, GitCommit, GitFile, GitOperationView, GitRefKind, GitReference, GitSnapshot,
    GitWorktree, WirePath, WireText, WireVec,
};
use witty_core::git::{Commit, Failure, File, Preview, Snapshot, Worktree};

/// Keep real Unicode readable and make control, directional and invalid bytes unambiguous.
/// The maximum expansion is four display bytes per path byte.
pub(crate) fn display(path: &[u8]) -> WireText<16384> {
    let mut text = String::new();
    for chunk in path.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c.is_ascii_control() && !matches!(c, '\t' | '\n' | '\r') {
                let _ = write!(text, "\\x{:02x}", u32::from(c));
            } else if witty_core::git::label_control(c) || c == '\\' {
                text.extend(c.escape_debug());
            } else {
                text.push(c);
            }
        }
        for b in chunk.invalid() {
            let _ = write!(text, "\\x{b:02x}");
        }
    }
    WireText::cut(text)
}

impl From<&File> for GitFile {
    fn from(file: &File) -> Self {
        Self {
            xy: file.xy,
            conflict: file.conflict,
            path: display(&file.path),
            original: file.original.as_deref().map(display),
        }
    }
}

impl From<&witty_core::git::Reference> for GitReference {
    fn from(r: &witty_core::git::Reference) -> Self {
        use witty_core::git::RefKind;
        Self {
            kind: match r.kind {
                RefKind::Branch => GitRefKind::Branch,
                RefKind::Remote => GitRefKind::Remote,
                RefKind::RemoteBranch => GitRefKind::RemoteBranch,
                RefKind::Tag => GitRefKind::Tag,
                RefKind::Stash => GitRefKind::Stash,
            },
            name: WireText::cut(&r.name),
            oid: r.oid.as_ref().map(WireText::cut),
        }
    }
}

impl From<&Commit> for GitCommit {
    fn from(c: &Commit) -> Self {
        Self {
            oid: WireText::cut(&c.oid),
            parents: WireVec::cut(c.parents.iter().map(WireText::cut).collect()),
            author: WireText::cut(&c.author),
            date: WireText::cut(&c.date),
            subject: WireText::cut(&c.subject),
            refs: WireText::cut(&c.refs),
        }
    }
}

impl TryFrom<&Worktree> for GitWorktree {
    type Error = Failure;
    fn try_from(w: &Worktree) -> Result<Self, Failure> {
        Ok(Self {
            path: WirePath::new(&w.path).ok_or(Failure::Invalid)?,
            branch: WireText::cut(&w.branch),
            locked: w.locked,
            prunable: w.prunable,
        })
    }
}

impl From<witty_core::git::Operation> for GitOperationView {
    fn from(op: witty_core::git::Operation) -> Self {
        use witty_core::git::Operation;
        match op {
            Operation::Merge => Self::Merge,
            Operation::Rebase => Self::Rebase,
            Operation::CherryPick => Self::CherryPick,
            Operation::Revert => Self::Revert,
        }
    }
}

impl TryFrom<&Snapshot> for GitSnapshot {
    type Error = Failure;
    fn try_from(s: &Snapshot) -> Result<Self, Failure> {
        let worktrees = s
            .worktrees
            .iter()
            .map(GitWorktree::try_from)
            .collect::<Result<Vec<_>, Failure>>()?;
        Ok(Self {
            root: WirePath::new(&s.root).ok_or(Failure::Invalid)?,
            repo: WirePath::new(&s.repo).ok_or(Failure::Invalid)?,
            bare: s.bare,
            operation: s.operation.map(Into::into),
            ongoing: s.ongoing.as_ref().map(Into::into),
            branch: WireText::cut(&s.branch),
            head: s.head.as_ref().map(WireText::cut),
            upstream: s
                .upstream
                .as_ref()
                .map(|(name, a, b)| (WireText::cut(name), *a, *b)),
            files: WireVec::cut(s.files.iter().map(GitFile::from).collect()),
            worktrees: WireVec::cut(worktrees),
            references: WireVec::cut(s.references.iter().map(GitReference::from).collect()),
            submodules: WireVec::cut(
                s.submodules
                    .iter()
                    .map(WirePath::new)
                    .collect::<Option<Vec<_>>>()
                    .ok_or(Failure::Invalid)?,
            ),
            commits: WireVec::cut(s.commits.iter().map(GitCommit::from).collect()),
            graph: crate::review::history::Graph::initial(s),
            incomplete: s.incomplete,
            more_commits: s.more_commits,
        })
    }
}

impl From<Preview> for GitAnswer {
    fn from(p: Preview) -> Self {
        if p.text.len() > witty_core::git::MAX_PATCH {
            return Self::Expanded {
                text: WireText::cut(p.text),
                truncated: p.truncated,
            };
        }
        Self::Preview {
            text: WireText::cut(p.text),
            truncated: p.truncated,
        }
    }
}

impl From<Failure> for GitAnswer {
    fn from(error: Failure) -> Self {
        let (msg, reconnect) = match error {
            Failure::Unavailable => (
                "Git is missing or lacks required read options. Check git --version on the server.",
                true,
            ),
            Failure::Repository => (
                "Cannot open this repository. Check the root folder, permissions and Git ownership rules.",
                true,
            ),
            Failure::Trust => (
                "Witty could not read or save repository trust. Check the state directory and try again.",
                true,
            ),
            Failure::Replaced => (
                "The repository changed or moved. Check the path before reopening it.",
                true,
            ),
            Failure::Invalid => (
                "That selection is no longer available. Refresh and select it again.",
                false,
            ),
            Failure::Base => (
                "No unique merge base. Compare the two revisions directly.",
                false,
            ),
            Failure::Editor => (
                "A regular local file is required to open the working copy in an editor.",
                false,
            ),
            Failure::Timeout => ("Git took too long. Refresh to retry.", false),
            Failure::Cancelled => ("Git read cancelled.", false),
            Failure::Busy => ("Git is busy. Try again shortly.", false),
            Failure::Read => (
                "Git could not read this selection. Check the repository and refresh.",
                false,
            ),
        };
        Self::Error {
            message: WireText::cut(msg),
            reconnect,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_paths_have_distinct_single_line_labels() {
        assert_eq!(&*display(b"bad\n\xff"), "bad\\n\\xff");
        assert_ne!(display(b"bad\n\xff"), display(b"bad\\n\\xff"));
        assert_eq!(&*display("büro".as_bytes()), "büro");
        assert_eq!(display(&[0xff; 4096]).len(), 16384);
        let mut controls = [1; 4096];
        let first = display(&controls);
        controls[4095] = 2;
        assert_ne!(first, display(&controls));
    }
}
