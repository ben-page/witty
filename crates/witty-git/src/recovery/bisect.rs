//! Native Git owns search state across tabs and restarts. Reconstruct it before
//! every mark and check all candidate paths before Git can change the checkout.

use super::{
    Details, Preview, Problem, Request, Success, Task, commit, complete, head, parse, preview,
    visible_index,
};
use crate::{
    integration::{self, ignored::Paths},
    manage,
};
use std::{ffi::OsString, io::Read as _, path::Path};
use witty_core::git::{extensions, local, recovery::Mark, remote, stage, write};

fn active(task: &Task<'_>) -> Result<bool, Problem> {
    match Path::new(&task.id.git_dir.path)
        .join("BISECT_START")
        .symlink_metadata()
    {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(Problem::stale()),
    }
}

pub(crate) fn check_bisect(task: &Task<'_>, request: &write::Request) -> Result<(), Problem> {
    use witty_core::git::manage::{Request as M, Stash};
    use write::Request as R;
    let allowed = match request {
        R::Recovery(r) => matches!(
            **r,
            Request::Status
                | Request::Bisect(_)
                | Request::Export { .. }
                | Request::Recover { .. }
                | Request::Log
                | Request::Lost
        ),
        R::Stage(r) => !matches!(**r, stage::Request::Commit(_)),
        R::Integration(r) => matches!(**r, witty_core::git::integration::Request::Open(_)),
        R::Manage(r) => matches!(
            **r,
            M::Branch { switch: false, .. }
                | M::Track { .. }
                | M::Tag { .. }
                | M::Save { .. }
                | M::Protect { .. }
                | M::Stash {
                    action: Stash::Inspect(_) | Stash::Drop,
                    ..
                }
        ),
        R::Remote(r) => !matches!(
            **r,
            remote::Request::Pull { .. }
                | remote::Request::CheckoutPullRequest {
                    worktree_path: None,
                    ..
                }
        ),
        R::Local(r) => !matches!(**r, local::Request::Run { .. }),
        R::Extensions(r) => matches!(
            **r,
            extensions::Request::Parent
                | extensions::Request::Commit(_)
                | extensions::Request::Tag(_)
        ),
        R::Rewrite(_) => false,
    };
    if !allowed && active(task)? {
        return Err(Problem::new(
            "A bisect is active. Open Bisect and restore the starting checkout before changing history.",
        ));
    }
    Ok(())
}

fn ready(task: &Task<'_>) -> Result<Vec<u8>, Problem> {
    manage::clean(task)?;
    visible_index(task)?;
    let (_, proof) = integration::review::checked(task)?;
    Ok(proof)
}

fn candidates(task: &Task<'_>, good: &str, bad: &str) -> Result<(), Problem> {
    let paths = Paths::read(task)?;
    integration::guard_ignored(task, Some(head(task)?), good)?;
    paths.replay(task, bad, Some(good))
}

pub(super) fn start(task: &Task<'_>, good: &str, bad: &str) -> Result<Preview, Problem> {
    let proof = ready(task)?;
    commit(task, good)?;
    commit(task, bad)?;
    if good == bad
        || complete(&task.read, &["merge-base", good, bad], 128)?.trim_ascii() != good.as_bytes()
    {
        return Err(Problem::new(
            "Select a good commit that predates the known bad commit on this history.",
        ));
    }
    candidates(task, good, bad)?;
    let now = head(task)?;
    let text = format!(
        "Start   {}   {now}\nGood   {good}\nBad   {bad}\n\nGit checks out test revisions. Test each checkout, then mark it good, bad or skip. Reset bisect restores the starting checkout.",
        task.basis.board.branch
    );
    Ok(preview("Start bisect", "Start search", text, proof, false))
}

struct Search {
    start: String,
    target: String,
    good: Option<String>,
    bad: Option<String>,
    log: String,
    refs: Vec<u8>,
    done: bool,
}

fn restore(task: &Task<'_>) -> Result<(String, String), Problem> {
    let mut data = Vec::new();
    let file = Path::new(&task.id.git_dir.path).join("BISECT_START");
    witty_platform::open_read_no_follow(&file)
        .and_then(|f| f.take(4097).read_to_end(&mut data))
        .map_err(|_| Problem::stale())?;
    let name = str::from_utf8(&data)
        .map_err(|_| Problem::invalid())?
        .trim_end();
    if parse::oid(name.as_bytes()) {
        return Ok((name.to_owned(), name.to_owned()));
    }
    if !witty_core::git::manage::valid_name(name) {
        return Err(Problem::invalid());
    }
    let id = complete(
        &task.read,
        &[
            "show-ref",
            "--hash",
            "--verify",
            &format!("refs/heads/{name}"),
        ],
        128,
    )?;
    if !parse::oid(id.trim_ascii()) {
        return Err(Problem::stale());
    }
    Ok((name.to_owned(), parse::label(id.trim_ascii())))
}

