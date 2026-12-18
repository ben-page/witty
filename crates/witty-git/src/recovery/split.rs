//! Build an intermediate tree in a private index, then compare-and-swap HEAD
//! only after both replacement commits exist. No checkout or live index writes.

use super::{
    Details, Preview, Problem, Success, Task, backup_ref, complete, editable, head, parse, preview,
    save_tip, warning,
};
use crate::{
    integration::{self, display},
    read::{RECORD_BYTES, literal},
};
use std::{
    collections::BTreeSet,
    ffi::{OsStr, OsString},
    fmt::Write as _,
    io::Read as _,
    os::unix::ffi::OsStrExt as _,
    path::Path,
};
use witty_core::git::{integration::Kind, recovery::SPLIT_PATHS, stage::valid_text};

struct Changes {
    parent: String,
    final_tree: String,
    subject: String,
    paths: Vec<PathChange>,
    proof: Vec<u8>,
}

struct PathChange {
    path: Vec<u8>,
    mode: String,
    oid: String,
}

fn permitted(task: &Task<'_>) -> Result<(), Problem> {
    editable(task)?;
    if task.basis.board.files.iter().any(|f| f.xy[0] != b'?') {
        return Err(Problem::new(
            "Commit or stash tracked changes before splitting a commit.",
        ));
    }
    if task.basis.board.ongoing.is_some() {
        edit_stop(task)?;
    }
    Ok(())
}

/// Allow edits only while the replay is paused at the original detached commit.
pub(crate) fn edit_stop(task: &Task<'_>) -> Result<(), Problem> {
    let old = head(task)?;
    let op = task
        .basis
        .board
        .ongoing
        .as_ref()
        .ok_or_else(Problem::stale)?;
    let blocked = || Problem::new("This rebase must be paused on an unchanged Edit step.");
    if op.kind != Kind::Rebase || op.unresolved || task.basis.board.walk.tips.branch.is_some() {
        return Err(blocked());
    }
    if let Some(name) = &op.rebase.as_ref().ok_or_else(blocked)?.branch {
        let name = str::from_utf8(name)
            .ok()
            .and_then(|n| n.strip_prefix("refs/heads/"))
            .ok_or_else(blocked)?;
        if task.read.protected(name)? {
            return Err(Problem::new("The original branch is protected."));
        }
    }
    let marker = Path::new(&task.id.git_dir.path).join("rebase-merge/amend");
    let mut bytes = Vec::new();
    witty_platform::open_read_no_follow(&marker)
        .map_err(|_| blocked())?
        .take(128)
        .read_to_end(&mut bytes)
        .map_err(|_| blocked())?;
    if bytes.trim_ascii() != old.as_bytes() {
        return Err(blocked());
    }
    Ok(())
}

fn changes(task: &Task<'_>) -> Result<Changes, Problem> {
    let old = head(task)?;
    permitted(task)?;
    let (_, proof) = integration::review::checked(task)?;
    let meta = complete(
        &task.read,
        &["show", "--no-patch", "--format=%P%x00%T%x00%s", old, "--"],
        65536,
    )?;
    let mut fields = meta.trim_ascii_end().split(|b| *b == 0);
    let (Some(parent), Some(tree), Some(subject)) = (fields.next(), fields.next(), fields.next())
    else {
        return Err(Problem::invalid());
    };
    if !parse::oid(parent) || !parse::oid(tree) {
        return Err(Problem::new(
            "Choose a single-parent commit at HEAD or stop at Edit during an interactive rebase.",
        ));
    }
    let parent = parse::label(parent);
    let paths = diff(task, &parent, old)?;
    if !(2..=SPLIT_PATHS).contains(&paths.len()) {
        return Err(Problem::new(
            "Choose a commit with 2–512 changed paths. For a hunk split, use mixed reset to the parent and stage each part separately.",
        ));
    }
    Ok(Changes {
        parent,
        final_tree: parse::label(tree),
        subject: parse::label(subject),
        paths,
        proof,
    })
}

