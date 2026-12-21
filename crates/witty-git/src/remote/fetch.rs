//! Checked branch-only updates. Ignore configured ref mappings and automatic tag
//! following, and integrate exactly the reviewed commit, never a later `FETCH_HEAD`.
use super::{Preview, Problem, Success, Task, config, name, plan, refs};
use std::fmt::Write as _;
use witty_core::git::{
    integration::{Mode, Request, Start},
    remote::Strategy,
};

fn checked_address(task: &Task<'_>, peer: &str, prune: bool) -> Result<String, Problem> {
    let url = config::address(task, peer, false)?;
    if task.control.background() {
        let policy = task
            .read
            .git
            .settings
            .fetch(&task.id.common, None)?
            .effective();
        if !policy.enabled
            || (prune && !policy.prune)
            || task.control.permitted_peer() != Some(url.as_str())
        {
            return Err(Problem::new(
                "Automatic fetch settings or the remote address changed. Review the remote and fetch manually.",
            ));
        }
    }
    Ok(url)
}

pub(super) fn plan_fetch(task: &Task<'_>, peer: &str, prune: bool) -> Result<Preview, Problem> {
    let url = checked_address(task, peer, prune)?;
    let local = refs::local(task, peer)?;
    let remote = refs::branches(task, &url)?;
    let mut body = format!(
        "Fetch all branches from {peer} ({url}) into refs/remotes/{peer}/. The working files and local branches stay in place.\n"
    );
    let mut destructive = false;
    for (branch, oid) in &remote {
        match local.get(branch) {
            None => {
                let _ = writeln!(body, "New  {peer}/{branch}  {oid}");
            }
            Some(old) if old != oid => {
                let _ = writeln!(body, "Update  {peer}/{branch}  {old} → {oid}");
            }
            Some(_) => {}
        }
    }
    if prune {
        body.push_str("\nPrune tracking refs for deleted branches.\n");
        for (branch, oid) in &local {
            if !remote.contains_key(branch) {
                destructive = true;
                let _ = writeln!(body, "Remove  {peer}/{branch}  {oid}");
            }
        }
    }
    let mut p = plan(
        "Fetch branches",
        body,
        if prune { "Fetch and prune" } else { "Fetch" },
        destructive,
    );
    if !prune || task.control.background() {
        p.watch = Some(url);
    }
    // Unchanged names also matter, especially when pruning.
    for refs in [&local, &remote] {
        for (branch, id) in refs {
            p.proof.extend(branch.as_bytes());
            p.proof.push(0);
            refs::pin(&mut p, id);
        }
        p.proof.push(0);
    }
    Ok(p)
}

pub(super) fn plan_pull(
    task: &Task<'_>,
    peer: &str,
    branch: &str,
    strategy: Strategy,
) -> Result<Preview, Problem> {
    name(branch)?;
    let board = &task.basis.board;
    let current = board
        .walk
        .tips
        .branch
        .as_deref()
        .and_then(|s| s.strip_prefix("refs/heads/"))
        .filter(|_| !task.bare)
        .ok_or_else(|| Problem::new("Check out a local branch before pulling."))?;
    let head = board.head.as_deref().ok_or_else(|| {
        Problem::new("Create a first commit or track the remote branch before pulling.")
    })?;
    if crate::integration::ongoing(&task.read, task.id, board).is_some() {
        return Err(Problem::new(
            "Finish the current Git operation before pulling.",
        ));
    }
    let status = task.read.run(
        &["status", "--porcelain=v2", "--untracked-files=all", "-z"],
        512,
    )?;
    if status.cut || !status.bytes.is_empty() || !board.files.is_empty() {
        return Err(Problem::new(
            "Commit or stash the working changes before pulling.",
        ));
    }
    if strategy == Strategy::Rebase && task.read.protected(current)? {
        return Err(Problem::new(
            "Rebasing a protected branch is disabled. Choose fast-forward or merge.",
        ));
    }
    let url = config::address(task, peer, false)?;
    let tracking = refs::local(task, peer)?.remove(branch);
    refs::direct(task, peer, branch)?;
    let remote = refs::remote(task, &url, &format!("refs/heads/{branch}"))?
        .ok_or_else(|| Problem::new("The remote branch no longer exists."))?;
    let effect = match strategy {
        Strategy::FastForward => "Fast-forward only. Stop if both branches have new commits.",
        Strategy::Merge => {
            "Fast-forward when possible. Otherwise create a merge commit and stop for conflicts if needed."
        }
        Strategy::Rebase => {
            "Rebase local commits, changing their IDs. Conflicts can pause the rebase."
        }
    };
    let mut p = plan(
        "Pull branch",
        format!(
            "Fetch {peer}/{branch} at {remote} from {url}.\nIntegrate into {current} at {head}, updating the working copy.\n{effect}"
        ),
        "Pull",
        strategy == Strategy::Rebase,
    );
    refs::pin(&mut p, &remote);
    refs::pin(&mut p, tracking.as_deref().unwrap_or(""));
    Ok(p)
}

fn transfer(task: &Task<'_>, peer: &str, branch: &str, prune: bool) -> Result<(), Problem> {
    // Recheck unattended authorization immediately before transport as well
    // as before the preview. An included URL rule may have changed.
    if task.control.background() {
        checked_address(task, peer, prune)?;
    }
    let mapping = format!("+refs/heads/{branch}:refs/remotes/{peer}/{branch}");
    task.control
        .progress("Fetching remote objects and tracking refs…");
    task.transport(&[
        "fetch",
        "--atomic",
        "--no-tags",
        "--no-prune-tags",
        "--no-write-fetch-head",
        "--no-recurse-submodules",
        "--refmap=",
        if prune { "--prune" } else { "--no-prune" },
        "--",
        peer,
        &mapping,
    ])?;
    Ok(())
}

pub(super) fn fetch(task: &Task<'_>, peer: &str, prune: bool) -> Result<Success, Problem> {
    transfer(task, peer, "*", prune)?;
    Ok(Success::new(format!("Fetched branches from {peer}.")))
}

pub(super) fn pull(
    task: &Task<'_>,
    peer: &str,
    branch: &str,
    strategy: Strategy,
    p: &Preview,
) -> Result<Success, Problem> {
    let incoming = refs::expected(p)?;
    transfer(task, peer, branch, false)?;
    let local = refs::current(task, &format!("refs/remotes/{peer}/{branch}"))?;
    let now = task.read.head_state()?;
    if local != incoming
        || now.head != task.basis.board.head
        || now.branch != task.basis.board.walk.tips.branch
    {
        return Err(Problem::new(
            "A ref changed during the fetch. Tracking refs were updated. Review again before integrating.",
        ));
    }
    task.control.progress("Integrating the fetched commit…");
    // Recheck the worktree after the transfer. Use the same options, operation
    // checks and conflict handling as a local integration of the pinned commit.
    let request = Request::Start(Start {
        mode: match strategy {
            Strategy::FastForward => Mode::FastForward,
            Strategy::Merge => Mode::Merge,
            Strategy::Rebase => Mode::Rebase,
        },
        targets: vec![incoming.to_owned()],
        mainline: None,
    });
    let super::Prepared::Confirm(plan) = crate::integration::prepare(task, &request)? else {
        return Err(Problem::invalid());
    };
    let mut result = crate::integration::apply(task, &request, &plan)?;
    if result.detail.is_empty() {
        result.message = format!("Pulled {peer}/{branch}.");
    }
    Ok(result)
}
