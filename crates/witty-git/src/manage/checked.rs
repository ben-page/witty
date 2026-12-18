//! Resolve exact snapshot rows and require Git to report the same names and object IDs.

use crate::{parse, runner::Run, write::Task};
use witty_core::git::{
    RefKind::{self, Branch, RemoteBranch, Tag},
    manage::{Tip, valid_name},
    write::Problem,
};

use super::complete;

pub(crate) struct Reference<'a> {
    pub name: &'a str,
    pub oid: &'a str,
    pub full: String,
    pub kind: RefKind,
    pub upstream: String,
    checkout: String,
}

pub(super) fn tip<'a>(
    task: &'a Task<'_>,
    row: u32,
    kinds: &[RefKind],
) -> Result<(RefKind, &'a Tip), Problem> {
    let board = &task.basis.board;
    let kind = board
        .references
        .get(row as usize)
        .filter(|r| kinds.contains(&r.kind))
        .ok_or_else(Problem::invalid)?
        .kind;
    let tip = board
        .manage
        .refs
        .get(row as usize)
        .and_then(Option::as_ref)
        .filter(|t| parse::oid(t.oid.as_bytes()))
        .ok_or_else(Problem::invalid)?;
    Ok((kind, tip))
}

pub(crate) fn reference<'a>(
    task: &'a Task<'_>,
    row: u32,
    kinds: &[RefKind],
) -> Result<Reference<'a>, Problem> {
    let (kind, t) = tip(task, row, kinds)?;
    let prefix = match kind {
        Branch => "heads",
        RemoteBranch => "remotes",
        Tag => "tags",
        _ => return Err(Problem::invalid()),
    };
    if !valid_name(&t.name) {
        return Err(Problem::invalid());
    }
    let full = format!("refs/{prefix}/{}", t.name);
    let bytes = complete(
        &task.read,
        &[
            "for-each-ref",
            "--count=2",
            "--format=%(refname)%00%(objectname)%00%(symref)%00%(upstream)%00%(worktreepath)",
            "--",
            &full,
        ],
        16 * 1024,
    )?;
    let fields = bytes
        .strip_suffix(b"\n")
        .unwrap_or_default()
        .split(|b| *b == 0)
        .collect::<Vec<_>>();
    let [name, id, b"", upstream, checkout] = fields.as_slice() else {
        return Err(Problem::stale());
    };
    if *name != full.as_bytes() || *id != t.oid.as_bytes() {
        return Err(Problem::stale());
    }
    let upstream = std::str::from_utf8(upstream).map_err(|_| Problem::invalid())?;
    if !upstream.is_empty() && !upstream.strip_prefix("refs/").is_some_and(valid_name) {
        return Err(Problem::invalid());
    }
    let checkout = std::str::from_utf8(checkout).map_err(|_| Problem::invalid())?;
    if !checkout.is_empty() && !witty_core::git::valid_folder(checkout) {
        return Err(Problem::invalid());
    }
    Ok(Reference {
        name: &t.name,
        oid: &t.oid,
        full,
        kind,
        upstream: upstream.to_owned(),
        checkout: checkout.to_owned(),
    })
}

impl Reference<'_> {
    /// Git allows renaming a branch out from under another checkout.
    pub fn available(&self, task: &Task<'_>, allow_current: bool) -> Result<(), Problem> {
        if self.checkout.is_empty() {
            return Ok(());
        }
        // Git's worktreepath atom returns only one folder. A branch can be checked
        // out more than once if an external command used --force.
        let sibling = if allow_current && task.id.root.path == self.checkout {
            let (list, _) = super::trees::list(task)?;
            let Some(other) = list
                .worktrees
                .iter()
                .find(|w| w.branch == self.name && w.path != task.id.root.path)
            else {
                return Ok(());
            };
            other.path.clone()
        } else {
            self.checkout.clone()
        };
        Err(Problem::new(format!(
            "This branch is already in use in {sibling}. Open that worktree to continue."
        )))
    }

    /// Only branch checkout needs a short revision argument. Disallow DWIM and ambiguity.
    pub fn unambiguous(&self, run: &Run<'_>) -> Result<(), Problem> {
        let out = complete(
            run,
            &[
                "-c",
                "core.warnAmbiguousRefs=true",
                "rev-parse",
                "--symbolic-full-name",
                "--verify",
                "--end-of-options",
                self.name,
            ],
            2048,
        )?;
        if out.strip_suffix(b"\n") != Some(self.full.as_bytes()) {
            return Err(Problem::new(
                "This branch name is ambiguous. Resolve the conflicting ref first.",
            ));
        }
        Ok(())
    }

    pub fn mutable(&self, run: &Run<'_>) -> Result<(), Problem> {
        if self.kind == Branch && run.protected(self.name)? {
            return Err(Problem::new(
                "This branch is protected. Review its protection preference before renaming or deleting it.",
            ));
        }
        Ok(())
    }
}

pub(super) fn new_name(run: &Run<'_>, prefix: &str, name: &str) -> Result<(), Problem> {
    if !valid_name(name) {
        return Err(Problem::new(
            "Enter a valid short name without a revision expression or option.",
        ));
    }
    let full = format!("refs/{prefix}/{name}");
    complete(run, &["check-ref-format", &full], 128)?;
    if !complete(
        run,
        &[
            "for-each-ref",
            "--count=1",
            "--format=%(objectname)",
            "--",
            &full,
        ],
        128,
    )?
    .is_empty()
    {
        return Err(Problem::new(
            "That ref already exists. Choose another name.",
        ));
    }
    Ok(())
}

pub(super) fn commit(run: &Run<'_>, at: &str) -> Result<(), Problem> {
    if !parse::oid(at.as_bytes()) || complete(run, &["cat-file", "-t", at], 32)? != b"commit\n" {
        return Err(Problem::invalid());
    }
    Ok(())
}
