//! Fixed command shapes for the status board, graph and read-only previews.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;
use witty_core::git::{DiffOptions, Failure, Identity, MAX_PATH, Preview, Scope, Snapshot};

use crate::parse;
use crate::runner::{Output, Run};

pub(super) const RECORD_BYTES: usize = 2 * 1024 * 1024;

/// Git's pseudo-refs live in the per-worktree directory, even when refs and objects
/// are shared. A rebase may itself be replaying a cherry-pick or a merge.
fn paused(id: &Identity) -> Option<witty_core::git::Operation> {
    use witty_core::git::Operation;
    let dir = Path::new(&id.git_dir.path);
    [
        ("REBASE_HEAD", Operation::Rebase),
        ("MERGE_HEAD", Operation::Merge),
        ("CHERRY_PICK_HEAD", Operation::CherryPick),
        ("REVERT_HEAD", Operation::Revert),
    ]
    .into_iter()
    .find_map(|(name, op)| dir.join(name).is_file().then_some(op))
}

impl Run<'_> {
    pub fn snapshot(&self, id: &Identity, bare: bool) -> Result<Snapshot, Failure> {
        let mut s = Snapshot {
            root: id.root.path.clone(),
            repo: id.common.path.clone(),
            bare,
            ..Snapshot::default()
        };
        if bare {
            s.branch = "Bare".into();
        } else {
            let out = self.run(
                &[
                    "status",
                    "--porcelain=v2",
                    "--branch",
                    "--ahead-behind",
                    "--untracked-files=all",
                    "--ignore-submodules=dirty",
                    "-z",
                ],
                RECORD_BYTES,
            )?;
            parse::status(&mut s, &out)?;
            s.operation = paused(id);
        }
        parse::worktrees(
            &mut s,
            &self.run(&["worktree", "list", "--porcelain", "-z"], RECORD_BYTES)?,
        );
        for tree in &s.worktrees {
            self.remaining()?;
            if !tree.prunable
                && let Some(link) = crate::identity::sibling(&id.common, &tree.path)
            {
                s.linked.push(link);
            }
        }
        self.sidebar(&mut s)?;
        self.initial_history(&mut s)?;
        if !bare {
            s.ongoing = crate::integration::ongoing(self, id, &s);
            crate::stage::snapshot(self, id, &mut s);
        }
        Ok(s)
    }

    pub fn file(
        &self,
        id: &Identity,
        scope: Scope,
        path: &[u8],
        original: Option<&[u8]>,
        options: DiffOptions,
    ) -> Result<Preview, Failure> {
        let path = literal(path)?;
        let mut paths = vec![path];
        let mut args = vec![
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--find-renames",
            "--submodule=short",
        ];
        let context = format!("--unified={}", options.context);
        args.push(&context);
        if options.ignore_space {
            args.push("--ignore-all-space");
        }
        match scope {
            Scope::Staged => args.push("--cached"),
            Scope::Unstaged => {}
            Scope::Conflict => args.push("--cc"),
            Scope::Untracked => {
                if original.is_some() {
                    return Err(Failure::Invalid);
                }
                verify_new(&id.root.path, path)?;
                // A stale request must not preview a now-ignored or tracked file.
                let listed = self.paths(
                    &["ls-files", "--others", "--exclude-standard", "-z", "--"],
                    &[path],
                    MAX_PATH + 1,
                    false,
                )?;
                if listed.cut || listed.bytes.strip_suffix(&[0]) != Some(path.as_bytes()) {
                    return Err(Failure::Read);
                }
                args.push("--no-index");
                paths.insert(0, OsStr::new("/dev/null"));
            }
        }
        if let Some(from) = original {
            paths.push(literal(from)?);
        }
        args.push("--");
        Ok(preview(
            &self.paths(&args, &paths, options.limit(), scope == Scope::Untracked)?,
            options.limit(),
        ))
    }
}

pub(crate) fn preview(out: &Output, limit: usize) -> Preview {
    let mut text = String::from_utf8_lossy(&out.bytes).into_owned();
    let truncated = witty_core::truncate_bytes(&mut text, limit) || out.cut;
    Preview {
        evidence: None,
        text,
        truncated,
    }
}

pub(crate) fn literal(bytes: &[u8]) -> Result<&OsStr, Failure> {
    if bytes.len() > MAX_PATH
        || bytes.contains(&0)
        || bytes
            .split(|b| *b == b'/')
            .any(|p| matches!(p, b"" | b"." | b".." | b".git"))
    {
        return Err(Failure::Invalid);
    }
    Ok(OsStr::from_bytes(bytes))
}

/// No directory recursion, pipes, devices or paths through symlinks. A final symlink is a link diff.
pub(crate) fn verify_new(root: &str, path: &OsStr) -> Result<(), Failure> {
    let full = Path::new(root).join(path);
    let parent = full.parent().ok_or(Failure::Invalid)?;
    let real = parent.canonicalize().map_err(|_| Failure::Read)?;
    if real != parent {
        return Err(Failure::Invalid);
    }
    let file = full.symlink_metadata().map_err(|_| Failure::Read)?;
    if !(file.is_file() || file.is_symlink()) {
        return Err(Failure::Invalid);
    }
    Ok(())
}