fn search(task: &Task<'_>) -> Result<Search, Problem> {
    let (start, target) = restore(task)?;
    let state = complete(&task.read, &["bisect", "log"], 65536)?;
    let refs = complete(
        &task.read,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "--",
            "refs/bisect/",
        ],
        65536,
    )?;
    let (mut good, mut bad) = (None, None);
    let mut other = false;
    for line in refs.split(|b| *b == b'\n').filter(|s| !s.is_empty()) {
        let mut parts = line.split(|b| *b == b' ');
        let (Some(name), Some(id)) = (parts.next(), parts.next()) else {
            return Err(Problem::stale());
        };
        if !parse::oid(id) {
            return Err(Problem::stale());
        }
        if name == b"refs/bisect/bad" {
            bad = Some(parse::label(id));
        } else if name.starts_with(b"refs/bisect/good-") {
            good = Some(parse::label(id));
        } else if !name.starts_with(b"refs/bisect/skip-") {
            other = true;
        }
    }
    let log = state
        .split(|b| *b == b'\n')
        .filter(|line| line.starts_with(b"# "))
        .map(parse::label)
        .collect::<Vec<_>>()
        .join("\n");
    let done = other
        || good.is_none()
        || bad.is_none()
        || log.lines().any(|s| {
            s.starts_with("# first bad commit:")
                || s.starts_with("# first 'bad' commit:")
                || s.starts_with("# only skipped commits left")
                || s.starts_with("# possible first bad commit:")
        });
    Ok(Search {
        start,
        target,
        good,
        bad,
        log,
        refs,
        done,
    })
}

pub(super) fn status(task: &Task<'_>) -> Result<Details, Problem> {
    if !active(task)? {
        return Ok(Details::Bisect {
            active: false,
            done: false,
            text: String::new(),
        });
    }
    let s = search(task)?;
    let text = format!(
        "Started at {}\nCurrent revision   {}\n\n{}",
        s.start,
        head(task)?,
        s.log
    );
    Ok(Details::Bisect {
        active: true,
        done: s.done,
        text,
    })
}

pub(super) fn mark(task: &Task<'_>, mark: Mark) -> Result<Preview, Problem> {
    let mut proof = ready(task)?;
    let s = search(task)?;
    proof.extend(s.refs);
    let oid = head(task)?;
    let (title, text) = if mark == Mark::Reset {
        integration::guard_ignored(task, Some(oid), &s.target)?;
        (
            "Reset bisect",
            format!(
                "End the search and return from {oid} to {} at {}.",
                s.start, s.target
            ),
        )
    } else {
        if s.done {
            return Err(Problem::new(
                "The search is complete or uses custom terms. Review the result and reset bisect.",
            ));
        }
        let expected = complete(
            &task.read,
            &["rev-parse", "--verify", "BISECT_EXPECTED_REV"],
            128,
        )?;
        if expected.trim_ascii() != oid.as_bytes() {
            return Err(Problem::new(
                "The checkout moved from Git's test revision. Inspect the search in Git or reset bisect.",
            ));
        }
        candidates(
            task,
            &s.good.ok_or_else(Problem::invalid)?,
            &s.bad.ok_or_else(Problem::invalid)?,
        )?;
        (
            "Continue bisect",
            format!("Mark {oid} as {mark:?}. Git may check out the next revision to test."),
        )
    };
    Ok(preview(
        title,
        &format!("{mark:?}"),
        format!("{text}\n\n{}", s.log),
        proof,
        false,
    ))
}

pub(super) fn apply(task: &Task<'_>, r: &Request) -> Result<Success, Problem> {
    let args = match r {
        Request::Start { good, bad } => vec!["bisect", "start", bad, good, "--"],
        Request::Bisect(Mark::Reset) => {
            let (name, target) = restore(task)?;
            task.run(&["bisect", "reset"])?;
            if active(task)? || task.read.head_state()?.head.as_deref() != Some(&target) {
                return Err(Problem::uncertain(
                    "Check the current branch and bisect state before continuing.",
                ));
            }
            return Ok(Success::new(format!("Bisect ended. Returned to {name}.")));
        }
        Request::Bisect(mark) => vec![
            "bisect",
            match mark {
                Mark::Good => "good",
                Mark::Bad => "bad",
                _ => "skip",
            },
        ],
        _ => return Err(Problem::invalid()),
    };
    let args = args.into_iter().map(OsString::from).collect::<Vec<_>>();
    let out = task.git(&args, &[], &[], &[0, 2])?;
    let s = search(task)?;
    if out.code == 2 && !s.done {
        return Err(Problem::uncertain(
            "Git stopped the search. Inspect the bisect log before continuing.",
        ));
    }
    let message = if s.done {
        "Bisect finished. Review the result and reset bisect."
    } else {
        "Test this checkout, then reopen Bisect to mark it."
    };
    Ok(Success {
        detail: s.log,
        ..Success::new(message)
    })
}
