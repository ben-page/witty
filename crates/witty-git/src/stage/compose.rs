//! A confirmed commit always uses stdin and the actual index. `defaults` reads message
//! history, templates and identities. `report` describes the resulting HEAD or hook failure.

mod defaults;
mod report;
pub(super) use defaults::details;

use std::ffi::{OsStr, OsString};
use witty_core::git::{
    MAX_PATCH, label_control,
    stage::Commit,
    write::{Preview, Problem, Success},
};

use super::{label, stamp};
use crate::{parse, read::RECORD_BYTES, write::Task};

fn validate(task: &Task<'_>, draft: &Commit) -> Result<(), Problem> {
    if !draft.valid() {
        return Err(Problem::new(
            "Check the commit message, name and email address.",
        ));
    }
    let board = &task.basis.board;
    let live = crate::integration::ongoing(&task.read, task.id, board);
    if live != board.ongoing {
        return Err(Problem::stale());
    }
    if board.files.iter().any(|f| f.conflict) || (live.is_some() && !draft.amend) {
        return Err(Problem::new(
            "Resolve conflicts and finish the current Git operation before committing.",
        ));
    }
    if draft.amend {
        if live.is_some() {
            // Git explicitly invites an amendment at a rebase Edit stop.
            // A resolved conflict must still go through Continue.
            crate::recovery::edit_stop(task)?;
        }
        if board.head.is_none() {
            return Err(Problem::new("There is no commit to amend yet."));
        }
        if defaults::protected(task)? {
            return Err(Problem::new(
                "This branch is protected. Change its protection in the branch menu before amending.",
            ));
        }
    }
    Ok(())
}

fn identity(task: &Task<'_>, draft: &Commit) -> Result<(String, String), Problem> {
    if let Some(person) = &draft.identity {
        let name = format!("{} <{}>", person.name, person.email);
        return Ok((name.clone(), name));
    }
    let profile = crate::local::author(task)?.map(|p| format!("{} <{}>", p.name, p.email));
    let author = if draft.amend {
        defaults::previous_author(&task.read).unwrap_or_default()
    } else {
        profile
            .clone()
            .unwrap_or_else(|| defaults::person(&task.read, "GIT_AUTHOR_IDENT"))
    };
    let committer = profile.unwrap_or_else(|| defaults::person(&task.read, "GIT_COMMITTER_IDENT"));
    if author.is_empty() || committer.is_empty() {
        return Err(Problem::new(
            "Set a name and email for this commit or configure your identity in Git.",
        ));
    }
    Ok((author, committer))
}

/// Take a complete raw delta, including any index rows added after status. Path-limited
/// checks alone would let another writer add an unrelated file to this commit.
fn evidence(task: &Task<'_>, draft: &Commit) -> Result<Vec<u8>, Problem> {
    let index = stamp::staged(&task.read)
        .ok_or_else(|| Problem::new("Too many staged changes to verify safely."))?;
    if Some(&index) != task.basis.board.stage.staged.as_ref() {
        return Err(Problem::stale());
    }
    if index.is_empty() && !draft.amend {
        return Err(Problem::new("Stage at least one change before committing."));
    }
    let paths = index
        .split(|b| *b == 0)
        .skip(1)
        .step_by(2)
        .collect::<Vec<_>>();
    let mut data = stamp::proof(task, &paths)?;
    let config = task.read.paths(
        &[
            "config",
            "--null",
            "--get-regexp",
            r"^(user\.signingkey|gpg\..*|commit\.gpgsign|i18n\.commitencoding|core\.hookspath)$",
        ],
        &[],
        64 * 1024,
        true,
    )?;
    if config.cut {
        return Err(Problem::new(
            "Git signing configuration is too large to verify.",
        ));
    }
    for field in [index.as_slice(), &config.bytes, draft.message.as_bytes()] {
        data.extend_from_slice(&field.len().to_le_bytes());
        data.extend_from_slice(field);
    }
    Ok(data)
}

/// An amended commit replaces the entire previous change, including unchanged staged
/// content. A root's base is Git's object-format-specific empty tree.
fn base(task: &Task<'_>, amend: bool) -> Result<Option<String>, Problem> {
    let head = task.basis.board.head.as_deref();
    if !amend {
        return Ok(head.map(str::to_owned));
    }
    let raw = task.read.run(
        &["cat-file", "commit", head.ok_or_else(Problem::stale)?],
        4096,
    )?;
    let second = raw
        .bytes
        .split(|b| *b == b'\n')
        .nth(1)
        .ok_or_else(Problem::invalid)?;
    let oid = if let Some(parent) = second.strip_prefix(b"parent ") {
        parent.to_vec()
    } else {
        let empty = task
            .read
            .run(&["hash-object", "-t", "tree", "--stdin"], 66)?;
        empty
            .bytes
            .strip_suffix(b"\n")
            .ok_or_else(Problem::invalid)?
            .to_vec()
    };
    if !parse::oid(&oid) {
        return Err(Problem::invalid());
    }
    Ok(Some(parse::label(&oid)))
}

