//! Display configured remotes without disclosing credentials. Inspect tracking
//! state entirely from local refs. Recheck settings even when the URL is redacted.

use super::{Prepared, Preview, Problem, Task, plan, refs, validate_url};
use crate::{parse, read::RECORD_BYTES};
use witty_core::git::{
    remote::{Change, Details, Peer, valid_url},
    write,
};

pub(super) fn list_peers(
    run: &crate::runner::Run<'_>,
) -> Result<Vec<Peer>, witty_core::git::Failure> {
    let out = run.run(&["remote"], RECORD_BYTES)?;
    if out.cut {
        return Err(witty_core::git::Failure::Read);
    }
    let names = std::str::from_utf8(&out.bytes)
        .map_err(|_| witty_core::git::Failure::Read)?
        .split_terminator('\n');
    let mut peers = Vec::new();
    for name in names.take(128) {
        if !witty_core::git::manage::valid_name(name) {
            continue;
        }
        let url_out = run.run(&["remote", "get-url", "--all", "--", name], 65536)?;
        if url_out.cut {
            continue;
        }
        let Some(url) = std::str::from_utf8(&url_out.bytes)
            .ok()
            .and_then(|s| s.strip_suffix('\n'))
            .filter(|s| !s.contains('\n') && valid_url(s))
        else {
            continue;
        };
        peers.push(Peer {
            name: name.to_owned(),
            url: url.to_owned(),
            push: None,
        });
    }
    Ok(peers)
}

pub(super) fn names(task: &Task<'_>) -> Result<Vec<String>, Problem> {
    let out = task.read.run(&["remote"], RECORD_BYTES)?;
    if out.cut {
        return Err(Problem::invalid());
    }
    Ok(std::str::from_utf8(&out.bytes)
        .map_err(|_| Problem::invalid())?
        // Keep even names that cannot be displayed for namespace overlap checks.
        .split_terminator('\n')
        .map(str::to_owned)
        .collect())
}

pub(super) fn stamp(task: &Task<'_>, name: &str) -> Result<Vec<u8>, Problem> {
    let out = task.read.paths(
        &["config", "--no-includes", "--local", "--null", "--list"],
        &[],
        RECORD_BYTES,
        false,
    )?;
    if out.cut {
        return Err(Problem::new(
            "The local Git configuration is too large to verify.",
        ));
    }
    let mut bytes = out.bytes;
    // Effective addresses account for insteadOf, pushInsteadOf and includes.
    for push in [false, true] {
        bytes.push(0);
        if let Ok(value) = urls(task, name, push) {
            bytes.extend(value);
        }
    }
    Ok(bytes)
}

fn urls(task: &Task<'_>, name: &str, push: bool) -> Result<Vec<u8>, Problem> {
    let mut args = vec!["remote", "get-url", "--all"];
    if push {
        args.push("--push");
    }
    args.extend(["--", name]);
    let out = task.read.run(&args, 65536)?;
    if out.cut {
        return Err(Problem::invalid());
    }
    Ok(out.bytes)
}

pub(super) fn address(task: &Task<'_>, name: &str, push: bool) -> Result<String, Problem> {
    let bytes = urls(task, name, push)?;
    let url = std::str::from_utf8(&bytes)
        .ok()
        .and_then(|s| s.strip_suffix('\n'))
        .ok_or_else(Problem::invalid)?;
    if url.contains('\n') {
        return Err(Problem::new(
            "This remote has several addresses. Choose a remote with one unambiguous destination.",
        ));
    }
    validate_url(url)?;
    Ok(url.to_owned())
}

fn display(task: &Task<'_>, name: &str, push: bool) -> String {
    address(task, name, push).unwrap_or_else(|_| "Address hidden".into())
}

// --get-url is a local query even for HTTP and SSH. The read runner does not
// permit a transport. Validate both the input and the URL after Git's rewriting.
fn resolve(task: &Task<'_>, url: &str) -> Result<String, Problem> {
    validate_url(url)?;
    let out = task
        .read
        .run(&["ls-remote", "--get-url", "--", url], 4097)?;
    let resolved = std::str::from_utf8(&out.bytes)
        .ok()
        .and_then(|v| v.strip_suffix('\n'))
        .filter(|s| valid_url(s));
    resolved
        .filter(|_| !out.cut)
        .map(str::to_owned)
        .ok_or_else(|| Problem::new("Git rewrites that address to an unsupported or private URL."))
}

/// `remote get-url` has already applied `insteadOf` or `pushInsteadOf`. A second
/// rewrite when advertising the URL would inspect a different endpoint from
/// the named fetch or push.
pub(super) fn stable(task: &Task<'_>, url: &str) -> Result<(), Problem> {
    if resolve(task, url)? != url {
        return Err(Problem::new(
            "Git rewrites this address more than once. Check the configured URL rules before contacting the remote.",
        ));
    }
    Ok(())
}

