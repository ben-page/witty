//! Confirm local git-flow transitions against their configured branches and
//! exact tips. Finishing keeps the source branch and never enables transport.

use super::{
    Preview, Problem, RECORD_BYTES, Request, Success, Task, complete, helper, manage, plan, setting,
};
use crate::parse::oid;
use std::fmt::Write as _;
use witty_core::git::{extensions::Flow, manage::valid_name};

const INSTALL: &str = "Install git-flow (AVH edition) on the server PATH and remove any alias.flow override to enable this command.";

fn group(kind: Flow) -> &'static str {
    match kind {
        Flow::Feature => "feature",
        Flow::Release => "release",
        Flow::Hotfix => "hotfix",
    }
}

fn config(task: &Task<'_>, key: &str) -> Result<String, Problem> {
    setting(&task.read, &format!("gitflow.{key}"))?
        .ok_or_else(|| Problem::new("Initialize Git-flow before using these branches."))
}

fn tip<'a>(refs: &'a str, full: &str) -> Option<&'a str> {
    refs.lines()
        .filter_map(|line| line.split_once(' '))
        .find_map(|(id, name)| (name == full && oid(id.as_bytes())).then_some(id))
}

fn branch<'a>(refs: &'a str, name: &str) -> Result<&'a str, Problem> {
    if !valid_name(name) {
        return Err(Problem::invalid());
    }
    tip(refs,&format!("refs/heads/{name}")).ok_or_else(||Problem::new(
        "A configured Git-flow branch is missing. Check the local production and development branches.",
    ))
}

fn change(
    task: &Task<'_>,
    refs: &str,
    kind: Flow,
    name: &str,
    finish: bool,
) -> Result<String, Problem> {
    if !valid_name(name) {
        return Err(Problem::invalid());
    }
    let main = config(task, "branch.master")?;
    let dev = config(task, "branch.develop")?;
    let prefix = config(task, &format!("prefix.{}", group(kind)))?;
    let source = format!("{prefix}{name}");
    if !valid_name(&source) || main == dev || source == main || source == dev {
        return Err(Problem::new(
            "Choose distinct, valid Git-flow branch names.",
        ));
    }
    let prod = branch(refs, &main)?;
    let develop = branch(refs, &dev)?;
    if !finish {
        if tip(refs, &format!("refs/heads/{source}")).is_some() {
            return Err(Problem::new("This Git-flow branch already exists."));
        }
        let (base, id) = if kind == Flow::Hotfix {
            (main, prod)
        } else {
            (dev, develop)
        };
        return Ok(format!(
            "Create and check out {source}\nFrom {base} at {id}"
        ));
    }
    let head = branch(refs, &source)?;
    let base = if kind == Flow::Hotfix { &main } else { &dev };
    if setting(&task.read, &format!("gitflow.branch.{source}.base"))?
        .as_ref()
        .is_some_and(|configured| configured != base)
    {
        return Err(Problem::new(
            "This branch has a custom Git-flow base. Review its merge target in a terminal.",
        ));
    }
    if task
        .basis
        .board
        .walk
        .tips
        .branch
        .as_deref()
        .and_then(|r| r.strip_prefix("refs/heads/"))
        != Some(&source)
    {
        return Err(Problem::new(
            "Check out the exact Git-flow branch before finishing it.",
        ));
    }
    let mut action = format!("Finish {source} at {head}\nDevelopment  {dev} at {develop}");
    if kind != Flow::Feature {
        let prefix = setting(&task.read, "gitflow.prefix.versiontag")?.unwrap_or_default();
        let tag = format!("{prefix}{name}");
        if !valid_name(&tag) || tip(refs, &format!("refs/tags/{tag}")).is_some() {
            return Err(Problem::new(
                "Check the version tag name. It must be valid and unused.",
            ));
        }
        let _ = write!(action, "\nProduction  {main} at {prod}\nCreate tag  {tag}");
    }
    action.push_str("\nMerge locally and keep the source branch. If a merge stops, resolve the conflicts in Working Copy.");
    Ok(action)
}

pub(super) fn prepare(task: &Task<'_>, req: &Request) -> Result<Preview, Problem> {
    let mut proof = helper(task, "flow", INSTALL)?;
    manage::clean(task)?;
    let refs = complete(
        &task.read,
        &[
            "for-each-ref",
            "--format=%(objectname) %(refname)",
            "refs/heads",
            "refs/tags",
        ],
        RECORD_BYTES,
    )?;
    let text = std::str::from_utf8(&refs).map_err(|_| Problem::invalid())?;
    let config = complete(&task.read, &["config", "--null", "--list"], RECORD_BYTES)?;
    for item in config
        .split(|&b| b == 0)
        .filter(|v| v.starts_with(b"gitflow."))
    {
        if matches!(req, Request::Finish(..))
            && (item.starts_with(b"gitflow.feature.finish.")
                || item.starts_with(b"gitflow.release.finish.")
                || item.starts_with(b"gitflow.hotfix.finish."))
        {
            return Err(Problem::new(
                "Custom Git-flow finish options require review in a terminal.",
            ));
        }
        proof.push(0);
        proof.extend(item);
    }
    let (button, desc) = match req {
        Request::InitFlow => {
            if setting(&task.read, "gitflow.branch.master")?.is_some() {
                return Err(Problem::new("Git-flow has already been initialized."));
            }
            (
                "Initialize",
                "Set up git-flow defaults in this repository. Git-flow may create and switch to a development branch.".to_owned(),
            )
        }
        Request::Start(kind, name) => ("Start", change(task, text, *kind, name, false)?),
        Request::Finish(kind, name) => ("Finish", change(task, text, *kind, name, true)?),
        Request::Parent
        | Request::Submodule(..)
        | Request::Tag(_)
        | Request::Commit(_)
        | Request::Track(_)
        | Request::Lfs(..) => return Err(Problem::invalid()),
    };
    proof.push(0);
    proof.extend(refs);
    let mut p = plan("Git-flow", button, desc, proof);
    p.destructive = matches!(req, Request::Finish(..));
    Ok(p)
}

pub(super) fn apply(task: &Task<'_>, req: &Request) -> Result<Success, Problem> {
    let args: Vec<&str> = match req {
        Request::InitFlow => vec!["flow", "init", "-d"],
        Request::Start(kind, name) => vec!["flow", group(*kind), "start", name],
        Request::Finish(Flow::Feature, name) => vec!["flow", "feature", "finish", "--keep", name],
        Request::Finish(kind, name) => {
            vec!["flow", group(*kind), "finish", "--keep", "-m", name, name]
        }
        Request::Parent
        | Request::Submodule(..)
        | Request::Tag(_)
        | Request::Commit(_)
        | Request::Track(_)
        | Request::Lfs(..) => return Err(Problem::invalid()),
    };
    task.run(&args).map_err(|mut p| {
        p.uncertain = true;
        p.message
            .push_str(" Check the current branch, tags and merge state before retrying Git-flow.");
        p
    })?;
    Ok(Success::new("Git-flow completed locally."))
}
