//! Re-open the approved target on a worker, check the original HEAD and reconstruct
//! the entire preview before running the confirmed effect. The `process` module supervises
//! subprocesses including hooks and helper descendants.

use std::ffi::{OsStr, OsString};
use std::time::{Duration, Instant};

use crate::{
    Git, extensions, identity, integration, local, manage, recovery, remote, rewrite, runner::Run,
    stage,
};
use witty_core::git::{
    Failure, Identity,
    write::{Basis, Control, Prepared, Preview, Problem, Request, Success, Writer},
};
mod process;
pub(crate) use process::external;

const DEADLINE: Duration = Duration::from_secs(300);

pub(crate) struct Task<'a> {
    pub read: Run<'a>,
    pub id: &'a Identity,
    pub basis: &'a Basis,
    pub bare: bool,
    pub control: &'a dyn Control,
}

/// Even a zero exit with cut output cannot be used as a complete proof.
pub(crate) struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub cut: bool,
}

impl Writer for Git {
    fn prepare(
        &self,
        id: Option<&Identity>,
        basis: &Basis,
        request: &Request,
        control: &dyn Control,
    ) -> Result<Prepared, Problem> {
        if control.cancelled() {
            return Err(Failure::Cancelled.into());
        }
        let Some(pin) = id else {
            return remote::create(self, request, None, control).map(|(p, _)| Prepared::Confirm(p));
        };
        control.progress("Checking the repository…");
        let cancelled = || control.cancelled();
        let task = Task::open(self, pin, basis, control, &cancelled)?;
        let result = task.propose(request)?;
        task.check()?;
        Ok(result)
    }

    fn apply(
        &self,
        id: Option<&Identity>,
        basis: &Basis,
        request: &Request,
        plan: &Preview,
        control: &dyn Control,
    ) -> Result<Success, Problem> {
        if control.cancelled() {
            return Err(Failure::Cancelled.into());
        }
        let Some(pin) = id else {
            return remote::create(self, request, Some(plan), control)?
                .1
                .ok_or_else(Problem::invalid);
        };
        control.progress("Rechecking the confirmed change…");
        let cancelled = || control.cancelled();
        let task = Task::open(self, pin, basis, control, &cancelled)?;
        let Prepared::Confirm(actual) = task.propose(request)? else {
            return Err(Problem::invalid());
        };
        if &actual != plan {
            return Err(Problem::stale());
        }
        task.check()?;
        if control.cancelled() {
            return Err(Failure::Cancelled.into());
        }
        let result = match request {
            Request::Rewrite(r) => rewrite::apply(&task, r, plan),
            Request::Recovery(r) => recovery::apply(&task, r, plan),
            Request::Extensions(r) => extensions::apply(&task, r, plan),
            Request::Local(r) => local::apply(&task, r, plan),
            Request::Stage(r) => stage::apply(&task, r, plan),
            Request::Manage(r) => manage::apply(&task, r, plan),
            Request::Integration(r) => integration::apply(&task, r, plan),
            Request::Remote(r) => remote::apply(&task, r, plan),
        };
        if identity::check(&pin.root.path, pin).is_err() {
            return Err(Problem::uncertain(
                "The repository was replaced during this action. Inspect both locations before retrying.",
            ));
        }
        result
    }
}

impl<'a> Task<'a> {
    fn open(
        git: &'a Git,
        id: &'a Identity,
        basis: &'a Basis,
        control: &'a dyn Control,
        cancelled: &'a dyn Fn() -> bool,
    ) -> Result<Self, Problem> {
        let read = Run {
            git,
            folder: &id.root.path,
            deadline: Instant::now() + DEADLINE,
            cancelled,
        };
        git.trust.check(id)?;
        let (_, bare) = read.identify(Some(id))?;
        if basis.board.root != id.root.path
            || basis.board.repo != id.common.path
            || basis.board.bare != bare
        {
            return Err(Problem::stale());
        }
        let task = Self {
            read,
            id,
            basis,
            bare,
            control,
        };
        task.check()?;
        Ok(task)
    }

