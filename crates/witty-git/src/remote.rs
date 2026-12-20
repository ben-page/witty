//! Scope every operation to a checked peer. The `create` module handles a fresh
//! destination. Local settings are in `config`, advertisements in `refs`, incoming
//! updates in `fetch` and publishing in `push`.
use crate::{Git, write::Task};
use witty_core::git::{
    remote::Request,
    write::{self, Control, Prepared, Preview, Problem, Success},
};

mod checkout_pr;
mod config;
mod create;
mod fetch;
mod push;
mod refs;

pub(super) fn list_peers(
    run: &crate::runner::Run<'_>,
) -> Result<Vec<witty_core::git::remote::Peer>, witty_core::git::Failure> {
    config::list_peers(run)
}

pub(super) fn create(
    git: &Git,
    r: &write::Request,
    p: Option<&Preview>,
    c: &dyn Control,
) -> Result<(Preview, Option<Success>), Problem> {
    create::create(git, r, p, c)
}

fn validate_url(url: &str) -> Result<(), Problem> {
    if !witty_core::git::remote::valid_url(url) {
        return Err(Problem::new(
            "Use an absolute local path or a regular Git URL without embedded passwords, tokens, query strings or fragments.",
        ));
    }
    Ok(())
}

fn name(value: &str) -> Result<(), Problem> {
    if !witty_core::git::manage::valid_name(value) {
        return Err(Problem::new(
            "Enter a complete, unambiguous branch, tag or remote name.",
        ));
    }
    Ok(())
}

fn plan(title: &str, description: String, confirm: &str, destructive: bool) -> Preview {
    Preview {
        title: title.into(),
        description,
        confirm: confirm.into(),
        destructive,
        ..Preview::default()
    }
}

pub(super) fn prepare(task: &Task<'_>, request: &Request) -> Result<Prepared, Problem> {
    let remote = match request {
        Request::New { .. } => return Err(Problem::invalid()),
        Request::Inspect => return config::inspect(task),
        Request::Add { name, .. }
        | Request::Edit { name, .. }
        | Request::Remove { name }
        | Request::Fetch { name, .. }
        | Request::Pull { name, .. }
        | Request::Push { name, .. }
        | Request::CheckoutPullRequest { name, .. } => name,
    };
    name(remote)?;
    let peers = config::names(task)?;
    if peers.iter().any(|p| p == remote) == matches!(request, Request::Add { .. }) {
        return Err(Problem::new(
            "The remote list changed, or that name is already in use. Refresh and check Remotes.",
        ));
    }
    if peers
        .iter()
        .any(|p| p.starts_with(&format!("{remote}/")) || remote.starts_with(&format!("{p}/")))
    {
        return Err(Problem::new(
            "Overlapping remote names share a tracking namespace. Inspect the configuration in a terminal.",
        ));
    }
    // Include configuration in the private proof even when the displayed address is redacted.
    let config = config::stamp(task, remote)?;
    let mut p = match request {
        Request::Add { url, .. } => config::change(task, remote, Some(url), true)?,
        Request::Edit { url, .. } => config::change(task, remote, Some(url), false)?,
        Request::Remove { .. } => config::change(task, remote, None, false)?,
        Request::Fetch { prune, .. } => fetch::plan_fetch(task, remote, *prune)?,
        Request::Pull {
            branch, strategy, ..
        } => fetch::plan_pull(task, remote, branch, *strategy)?,
        Request::Push { .. } => push::preview(task, request)?,
        Request::CheckoutPullRequest {
            remote_ref,
            branch,
            worktree_path,
            ..
        } => checkout_pr::prepare(task, remote, remote_ref, branch, worktree_path.as_deref())?,
        Request::New { .. } | Request::Inspect => return Err(Problem::invalid()),
    };
    p.proof.extend(config);
    Ok(Prepared::Confirm(p))
}

pub(super) fn apply(task: &Task<'_>, request: &Request, p: &Preview) -> Result<Success, Problem> {
    match request {
        Request::New { .. } | Request::Inspect => Err(Problem::invalid()),
        Request::Add { name, url } => {
            task.run(&["remote", "add", "--", name, url])?;
            Ok(Success::new(format!("Added {name}.")))
        }
        Request::Edit { name, url } => {
            task.run(&["remote", "set-url", "--", name, url])?;
            Ok(Success::new(format!(
                "Changed the fetch address for {name}."
            )))
        }
        Request::Remove { name } => {
            task.run(&["remote", "remove", "--", name])?;
            Ok(Success::new(format!(
                "Removed {name} and its tracking refs."
            )))
        }
        Request::Fetch { name, prune } => fetch::fetch(task, name, *prune),
        Request::Pull {
            name,
            branch,
            strategy,
        } => fetch::pull(task, name, branch, *strategy, p),
        Request::Push { .. } => push::apply(task, request, p),
        Request::CheckoutPullRequest {
            name,
            remote_ref,
            branch,
            worktree_path,
        } => checkout_pr::apply(task, name, remote_ref, branch, worktree_path.as_deref(), p),
    }
}
