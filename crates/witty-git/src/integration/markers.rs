//! Read only the fixed set of administrative files Git uses in this worktree.
//! No directory traversal, shell evaluation or decoding of commit messages.

use std::fs::{self, Metadata};
use std::io::{ErrorKind, Read as _};
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use witty_core::git::integration::{Kind, Ongoing, Rebase};
use witty_core::git::write::Problem;
use witty_platform::{FileStamp, open_read_no_follow};

use crate::parse;

pub(super) fn inspect(root: &Path, unresolved: bool) -> Option<Ongoing> {
    let mut files = Files {
        root,
        stamp: Vec::new(),
    };
    let state = files.active().unwrap_or_else(|()| {
        Some(Ongoing {
            kind: Kind::Unsupported,
            ..Ongoing::default()
        })
    });
    state.map(|state| Ongoing {
        unresolved,
        stamp: files.stamp,
        ..state
    })
}

/// Only read the administrative files needed to verify a pending transition.
/// The worktree stamp includes these records, even when there is no prompt.
#[derive(Clone, Copy)]
pub(super) enum Record {
    Updates,
    Todo,
    Start,
}

pub(super) fn recorded(root: &Path, record: Record) -> Result<Option<Vec<u8>>, Problem> {
    let mut files = Files {
        root,
        stamp: Vec::new(),
    };
    let (dir, name, limit) = match record {
        Record::Updates => ("rebase-merge", "update-refs", 128 * 1024),
        Record::Todo => ("sequencer", "todo", 1024 * 1024),
        Record::Start => ("sequencer", "head", 128),
    };
    if files
        .meta(dir, true)
        .map_err(|()| Problem::stale())?
        .is_none()
    {
        return Ok(None);
    }
    files
        .read(&format!("{dir}/{name}"), limit)
        .map_err(|()| Problem::stale())
}

/// Include identity, length, permissions, mtime and ctime. Replacing a file or
/// restoring its old timestamp must still invalidate the operation.
pub(super) fn stamp(out: &mut Vec<u8>, meta: &Metadata) {
    out.extend(meta.dev().to_le_bytes());
    out.extend(meta.ino().to_le_bytes());
    out.extend(meta.len().to_le_bytes());
    out.extend(meta.mode().to_le_bytes());
    out.extend(meta.mtime().to_le_bytes());
    out.extend(meta.mtime_nsec().to_le_bytes());
    out.extend(meta.ctime().to_le_bytes());
    out.extend(meta.ctime_nsec().to_le_bytes());
}

struct Files<'a> {
    root: &'a Path,
    stamp: Vec<u8>,
}

