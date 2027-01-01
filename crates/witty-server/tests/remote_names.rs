//! What a tab running ssh or a database client is called.
#![allow(clippy::expect_used)]

mod common;

use std::collections::HashMap;
use std::time::Duration;

use common::queries::server_with;
use common::{
    FakeContext, PROGRAM, TestClient, TestServer, attach, osc7_report, script, subscribe_and_sync,
};
use witty_core::{
    Branch, DatabaseProvider, ForegroundCommand, GitContext, RepoId, SshProvider, TerminalContext,
};
use witty_protocol::{ClientMsg, TerminalView, WireName, WorkspaceView};
use witty_pty::testing::TerminalScript;

const PROMPT: &str = "\x1b]133;A\x07";
const START: &str = "\x1b]133;C\x07";
const END: &str = "\x1b]133;D;0\x07";

/// A repository folder that the server's context service knows.
const FOLDER: &str = "/work/app";

/// A window on a server that knows ssh and database clients, and its terminal.
struct Window {
    c: TestClient,
    term: TerminalScript,
    _server: TestServer,
}

impl Window {
    fn new() -> Self {
        let git = GitContext {
            repo: RepoId::new(format!("{FOLDER}/.git")),
            repo_name: "app".into(),
            worktree: Some(FOLDER.into()),
            branch: Branch::Named("main".into()),
        };
        let known = HashMap::from([(FOLDER.to_owned(), TerminalContext { git: Some(git) })]);
        let (server, spawner) = server_with(|cfg| {
            cfg.programs = vec![Box::new(SshProvider), Box::new(DatabaseProvider)];
            cfg.context = Box::new(FakeContext::new(known).0);
            cfg.intervals.busy_poll = Duration::from_millis(20);
        });
        let (mut c, t) = attach(&server);
        subscribe_and_sync(&mut c);
        Self {
            c,
            term: script(&spawner, t),
            _server: server,
        }
    }

    fn prints(&self, text: &str) {
        self.term.output(text.as_bytes());
    }

    /// The shell reports [`FOLDER`]. Waits until the server has it: a report it handles with ssh in front already counts
    /// as one from ssh.
    fn shell_reports_folder(&mut self) {
        self.term.output(&osc7_report(FOLDER));
        self.c
            .wait_workspace(|v| v.terminals[0].cwd.as_deref() == Some(FOLDER));
    }

    /// The program `argv` comes to the front.
    fn runs(&self, argv: &[&str]) {
        self.term.set_foreground_command(Some(ForegroundCommand {
            name: argv[0].into(),
            argv: argv.iter().map(|arg| (*arg).to_owned()).collect(),
            stdin_is_terminal: true,
        }));
        self.term.set_foreground(Some(PROGRAM));
    }

    /// `ssh build-box` comes to the front.
    fn runs_ssh(&self) {
        self.runs(&["ssh", "build-box"]);
    }

    /// The shell is in front again.
    fn leaves(&self) {
        self.term.set_foreground(Some(self.term.shell_pid()));
    }

    /// Waits until the terminal and its tab are called `title`.
    fn wait_title(&mut self, title: &str) -> WorkspaceView {
        let wanted = |w: &WorkspaceView| {
            w.terminals.first().is_some_and(|v| v.title == *title) && w.tabs[0].title == *title
        };
        self.c.wait_workspace(wanted)
    }
}

fn place(view: &WorkspaceView) -> Option<&str> {
    view.terminals[0].place.as_ref().map(|p| p.label.as_str())
}

#[test]
fn an_ssh_tab_is_named_after_its_host() {
    let mut w = Window::new();
    w.term.output(&osc7_report(FOLDER));
    w.c.wait_workspace(|v| v.terminals[0].context.is_some());
    w.runs_ssh();
    let view = w.wait_title("build-box");
    let terminal: &TerminalView = &view.terminals[0];
    assert_eq!(
        terminal.place.as_ref().expect("a place").heading,
        "build-box"
    );
    assert_eq!(terminal.cwd.as_deref(), Some(FOLDER));
    assert!(
        terminal.context.is_some(),
        "the local context is still sent"
    );
    assert_eq!(terminal.local_context(), None);
    let overview =
        w.c.wait_overview(|o| o.workspaces[0].tabs[0].title == "build-box");
    let shown = &overview.workspaces[0].tabs[0].terminals[0].view;
    assert_eq!(shown.place, terminal.place);
}

#[test]
fn the_remote_title_follows_the_host() {
    let mut w = Window::new();
    w.runs_ssh();
    w.wait_title("build-box");
    w.prints("\x1b]2;me@build-box: ~/app\x07");
    w.wait_title("build-box · ~/app");
    // The title of a program status report wins: "deploy", in base64.
    w.prints("\x1b]7501;state=working:title=ZGVwbG95\x07");
    w.wait_title("build-box · deploy");
    w.prints("\x1b]7501;state=clear\x07");
    w.wait_title("build-box · ~/app");
}

#[test]
fn a_title_over_mosh_has_neither_its_prefix_nor_the_host_again() {
    let mut w = Window::new();
    w.runs(&["mosh-client", "-# build-box |", "192.0.2.1", "60001"]);
    // Also when the title is what the program is found by.
    w.prints("\x1b]2;[mosh] me@build-box: ~/app\x07");
    w.wait_title("build-box · ~/app");
    w.prints("\x1b]2;[mosh] htop\x07");
    w.wait_title("build-box · htop");
}

