//! Reset requires both the exact working state and the set of incoming paths.

use super::{
    Preview, Problem, Success, Task, backup_ref, commit, editable, head, preview, save_tip,
    visible_index, warning,
};
use crate::{
    integration::{self, ignored::Paths},
    manage, parse,
    read::RECORD_BYTES,
};
use std::fmt::Write as _;
use witty_core::git::recovery::Mode;

pub(super) fn review(task: &Task<'_>, at: &str, mode: Mode) -> Result<Preview, Problem> {
    manage::idle(task)?;
    editable(task)?;
    commit(task, at)?;
    let old = head(task)?;
    let (files, proof) = integration::review::checked(task)?;
    if mode != Mode::Soft {
        visible_index(task)?;
    }
    let effect = match mode {
        Mode::Soft => "Keep the entire index and working copy.",
        Mode::Mixed => {
            "Replace the index. Staged-only versions can be lost. Working files stay unchanged."
        }
        Mode::Hard => {
            "Discard staged and unstaged tracked changes. These changes may be permanently lost."
        }
    };
    let mut description = format!(
        "{} → {at}\n{}\n\n{effect}{files}",
        task.basis.board.branch,
        warning(old)
    );
    let mut args = vec![
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--name-only",
        "--no-renames",
        "-z",
    ];
    if mode == Mode::Soft {
        args.push(old);
    } else {
        args.push("--cached");
    }
    args.extend([at, "--"]);
    let out = task.read.run(&args, RECORD_BYTES)?;
    if out.cut {
        return Err(Problem::new(
            "Too many incoming paths to review this reset.",
        ));
    }
    if mode == Mode::Hard {
        Paths::all(task)?.check(task, &out)?;
    }
    if !out.bytes.is_empty() {
        description.push_str("\n\nPaths differing from the target");
        for path in parse::records(&out) {
            let _ = write!(description, "\n{}", integration::display(path));
        }
    }
    let label = format!("{mode:?} reset");
    Ok(preview(&label, &label, description, proof, true))
}

pub(super) fn apply(task: &Task<'_>, at: &str, mode: Mode) -> Result<Success, Problem> {
    let old = head(task)?;
    save_tip(task, old)?;
    let flag = match mode {
        Mode::Soft => "--soft",
        Mode::Mixed => "--mixed",
        Mode::Hard => "--hard",
    };
    task.run(&["reset", "--no-recurse-submodules", flag, at, "--"])?;
    if task.read.head_state()?.head.as_deref() != Some(at) {
        return Err(Problem::uncertain(
            "Reset returned without the expected HEAD. Inspect Git before continuing.",
        ));
    }
    Ok(Success {
        detail: format!("Original tip saved at {}", backup_ref(old)),
        ..Success::new(format!("{mode:?} reset to {at}"))
    })
}
