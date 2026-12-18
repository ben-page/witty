//! External and Witty-initiated integrations in isolated worktrees.
//! `conflicts` exercises the resolver, `sequence` the commands and operation recovery.
//! `safeguards` covers ignored working files and branches outside the reviewed change.

use super::{apply, basis, environment, git, prepare, repo, snapshot};
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use witty_core::git::Snapshot;
use witty_core::git::integration::{
    Action, Body, Details, Kind, Mode, Request, Resolution, Side, Start, Ticket,
};
use witty_core::git::write::{self, Prepared, Problem, Success};
use witty_git::Git;

mod conflicts;
mod safeguards;
mod sequence;

struct Fixture {
    root: tempfile::TempDir,
    dir: PathBuf,
    reader: Git,
}

impl Fixture {
    fn new() -> Self {
        let (root, reader) = repo();
        let dir = root.path().join("repo");
        fs::write(
            root.path().join(".gitconfig"),
            "[user]\nname=Test\nemail=test@example.invalid\n",
        )
        .unwrap();
        Self { root, dir, reader }
    }

    fn diverged() -> Self {
        let repo = Self::new();
        repo.commit("base");
        repo.git(&["switch", "-c", "incoming"]);
        repo.commit("incoming");
        repo.git(&["switch", "main"]);
        repo.commit("current");
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        git(&self.dir, args)
    }

    fn conflict(&self, args: &[&str]) {
        let result = Command::new("git")
            .current_dir(&self.dir)
            .env_clear()
            .envs(environment(&self.dir))
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        assert!(!self.git(&["ls-files", "-u"]).is_empty());
    }

    fn commit(&self, text: &str) {
        fs::write(self.dir.join("file"), format!("{text}\n")).unwrap();
        self.git(&["add", "--", "file"]);
        self.git(&["commit", "-m", text]);
    }

    fn board(&self) -> Snapshot {
        snapshot(&self.reader, &self.dir).1
    }

    fn inspect(&self, path: &[u8]) -> Details {
        let (id, board) = snapshot(&self.reader, &self.dir);
        let request = wire(Request::Open(path.to_vec()));
        let Prepared::Details(write::Details::Integration(details)) =
            prepare(&self.reader, &id, &basis(&board), &request).unwrap()
        else {
            panic!()
        };
        *details
    }

    fn execute(&self, request: Request) -> Result<Success, Problem> {
        let (id, board) = snapshot(&self.reader, &self.dir);
        let mut base = basis(&board);
        if let Request::Resolve(ticket, _) = &request {
            base.ticket = Some((9, Arc::new(ticket.as_ref().clone())));
        }
        let request = wire(request);
        let Prepared::Confirm(plan) = prepare(&self.reader, &id, &base, &request)? else {
            panic!()
        };
        apply(&self.reader, &id, &base, &request, &plan)
    }

    fn resolve(&self, ticket: &Ticket, action: Resolution) -> Result<Success, Problem> {
        self.execute(Request::Resolve(Box::new(ticket.clone()), action))
    }

    fn start(&self, mode: Mode, revisions: &[&str]) -> Result<Success, Problem> {
        let targets = revisions
            .iter()
            .map(|rev| self.git(&["rev-parse", rev]))
            .collect();
        self.execute(Request::Start(Start {
            mode,
            targets,
            mainline: None,
        }))
    }

    fn file(&self) -> String {
        fs::read_to_string(self.dir.join("file")).unwrap()
    }
}

fn wire(request: Request) -> write::Request {
    write::Request::Integration(Box::new(request))
}
