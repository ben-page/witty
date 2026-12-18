//! Push a full, reviewed object ID to one destination. An explicit lease also
//! protects creation and deletion. Tracking refs can move independently during review.
use super::{Preview, Problem, Request, Success, Task, config, name, plan, refs};
use std::fmt::Write as _;
use witty_core::git::{RefKind, remote::Mode};

struct Push<'a> {
    remote: &'a str,
    url: String,
    source: &'a str,
    oid: String,
    dest: String,
    branch: &'a str,
    mode: Mode,
    track: bool,
}

impl<'a> Push<'a> {
    fn checked(task: &Task<'_>, request: &'a Request) -> Result<Self, Problem> {
        let Request::Push {
            name: remote,
            source,
            destination,
            mode,
            tag,
            track,
        } = request
        else {
            return Err(Problem::invalid());
        };
        name(destination)?;
        if *track && (*tag || *mode == Mode::Delete) {
            return Err(Problem::invalid());
        }
        if !tag && *mode != Mode::Publish && task.read.protected(destination)? {
            return Err(Problem::new(
                "That branch is protected. Force pushes and deletion are disabled.",
            ));
        }
        config::tracking(task, remote)?;
        if !tag {
            refs::direct(task, remote, destination)?;
        }
        let mirror = format!("remote.{remote}.mirror");
        let mirroring =
            task.read
                .paths(&["config", "--type=bool", "--get", &mirror], &[], 16, true)?;
        if !matches!(mirroring.bytes.as_slice(), b"" | b"false\n") {
            return Err(Problem::new(
                "This remote mirrors all refs. Choose a single-destination remote instead.",
            ));
        }
        let (kind, prefix) = if *tag {
            (RefKind::Tag, "refs/tags/")
        } else {
            (RefKind::Branch, "refs/heads/")
        };
        let dest = format!("{prefix}{destination}");
        let oid = if *mode == Mode::Delete {
            if !source.is_empty() {
                return Err(Problem::invalid());
            }
            String::new()
        } else {
            name(source)?;
            let board = &task.basis.board;
            let tip = board
                .references
                .iter()
                .zip(&board.manage.refs)
                .find_map(|(r, t)| t.as_ref().filter(|t| r.kind == kind && &t.name == source))
                .ok_or_else(Problem::stale)?;
            if refs::current(task, &format!("{prefix}{source}"))? != tip.oid {
                return Err(Problem::stale());
            }
            tip.oid.clone()
        };
        Ok(Self {
            remote,
            url: config::address(task, remote, true)?,
            source,
            oid,
            dest,
            branch: destination,
            mode: *mode,
            track: *track,
        })
    }

    fn old(&self, task: &Task<'_>) -> Result<String, Problem> {
        Ok(refs::remote(task, &self.url, &self.dest)?.unwrap_or_default())
    }

    fn validate(&self, task: &Task<'_>, old: &str) -> Result<(), Problem> {
        if old.is_empty() {
            if self.mode != Mode::Publish {
                return Err(Problem::new(
                    "The remote ref does not exist. Use Publish to create a new ref.",
                ));
            }
        } else if self.mode == Mode::Publish && self.oid != old {
            if self.dest.starts_with("refs/tags/") {
                return Err(Problem::new(
                    "This tag already points elsewhere. Review a replacement with an explicit lease.",
                ));
            }
            // A lease by itself allows a rewrite. Only use it for an ordinary
            // advance once the old commit is proven to be in this exact history.
            task.read.run(&["merge-base","--is-ancestor",old,&self.oid],32)
                .map_err(|_|Problem::new("The remote tip is unknown locally or the push would rewrite history. Fetch and compare first."))?;
        }
        Ok(())
    }

    fn success(&self, task: &Task<'_>) -> Result<Success, Problem> {
        let target = format!("{}/{}", self.remote, self.branch);
        let message = if self.mode == Mode::Delete {
            format!("Deleted {} from {}.", self.dest, self.remote)
        } else {
            format!("Pushed {} to {target}.", self.source)
        };
        if self.track {
            let branch = format!("refs/heads/{}", self.source);
            let upstream = format!("refs/remotes/{target}");
            if refs::current(task, &branch).as_deref() != Ok(self.oid.as_str())
                || refs::current(task, &upstream).as_deref() != Ok(self.oid.as_str())
                || task
                    .run(&[
                        "branch",
                        &format!("--set-upstream-to={upstream}"),
                        "--",
                        self.source,
                    ])
                    .is_err()
            {
                return Err(Problem::new(format!(
                    "{message} Tracking could not be set. Fetch and check the upstream before pushing again."
                )));
            }
        }
        Ok(Success::new(message))
    }
}

pub(super) fn preview(task: &Task<'_>, request: &Request) -> Result<Preview, Problem> {
    let push = Push::checked(task, request)?;
    let old = push.old(task)?;
    push.validate(task, &old)?;
    let mut body = format!(
        "Remote {} ({})\nDestination {}\n",
        push.remote, push.url, push.dest
    );
    if old.is_empty() {
        body.push_str("Create a new remote ref.\n");
    } else {
        let _ = writeln!(body, "Expected remote object  {old}");
    }
    if push.mode != Mode::Delete {
        let _ = writeln!(body, "Source {}  {}", push.source, push.oid);
    }
    if push.track {
        body.push_str("Set this local branch to track the published branch.\n");
    }
    let (title, confirm) = match push.mode {
        Mode::Publish => ("Publish changes", "Push"),
        Mode::Lease => {
            body.push_str("Replace remote history. Other commits may become unreachable. Only the exact advertised tip can be replaced.");
            ("Force push with lease", "Replace remote ref")
        }
        Mode::Delete => {
            body.push_str("Remove the remote ref. Commits reachable only here could be lost.");
            ("Delete remote ref", "Delete remote ref")
        }
    };
    let mut preview = plan(title, body, confirm, push.mode != Mode::Publish);
    refs::pin(&mut preview, &old);
    Ok(preview)
}

pub(super) fn apply(task: &Task<'_>, request: &Request, p: &Preview) -> Result<Success, Problem> {
    let push = Push::checked(task, request)?;
    let old = refs::expected(p)?;
    let lease = format!("--force-with-lease={}:{old}", push.dest);
    let mapping = format!("{}:{}", push.oid, push.dest);
    task.control.progress("Pushing the reviewed object…");
    let result = task.transport(&[
        "-c",
        "push.autoSetupRemote=false",
        "push",
        "--porcelain",
        "--no-follow-tags",
        "--recurse-submodules=no",
        &lease,
        "--",
        push.remote,
        &mapping,
    ]);
    // A server may have accepted the update before the client lost its connection.
    // Never repeat a push. Inspect the advertised ref instead.
    match push.old(task) {
        Ok(actual) if actual == push.oid => push.success(task),
        Ok(actual) if actual == old => Err(result.err().unwrap_or_else(|| {
            Problem::new(
                "The remote still advertises the old tip. Inspect remote policy and refresh.",
            )
        })),
        Ok(_) => Err(Problem::new(
            "Another update moved the remote ref. Fetch and review the competing change.",
        )),
        Err(_) => Err(Problem::uncertain(
            "Could not verify the remote tip after the push. Check connectivity, then fetch and verify it before retrying.",
        )),
    }
}