fn diff(task: &Task<'_>, parent: &str, at: &str) -> Result<Vec<PathChange>, Problem> {
    let out = complete(
        &task.read,
        &[
            "diff-tree",
            "--no-commit-id",
            "-r",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "--ignore-submodules=none",
            "-z",
            parent,
            at,
            "--",
        ],
        RECORD_BYTES,
    )?;
    let mut records = out.split(|b| *b == 0);
    let mut changes = Vec::new();
    while let Some(meta) = records.next().filter(|s| !s.is_empty()) {
        let fields = meta.split(|b| *b == b' ').collect::<Vec<_>>();
        let [_, mode, _, oid, _] = fields.as_slice() else {
            return Err(Problem::invalid());
        };
        if !parse::oid(oid)
            || !matches!(
                *mode,
                b"000000" | b"100644" | b"100755" | b"120000" | b"160000"
            )
        {
            return Err(Problem::invalid());
        }
        let path = records.next().ok_or_else(Problem::invalid)?;
        literal(path)?;
        changes.push(PathChange {
            path: path.to_vec(),
            mode: parse::label(mode),
            oid: parse::label(oid),
        });
        if changes.len() > SPLIT_PATHS {
            break;
        }
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(changes)
}

pub(super) fn inspect(task: &Task<'_>) -> Result<Details, Problem> {
    let changes = changes(task)?;
    Ok(Details::Split {
        paths: changes.paths.iter().map(|c| display(&c.path)).collect(),
        subject: changes.subject,
    })
}

pub(super) fn review(
    task: &Task<'_>,
    rows: &[u32],
    first: &str,
    second: &str,
) -> Result<Preview, Problem> {
    let changes = changes(task)?;
    let selected: BTreeSet<_> = rows.iter().copied().collect();
    if !valid_text(first)
        || !valid_text(second)
        || rows.is_empty()
        || rows.len() >= changes.paths.len()
        || selected.len() != rows.len()
        || rows.iter().any(|i| *i as usize >= changes.paths.len())
    {
        return Err(Problem::new(
            "Give both commits a message and at least one changed path.",
        ));
    }
    let mut description = format!(
        "{}\n\nReplace HEAD with two commits by the same author. The final tree is unchanged. Original signatures are removed and commit hooks do not run.",
        warning(head(task)?)
    );
    for (pick, message) in [(true, first), (false, second)] {
        let _ = write!(description, "\n\n{message}");
        for (i, c) in (0u32..).zip(&changes.paths) {
            if selected.contains(&i) == pick {
                let _ = write!(description, "\n  {}", display(&c.path));
            }
        }
    }
    Ok(preview(
        "Split HEAD",
        "Split commit",
        description,
        changes.proof,
        true,
    ))
}

fn intermediate(
    task: &Task<'_>,
    changes: &Changes,
    rows: &[u32],
    index: &OsStr,
) -> Result<String, Problem> {
    let mut entries = Vec::new();
    let mut paths = BTreeSet::new();
    for delete in [true, false] {
        for row in rows {
            let change = changes
                .paths
                .get(*row as usize)
                .ok_or_else(Problem::invalid)?;
            if (change.mode == "000000") == delete {
                entries.extend(format!("{} {}\t", change.mode, change.oid).as_bytes());
                entries.extend(&change.path);
                entries.push(0);
                paths.insert(change.path.as_slice());
            }
        }
    }
    let run = |args: &[&str], input: &[u8]| {
        let args = args.iter().map(OsString::from).collect::<Vec<_>>();
        task.git(&args, input, &[("GIT_INDEX_FILE", index)], &[0])
    };
    run(&["read-tree", &changes.parent], &[])?;
    run(&["update-index", "-z", "--index-info"], &entries)?;
    let tree = run(&["write-tree"], &[])?.stdout;
    if !parse::oid(tree.trim_ascii()) {
        return Err(Problem::invalid());
    }
    let tree = parse::label(tree.trim_ascii());
    let actual = diff(task, &changes.parent, &tree)?;
    if actual.len() != paths.len() || actual.iter().any(|c| !paths.contains(c.path.as_slice())) {
        return Err(Problem::new(
            "These paths depend on each other. Keep a directory and its replacement together.",
        ));
    }
    Ok(tree)
}

fn pair(
    task: &Task<'_>,
    changes: &Changes,
    tree: &str,
    first: &str,
    second: &str,
) -> Result<String, Problem> {
    let meta = complete(
        &task.read,
        &[
            "show",
            "--no-patch",
            "--format=%an%x00%ae%x00%aI",
            head(task)?,
            "--",
        ],
        65536,
    )?;
    let author = meta
        .trim_ascii_end()
        .split(|b| *b == 0)
        .map(OsStr::from_bytes)
        .collect::<Vec<_>>();
    let [name, email, date] = author.as_slice() else {
        return Err(Problem::invalid());
    };
    let env = [
        ("GIT_AUTHOR_NAME", *name),
        ("GIT_AUTHOR_EMAIL", *email),
        ("GIT_AUTHOR_DATE", *date),
    ];
    let mut parent = changes.parent.clone();
    for (tree, message) in [(tree, first), (changes.final_tree.as_str(), second)] {
        let args = ["commit-tree", tree, "-p", &parent, "-F", "-"].map(OsString::from);
        let out = task.git(
            &args,
            format!("{}\n", message.trim()).as_bytes(),
            &env,
            &[0],
        )?;
        if out.cut || !parse::oid(out.stdout.trim_ascii()) {
            return Err(Problem::invalid());
        }
        parent = parse::label(out.stdout.trim_ascii());
    }
    Ok(parent)
}

pub(super) fn apply(
    task: &Task<'_>,
    rows: &[u32],
    first: &str,
    second: &str,
) -> Result<Success, Problem> {
    let changes = changes(task)?;
    let old = head(task)?;
    let unavailable = || Problem::new("Could not create a private index.");
    let dir = tempfile::Builder::new()
        .prefix("witty-split-")
        .tempdir()
        .map_err(|_| unavailable())?;
    let result = intermediate(task, &changes, rows, dir.path().join("index").as_os_str());
    let new = pair(task, &changes, &result?, first, second)?;
    let state = task.read.head_state()?;
    if state.head.as_deref() != Some(old) || state.branch != task.basis.board.walk.tips.branch {
        return Err(Problem::stale());
    }
    save_tip(task, old)?;
    let target = state.branch.as_deref().unwrap_or("HEAD");
    task.run(&[
        "update-ref",
        "--no-deref",
        "-m",
        "Witty split commit",
        target,
        &new,
        old,
    ])?;
    Ok(Success {
        detail: format!("Original tip saved at {}", backup_ref(old)),
        commit: Some(new),
        ..Success::new("Split HEAD into two commits")
    })
}