fn effective(task: &Task<'_>, url: &str) -> Result<String, Problem> {
    let value = resolve(task, url)?;
    if value == url {
        return Ok(value);
    }
    stable(task, &value)?;
    Ok(format!("{url}\nGit resolves this to {value}"))
}

/// Git consults fetch mappings after a named push too. A custom mapping could
/// silently advance or remove a local branch when publishing one remote ref.
pub(super) fn tracking(task: &Task<'_>, name: &str) -> Result<(), Problem> {
    let key = format!("remote.{name}.fetch");
    let out = task
        .read
        .paths(&["config", "--null", "--get-all", &key], &[], 65536, true)?;
    let expected = format!("refs/heads/*:refs/remotes/{name}/*");
    let values = std::str::from_utf8(&out.bytes).map_err(|_| Problem::invalid())?;
    if out.cut
        || values
            .split_terminator('\0')
            .any(|s| s.strip_prefix('+').unwrap_or(s) != expected)
    {
        return Err(Problem::new(
            "This remote uses a custom fetch mapping. Check its tracking namespace in a terminal.",
        ));
    }
    Ok(())
}

pub(super) fn change(
    task: &Task<'_>,
    name: &str,
    url: Option<&str>,
    adding: bool,
) -> Result<Preview, Problem> {
    let old = || display(task, name, false);
    if let Some(url) = url {
        let new = effective(task, url)?;
        if adding {
            return Ok(plan(
                "Add remote",
                format!(
                    "Add {name} at {new}.\n{}",
                    if task
                        .basis
                        .board
                        .fetch
                        .is_some_and(|p| p.effective().enabled)
                    {
                        "Automatic fetch is enabled for this repository."
                    } else {
                        "Automatic fetch is off."
                    }
                ),
                "Add remote",
                false,
            ));
        }
        let mut description = format!("Change {name} from {} to {new}.", old());
        let key = format!("remote.{name}.pushurl");
        if !task
            .read
            .paths(&["config", "--get-all", &key], &[], 4096, true)?
            .bytes
            .is_empty()
        {
            description.push_str("\nThe separately configured push address will stay in place.");
        }
        return Ok(plan("Change remote", description, "Change remote", false));
    }
    let tracked = refs::local(task, name)?;
    let mut description = format!(
        "Remove local remote {name} ({}) and its local tracking refs. The hosted repository on the server and local branches will not be deleted.\n",
        old()
    );
    for (branch, oid) in tracked {
        use std::fmt::Write as _;
        let _ = writeln!(description, "{name}/{branch}  {oid}");
    }
    Ok(plan("Remove remote", description, "Remove remote", true))
}

pub(super) fn inspect(task: &Task<'_>) -> Result<Prepared, Problem> {
    let list = names(task)?;
    let mut d = Details {
        partial: list.len() > 128,
        ..Details::default()
    };
    for name in list.into_iter().take(128) {
        if !witty_core::git::manage::valid_name(&name) {
            d.partial = true;
            continue;
        }
        let url = display(task, &name, false);
        let push = display(task, &name, true);
        d.remotes.push(Peer {
            name,
            push: (push != url).then_some(push),
            url,
        });
    }
    if let Some(head) = task.basis.board.head.as_ref()
        && task.basis.board.upstream.is_some()
    {
        let out = task.read.paths(
            &["rev-parse", "--verify", "--quiet", "@{upstream}"],
            &[],
            128,
            true,
        )?;
        // A pruned upstream does not invalidate the locally configured remotes.
        if out.bytes.is_empty() {
            d.partial = true;
            return Ok(Prepared::Details(write::Details::Remote(Box::new(d))));
        }
        let tip = out
            .bytes
            .strip_suffix(b"\n")
            .filter(|t| parse::oid(t))
            .ok_or_else(Problem::stale)?;
        let upstream = parse::label(tip);
        d.incoming = commits(task, head, &upstream, &mut d.partial)?;
        d.outgoing = commits(task, &upstream, head, &mut d.partial)?;
    }
    Ok(Prepared::Details(write::Details::Remote(Box::new(d))))
}

fn commits(
    task: &Task<'_>,
    from: &str,
    to: &str,
    partial: &mut bool,
) -> Result<Vec<Change>, Problem> {
    let range = format!("{from}..{to}");
    let out = task.read.run(
        &[
            "log",
            "--no-show-signature",
            "--format=%H%x00%s",
            "--max-count=129",
            &range,
            "--",
        ],
        RECORD_BYTES,
    )?;
    *partial |= out.cut;
    let mut changes = Vec::new();
    for line in out.bytes.split(|b| *b == b'\n') {
        if changes.len() == 128 && !line.is_empty() {
            *partial = true;
            break;
        }
        let mut parts = line.splitn(2, |b| *b == 0);
        if let (Some(oid), Some(subject)) = (parts.next(), parts.next())
            && parse::oid(oid)
        {
            changes.push(Change {
                oid: parse::label(oid),
                subject: parse::label(&subject[..subject.len().min(1024)]),
            });
        }
    }
    Ok(changes)
}