    fn check(&self) -> Result<(), Problem> {
        self.read.git.trust.check(self.id)?;
        identity::check(self.read.folder, self.id)?;
        let tips = self.read.head_state()?;
        if tips.head != self.basis.board.head || tips.branch != self.basis.board.walk.tips.branch {
            return Err(Problem::stale());
        }
        self.read.remaining()?;
        Ok(())
    }

    fn propose(&self, request: &Request) -> Result<Prepared, Problem> {
        if self.control.background()
            && !matches!(request, Request::Remote(r) if matches!(r.as_ref(),witty_core::git::remote::Request::Fetch{..}))
        {
            return Err(Problem::invalid());
        }
        recovery::check_bisect(self, request)?;
        let proposal = match request {
            Request::Rewrite(r) => rewrite::prepare(self, r),
            Request::Recovery(r) => recovery::prepare(self, r),
            Request::Extensions(r) => extensions::prepare(self, r),
            Request::Local(r) => local::prepare(self, r),
            Request::Stage(r) if !self.bare => stage::prepare(self, r),
            Request::Manage(r) => manage::prepare(self, r),
            Request::Integration(r) if !self.bare => integration::prepare(self, r),
            Request::Remote(r) => remote::prepare(self, r),
            Request::Stage(_) | Request::Integration(_) => Err(Problem::invalid()),
        }?;
        if let Prepared::Confirm(p) = &proposal
            && (p.title.len() > 256
                || p.confirm.len() > 64
                || p.description.len() > 2 * 1024 * 1024
                || p.proof.len() > 16 * 1024 * 1024
                || p.exclusive.len() > witty_core::git::MAX_WORKTREES)
        {
            return Err(Problem::new(
                "The change is too large to review. Choose a smaller set of files or refs.",
            ));
        }
        Ok(proposal)
    }

    pub fn run(&self, args: &[&str]) -> Result<Output, Problem> {
        self.paths(args, &[], &[])
    }

    pub fn paths(&self, args: &[&str], paths: &[&OsStr], input: &[u8]) -> Result<Output, Problem> {
        let mut command: Vec<OsString> = args.iter().map(OsString::from).collect();
        command.extend(paths.iter().map(OsString::from));
        self.git(&command, input, &[], &[0])
    }

    pub fn git(
        &self,
        args: &[OsString],
        input: &[u8],
        env: &[(&str, &OsStr)],
        accepted: &[i32],
    ) -> Result<Output, Problem> {
        identity::check(self.read.folder, self.id)?;
        process::run(&self.read, self.control, args, input, env, accepted, false)
    }
}

/// Whether there is a Git that [`create`] can run, asked before it has a directory.
pub(crate) fn recent(git: &Git, control: &dyn Control) -> Result<(), Problem> {
    let cancelled = || control.cancelled();
    let run = Run {
        git,
        folder: "/",
        deadline: Instant::now() + DEADLINE,
        cancelled: &cancelled,
    };
    Ok(run.recent()?)
}

/// Fresh, reserved directory only. Do not let startup discover a parent repository.
pub(crate) fn create(
    git: &Git,
    folder: &str,
    args: &[&str],
    control: &dyn Control,
) -> Result<Output, Problem> {
    let cancelled = || control.cancelled();
    let run = Run {
        git,
        folder,
        deadline: Instant::now() + DEADLINE,
        cancelled: &cancelled,
    };
    let parent = std::path::Path::new(folder)
        .parent()
        .ok_or_else(Problem::invalid)?;
    let env = [("GIT_CEILING_DIRECTORIES", parent.as_os_str())];
    let command = args.iter().map(OsString::from).collect::<Vec<_>>();
    process::run(&run, control, &command, &[], &env, &[0], true)
}

impl Task<'_> {
    /// Transport is separate from local writes. It requires a checked address and
    /// never incorporates unfiltered child messages in an error.
    pub(crate) fn transport(&self, args: &[&str]) -> Result<Output, Problem> {
        identity::check(self.read.folder, self.id)?;
        let command = args.iter().map(OsString::from).collect::<Vec<_>>();
        process::run(&self.read, self.control, &command, &[], &[], &[0], true)
    }
}