impl Files<'_> {
    fn active(&mut self) -> Result<Option<Ongoing>, ()> {
        if self.meta("rebase-merge", true)?.is_some() {
            return self.rebase(false).map(Some);
        }
        if self.meta("rebase-apply", true)?.is_some() {
            if self.meta("rebase-apply/rebasing", false)?.is_none()
                || self.meta("rebase-apply/applying", false)?.is_some()
            {
                return Err(());
            }
            return self.rebase(true).map(Some);
        }
        let mut state = Ongoing::default();
        if let Some(heads) = self.read("MERGE_HEAD", 8192)? {
            let heads: Vec<_> = heads.trim_ascii().split(|&b| b == b'\n').collect();
            if !heads.iter().all(|oid| parse::oid(oid)) {
                return Err(());
            }
            state.kind = Kind::Merge;
            state.target = (heads.len() == 1).then(|| parse::label(heads[0]));
            self.watch(&["MERGE_MSG", "MERGE_AUTOSTASH", "MERGE_MODE", "ORIG_HEAD"])?;
            return Ok(Some(state));
        }
        if let Some(id) = self.oid("CHERRY_PICK_HEAD")? {
            state.kind = Kind::CherryPick;
            state.target = Some(id);
        }
        if let Some(id) = self.oid("REVERT_HEAD")? {
            if state.target.is_some() {
                return Err(());
            }
            state.kind = Kind::Revert;
            state.target = Some(id);
        }
        if self.meta("sequencer", true)?.is_some() {
            self.sequence(&mut state)?;
        }
        if state.kind != Kind::Unmerged {
            self.watch(&["MERGE_MSG", "AUTO_MERGE"])?;
            return Ok(Some(state));
        }
        if self.meta("SQUASH_MSG", false)?.is_some() {
            state.kind = Kind::Squash;
            return Ok(Some(state));
        }
        Ok(None)
    }

    fn sequence(&mut self, state: &mut Ongoing) -> Result<(), ()> {
        self.watch(&["sequencer/head", "sequencer/abort-safety", "sequencer/opts"])?;
        let todo = self.read("sequencer/todo", 1024 * 1024)?.ok_or(())?;
        let mut left = 0;
        for line in todo.split(|&b| b == b'\n').map(<[u8]>::trim_ascii) {
            if line.is_empty() || line.starts_with(b"#") {
                continue;
            }
            let kind = if line.starts_with(b"pick ") {
                Kind::CherryPick
            } else if line.starts_with(b"revert ") {
                Kind::Revert
            } else {
                return Err(());
            };
            if !matches!(state.kind, Kind::Unmerged) && state.kind != kind {
                return Err(());
            }
            state.kind = kind;
            left += 1;
        }
        if state.kind == Kind::Unmerged {
            return Err(());
        }
        state.remaining = Some(left);
        Ok(())
    }

    fn rebase(&mut self, apply: bool) -> Result<Ongoing, ()> {
        let (dir, current, last, fallback) = if apply {
            ("rebase-apply", "next", "last", "original-commit")
        } else {
            ("rebase-merge", "msgnum", "end", "stopped-sha")
        };
        // A directory alone can be a stale or partially created sequencer.
        // Do not offer destructive transitions until Git has recorded both ends.
        let onto = self.oid(&format!("{dir}/onto"))?.ok_or(())?;
        let original = self.oid(&format!("{dir}/orig-head"))?.ok_or(())?;
        let head = self.read(&format!("{dir}/head-name"), 4096)?.ok_or(())?;
        let branch = match head.strip_suffix(b"\n").unwrap_or(&head) {
            b"detached HEAD" => None,
            name if name.starts_with(b"refs/heads/") && !name.iter().any(u8::is_ascii_control) => {
                Some(name.to_vec())
            }
            _ => return Err(()),
        };
        for file in [
            "autostash",
            "author-script",
            "git-rebase-todo",
            "done",
            "update-refs",
            "message",
            "patch",
        ] {
            self.meta(&format!("{dir}/{file}"), false)?;
        }
        self.watch(&["MERGE_MSG", "CHERRY_PICK_HEAD", "MERGE_HEAD", "REVERT_HEAD"])?;
        let progress = self
            .number(&format!("{dir}/{current}"))?
            .zip(self.number(&format!("{dir}/{last}"))?);
        let target = self
            .oid("REBASE_HEAD")?
            .or(self.oid(&format!("{dir}/{fallback}"))?);
        Ok(Ongoing {
            kind: Kind::Rebase,
            rebase: Some(Box::new(Rebase {
                branch,
                original,
                onto,
            })),
            target,
            progress,
            ..Ongoing::default()
        })
    }

    fn number(&mut self, name: &str) -> Result<Option<u32>, ()> {
        self.read(name, 32)?
            .map(|bytes| {
                str::from_utf8(bytes.trim_ascii())
                    .map_err(|_| ())?
                    .parse()
                    .map_err(|_| ())
            })
            .transpose()
    }

    fn oid(&mut self, name: &str) -> Result<Option<String>, ()> {
        self.read(name, 128)?
            .map(|bytes| {
                let oid = bytes.trim_ascii();
                parse::oid(oid).then(|| parse::label(oid)).ok_or(())
            })
            .transpose()
    }

    fn watch(&mut self, files: &[&str]) -> Result<(), ()> {
        for name in files {
            self.meta(name, false)?;
        }
        Ok(())
    }

    fn meta(&mut self, name: &str, directory: bool) -> Result<Option<Metadata>, ()> {
        let meta = match fs::symlink_metadata(self.root.join(name)) {
            Ok(meta) => meta,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(()),
        };
        if (directory && !meta.is_dir()) || (!directory && !meta.is_file()) {
            return Err(());
        }
        self.stamp.extend(name.as_bytes());
        self.stamp.push(0);
        stamp(&mut self.stamp, &meta);
        Ok(Some(meta))
    }

    fn read(&mut self, name: &str, limit: u64) -> Result<Option<Vec<u8>>, ()> {
        let Some(meta) = self.meta(name, false)? else {
            return Ok(None);
        };
        if meta.len() > limit {
            return Err(());
        }
        let mut file = open_read_no_follow(&self.root.join(name)).map_err(|_| ())?;
        let mut bytes = Vec::new();
        file.by_ref()
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ())?;
        if bytes.len() as u64 != meta.len()
            || FileStamp::of(&meta) != FileStamp::of(&file.metadata().map_err(|_| ())?)
        {
            return Err(());
        }
        Ok(Some(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebase_precedes_an_inner_pick_and_application_of_mail_is_distinct() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let oid = "5".repeat(40);
        fs::write(root.join("CHERRY_PICK_HEAD"), &oid).unwrap();
        assert_eq!(inspect(root, true).unwrap().kind, Kind::CherryPick);
        let state = root.join("rebase-apply");
        fs::create_dir(&state).unwrap();
        fs::write(state.join("applying"), "").unwrap();
        assert_eq!(inspect(root, true).unwrap().kind, Kind::Unsupported);
        fs::remove_file(state.join("applying")).unwrap();
        fs::write(state.join("rebasing"), "").unwrap();
        fs::write(state.join("head-name"), "refs/heads/topic").unwrap();
        fs::write(state.join("onto"), &oid).unwrap();
        fs::write(state.join("orig-head"), &oid).unwrap();
        fs::write(state.join("next"), "2").unwrap();
        fs::write(state.join("last"), "3").unwrap();
        fs::write(state.join("original-commit"), &oid).unwrap();
        let ongoing = inspect(root, true).unwrap();
        assert_eq!(ongoing.kind, Kind::Rebase);
        assert_eq!(ongoing.target, Some(oid));
        assert_eq!(ongoing.progress, Some((2, 3)));
    }

    #[test]
    fn sequencer_survives_a_manually_committed_step_and_rejects_unknown_instructions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let seq = root.join("sequencer");
        fs::create_dir(&seq).unwrap();
        fs::write(seq.join("todo"), "revert aa first\nrevert bb second\n").unwrap();
        let pending = inspect(root, false).unwrap();
        assert_eq!(pending.kind, Kind::Revert);
        assert_eq!(pending.remaining, Some(2));
        fs::write(seq.join("todo"), "unknown operation\n").unwrap();
        assert_eq!(inspect(root, false).unwrap().kind, Kind::Unsupported);
    }

    #[test]
    fn symlinks_and_wrong_kinds_never_expose_an_action() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let other = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), root.join("rebase-merge")).unwrap();
        assert_eq!(inspect(root, false).unwrap().kind, Kind::Unsupported);
    }
}