fn preview(task: &Task<'_>, amend: bool) -> Result<String, Problem> {
    let base = base(task, amend)?;
    let mut args = vec![
        "diff",
        "--cached",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--ignore-submodules=none",
    ];
    let mut names = args.clone();
    names.extend(["--no-renames", "--name-only", "-z"]);
    args.extend(["--find-renames", "--submodule=short", "--patch"]);
    if let Some(oid) = base.as_deref() {
        args.push(oid);
        names.push(oid);
    }
    args.push("--");
    names.push("--");
    let files = task.read.run(&names, RECORD_BYTES)?;
    if files.cut {
        return Err(Problem::new(
            "The commit has too many affected paths to preview.",
        ));
    }
    let mut view = String::from("Changed paths");
    if files.bytes.is_empty() {
        view.push_str(" (none)");
    }
    for path in parse::records(&files) {
        view.push('\n');
        view.push_str(&label(path));
    }
    let patch = task.read.run(&args, MAX_PATCH)?;
    view.push_str("\n\n");
    for c in String::from_utf8_lossy(&patch.bytes).chars() {
        if !matches!(c, '\t' | '\n') && label_control(c) {
            view.extend(c.escape_debug());
        } else {
            view.push(c);
        }
    }
    if patch.cut {
        view.push_str("\nShowing only the first 512 KiB of the patch. Review the remaining files in Working Copy.");
    }
    Ok(view)
}

pub(super) fn prepare(task: &Task<'_>, draft: &Commit) -> Result<Preview, Problem> {
    validate(task, draft)?;
    let board = &task.basis.board;
    let proof = evidence(task, draft)?;
    let (author, committer) = identity(task, draft)?;
    let title = if draft.amend {
        "Amend commit"
    } else {
        "Commit staged changes"
    };
    let reference = board.walk.tips.branch.as_deref().unwrap_or("detached HEAD");
    let old = board.head.as_deref().unwrap_or("(unborn)");
    let consequence = if draft.amend {
        "This replaces HEAD and rewrites history."
    } else {
        "The staged index becomes a new commit."
    };
    let signature = if draft.sign {
        "Sign with Git’s configured key"
    } else {
        "Unsigned"
    };
    let trailer = if draft.sign_off {
        "Add Signed-off-by"
    } else {
        "No sign-off"
    };
    let diff = preview(task, draft.amend)?;
    let description = format!(
        "{reference} at {old}\n{consequence} Git hooks may run and change files.\n\nAuthor   {author}\nCommitter   {committer}\n{signature} · {trailer}\n\n{}\n\n{diff}",
        draft.message
    );
    Ok(Preview {
        title: title.into(),
        description,
        confirm: title.into(),
        proof,
        destructive: draft.amend,
        ..Preview::default()
    })
}

pub(super) fn apply(task: &Task<'_>, draft: &Commit) -> Result<Success, Problem> {
    let mut args = vec!["commit", "--quiet", "--cleanup=verbatim", "--file=-"];
    if draft.amend {
        args.push("--amend");
        if draft.identity.is_some() {
            args.push("--reset-author");
        }
    }
    if draft.sign_off {
        args.push("--signoff");
    }
    args.push(if draft.sign {
        "--gpg-sign"
    } else {
        "--no-gpg-sign"
    });
    let mut env = Vec::new();
    let profile = if draft.identity.is_none() {
        crate::local::author(task)?
    } else {
        None
    };
    if let Some(author) = draft.identity.as_ref().or(profile.as_ref()) {
        let (name, email) = (OsStr::new(&author.name), OsStr::new(&author.email));
        if !draft.amend || draft.identity.is_some() {
            env.extend([("GIT_AUTHOR_NAME", name), ("GIT_AUTHOR_EMAIL", email)]);
        }
        env.extend([("GIT_COMMITTER_NAME", name), ("GIT_COMMITTER_EMAIL", email)]);
    }
    let command = args.into_iter().map(OsString::from).collect::<Vec<_>>();
    task.control
        .progress("Running Git commit and configured hooks…");
    match task.git(&command, draft.message.as_bytes(), &env, &[0]) {
        Ok(_) => report::success(task, draft.amend),
        Err(err) => Err(report::failure(task, err)),
    }
}