#[test]
fn a_title_the_local_shell_set_is_ignored() {
    for title in ["~/app", "ssh build-box"] {
        let mut w = Window::new();
        w.prints(&format!("\x1b]2;{title}\x07"));
        w.wait_title(title);
        w.runs_ssh();
        w.wait_title("build-box");
    }
    let mut w = Window::new();
    w.prints("\x1b]2;~/app\x07");
    w.wait_title("~/app");
    w.runs_ssh();
    w.wait_title("build-box");
    w.prints("\x1b]2;~/app\x07");
    w.wait_title("build-box · ~/app");
}

#[test]
fn a_title_starting_with_the_ssh_command_is_the_shells() {
    let mut w = Window::new();
    w.runs_ssh();
    w.wait_title("build-box");
    w.prints("\x1b]2;~/app\x07");
    w.wait_title("build-box · ~/app");
    w.prints("\x1b]2;ssh build-box\x07");
    w.wait_title("build-box");
}

#[test]
fn a_custom_name_wins() {
    let mut w = Window::new();
    let tab = w.c.wait_workspace(|v| !v.tabs.is_empty()).tabs[0].id;
    let title = Some(WireName::cut("deploys"));
    w.c.send(&ClientMsg::RenameTab { tab, title });
    w.c.wait_workspace(|v| v.tabs[0].title == "deploys");
    w.runs_ssh();
    let view = w.c.wait_workspace(|v| place(v).is_some());
    assert_eq!(view.tabs[0].title, "deploys");
    assert_eq!(view.terminals[0].title, "build-box");
}

#[test]
fn leaving_ssh_drops_the_remote_title() {
    // By the shell's end mark, and by the poll in a shell without marks.
    for marks in [true, false] {
        let mut w = Window::new();
        w.shell_reports_folder();
        if marks {
            w.prints(&format!("{PROMPT}{START}"));
        }
        w.runs_ssh();
        w.wait_title("build-box");
        w.prints("\x1b]2;htop\x07");
        w.wait_title("build-box · htop");
        w.leaves();
        if marks {
            w.prints(&format!("{END}{PROMPT}"));
        }
        let view = w.wait_title("app");
        assert_eq!(place(&view), None, "marks: {marks}");
    }
}

#[test]
fn a_title_the_shell_sets_after_its_mark_is_kept() {
    let mut w = Window::new();
    w.prints(&format!("{PROMPT}{START}"));
    w.runs_ssh();
    w.wait_title("build-box");
    w.leaves();
    w.prints(&format!("{END}\x1b]2;~/src\x07{PROMPT}"));
    let view = w.wait_title("~/src");
    assert_eq!(place(&view), None);
}

#[test]
fn a_suspended_ssh_loses_its_name_until_it_is_back() {
    let mut w = Window::new();
    w.shell_reports_folder();
    w.prints(&format!("{PROMPT}{START}"));
    w.runs_ssh();
    w.wait_title("build-box");
    w.leaves();
    w.prints(&format!("\x1b]133;D;148\x07{PROMPT}"));
    w.wait_title("app");
    w.prints(START);
    w.runs_ssh();
    w.wait_title("build-box");
}

#[test]
fn a_database_tab_is_named_after_its_database() {
    let mut w = Window::new();
    w.runs(&["psql", "postgres://bob:secret@db-1:5432/staging"]);
    let view = w.wait_title("staging@db-1 · psql");
    let place = view.terminals[0].place.as_ref().expect("a place");
    assert_eq!(
        (place.label.as_str(), place.heading.as_str()),
        ("staging@db-1", "staging@db-1 (psql)")
    );
    assert!(!format!("{view:?}").contains("secret"));
    // Its name is fixed: a title it sets is not added, and both go when it leaves.
    w.prints("\x1b]2;psql: bob\x07");
    w.prints("\x1b]2;me: ~\x07\x1b]7501;state=working\x07");
    let view =
        w.c.wait_workspace(|v| v.terminals[0].status != view.terminals[0].status);
    assert_eq!(view.tabs[0].title, "staging@db-1 · psql");
    w.leaves();
    w.c.wait_workspace(|v| v.terminals[0].place.is_none() && v.tabs[0].title != view.tabs[0].title);
}

/// Witty knows the client but not where it is, so the tab says the client and keeps its folder and branch.
#[test]
fn a_client_without_a_clear_name_shows_only_the_program() {
    let mut w = Window::new();
    w.shell_reports_folder();
    w.c.wait_workspace(|v| v.terminals[0].context.is_some());
    w.prints("\x1b]2;mysql -u root -psecret\x07");
    w.wait_title("mysql -u root -psecret");
    w.runs(&["mysql", "-u", "root", "-psecret"]);
    let view = w.wait_title("mysql");
    assert_eq!(view.terminals[0].place, None);
    assert!(view.terminals[0].local_context().is_some());
    assert!(!format!("{view:?}").contains("secret"));
    let overview =
        w.c.wait_overview(|o| o.workspaces[0].tabs[0].title == "mysql");
    assert!(!format!("{overview:?}").contains("secret"));
    w.leaves();
    let view = w.wait_title("app");
    assert!(!format!("{view:?}").contains("secret"));
}
