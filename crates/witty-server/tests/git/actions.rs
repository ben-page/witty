//! A review is tied to one window, tab, board and repository. Read the resulting
//! index and worktree with independent Git commands, including after failed reviews.
#[path = "actions/lifecycle.rs"]
mod lifecycle;
#[path = "actions/remote.rs"]
mod remote;
#[path = "actions/resolver.rs"]
mod resolver;
#[path = "actions/tools.rs"]
mod tools;
use super::*;
use std::path::{Path, PathBuf};
use witty_core::git::{Data, Failure, Identity, Query, Reader};
use witty_protocol::{
    WireText,
    review::PathKey,
    write::{Command as Action, Details, Event, Outcome, Request, stage},
};

struct Checkout {
    client: TestClient,
    ws: WorkspaceId,
    tab: TabId,
    dir: PathBuf,
    server: TestServer,
    _home: tempfile::TempDir,
}

impl Checkout {
    fn new() -> Self {
        Self::with_reader(|git| Arc::new(git))
    }

    fn with_reader(reader: impl FnOnce(witty_git::Git) -> Arc<dyn Reader>) -> Self {
        let (home, base) = common::canonical_tempdir();
        let root = Path::new(&base);
        let (dir, _, _) = linked_checkouts(root);
        let (server, _) = TestServer::scripted_with(|cfg| {
            cfg.git = Some(reader(witty_git::Git::new(env(root))));
        });
        let (mut client, _) = attach(&server);
        let ws = client.workspace.as_ref().expect("workspace").id;
        let path = dir.to_str().expect("dir");
        let (tab, _) = open(
            &mut client,
            ws,
            path,
            GitOpen::Folder(WirePath::new(path).expect("path")),
            1,
        );
        Self {
            client,
            ws,
            tab,
            dir,
            server,
            _home: home,
        }
    }
    fn message(&self, request: u64, generation: u64, cmd: Action) -> ClientMsg {
        ClientMsg::GitAction {
            workspace: self.ws,
            tab: self.tab,
            request,
            generation,
            command: Box::new(cmd),
        }
    }
    fn action(&self, request: u64, generation: u64, cmd: Action) {
        self.client.send(&self.message(request, generation, cmd));
    }
    fn stage(&self, request: u64, generation: u64) {
        self.action(
            request,
            generation,
            Action::Prepare(Request::Stage(Box::new(stage::Request::Files {
                action: stage::Action::Stage,
                paths: [PathKey::status(generation, 0, false)].into(),
            }))),
        );
    }
    fn reply(&mut self, req: u64) -> (u64, Event) {
        let r=self.client.wait_for("Git action",|_,m|
            matches!(m,ServerMsg::GitEvent{request,event,..} if *request==req && !matches!(**event,Event::Progress(_))));
        let ServerMsg::GitEvent {
            operation, event, ..
        } = r.msg
        else {
            panic!()
        };
        (operation, *event)
    }
    fn review(&mut self, req: u64) -> u64 {
        let (op, ev) = self.reply(req);
        if let Event::Finished(out) = &ev {
            panic!("{}", out.message)
        }
        let Event::Review(p) = ev else {
            panic!("expected review")
        };
        assert_eq!(p.folder.as_str(), self.dir.to_str().expect("path"));
        assert!(!p.confirm.is_empty());
        assert_ne!(op, 0);
        op
    }
    fn result(&mut self, req: u64) -> Outcome {
        let (_, ev) = self.reply(req);
        let Event::Finished(out) = ev else {
            panic!("expected outcome")
        };
        *out
    }
    fn inspect(&self, args: &[&str]) -> String {
        let o = Command::new("git")
            .current_dir(&self.dir)
            .env_clear()
            .envs(env(&self.dir))
            .args(args)
            .output()
            .expect("git");
        assert!(o.status.success());
        String::from_utf8(o.stdout).expect("bytes")
    }
    fn refresh(&mut self, req: u64) {
        ask(&self.client, self.ws, self.tab, req, 1, GitQuery::Refresh);
        assert!(matches!(
            answer(&mut self.client, req),
            GitAnswer::Snapshot(_)
        ));
    }

    fn expect_change(&mut self, what: &str, generation: u64) {
        let notice = ServerMsg::GitChanged {
            workspace: self.ws,
            tab: self.tab,
            generation,
        };
        self.client.wait_for(what, |_, msg| *msg == notice);
        self.check_changes(&[]);
    }

    /// Check exactly the notifications already sent to the router.
    fn check_changes(&mut self, expected: &[u64]) {
        let mut seen = Vec::new();
        self.client.send(&ClientMsg::Sync { id: 170 });
        self.client.wait_for("watcher barrier", |_, m| {
            if let ServerMsg::GitChanged {
                workspace,
                tab,
                generation,
            } = m
            {
                assert_eq!((*workspace, *tab), (self.ws, self.tab));
                seen.push(*generation);
            }
            matches!(m, ServerMsg::Synced { id: 170 })
        });
        assert_eq!(seen, expected);
    }
}

#[test]
fn commands_require_a_current_review_and_never_replay_a_confirmation() {
    let mut w = Checkout::new();
    let before = w.inspect(&["show", ":file"]);
    w.stage(2, 1);
    let op = w.review(2);
    assert_eq!(w.inspect(&["show", ":file"]), before);
    let (mut other, _) = attach(&w.server);
    other.send(&w.message(2, 1, Action::Confirm(op)));
    flush(&mut other);
    assert_eq!(w.inspect(&["show", ":file"]), before);
    fs::write(w.dir.join("file"), "concurrent\n").expect("agent edit");
    w.action(2, 1, Action::Confirm(op));
    let stale = w.result(2);
    assert!(!stale.success && stale.refresh);
    assert_eq!(w.inspect(&["show", ":file"]), before);
    w.refresh(3);
    w.stage(4, 3);
    let fresh = w.review(4);
    w.action(4, 3, Action::Confirm(fresh));
    let applied = w.result(4);
    assert!(applied.success && applied.refresh, "{}", applied.message);
    assert_eq!(w.inspect(&["show", ":file"]), "concurrent\n");
    fs::write(w.dir.join("file"), "later\n").expect("edit");
    w.action(4, 3, Action::Confirm(fresh));
    w.client.sync();
    assert_eq!(w.inspect(&["show", ":file"]), "concurrent\n");
    w.action(5, 0, Action::Recover);
    assert!(w.result(5).success);
}

#[test]
fn switching_away_or_refreshing_the_board_cannot_retarget_an_offer() {
    let mut w = Checkout::new();
    let before = w.inspect(&["show", ":file"]);
    w.stage(2, 1);
    let op = w.review(2);
    w.refresh(3);
    w.action(2, 1, Action::Confirm(op));
    assert!(!w.result(2).success);
    w.stage(4, 3);
    let op = w.review(4);
    w.action(4, 3, Action::Cancel(op));
    assert!(!w.result(4).success);
    w.action(4, 3, Action::Confirm(op));
    w.client.sync();
    assert_eq!(w.inspect(&["show", ":file"]), before);
}

#[test]
fn a_staged_commit_has_a_real_result_id_and_private_draft() {
    let mut w = Checkout::new();
    w.stage(2, 1);
    let op = w.review(2);
    w.action(2, 1, Action::Confirm(op));
    assert!(w.result(2).success);
    w.refresh(3);
    let prepare = |req| Action::Prepare(Request::Stage(Box::new(req)));
    w.action(4, 3, prepare(stage::Request::Compose { template: None }));
    assert!(matches!(w.reply(4).1, Event::Details(Details::Stage(_))));
    let message = WireText::cut("reviewed subject");
    let identity = Some(stage::Author {
        name: WireText::cut("Tester"),
        email: WireText::cut("tester@example.invalid"),
    });
    w.action(
        5,
        3,
        prepare(stage::Request::Commit(Box::new(stage::Commit {
            message,
            identity,
            ..Default::default()
        }))),
    );
    let op = w.review(5);
    w.action(5, 3, Action::Confirm(op));
    let outcome = w.result(5);
    assert!(outcome.success, "{}", outcome.message);
    assert_eq!(
        outcome.commit.as_deref(),
        Some(w.inspect(&["rev-parse", "HEAD"]).trim())
    );
    assert_eq!(
        w.inspect(&["log", "-1", "--format=%s"]),
        "reviewed subject\n"
    );
}

#[test]
fn a_checkout_opened_in_another_workspace_blocks_confirmed_removal() {
    use witty_protocol::write::manage::{self, Tree};
    let mut w = Checkout::new();
    let linked = w.dir.parent().expect("root").join("docs");
    let path = linked.to_str().expect("path");
    // Start with a clean, removable worktree.
    git(&linked, &["commit", "-qm", "docs detail"]);
    w.refresh(2);
    let remove = Action::Prepare(Request::Manage(Box::new(manage::Request::Tree {
        row: 1,
        action: Tree::Remove,
    })));
    w.action(3, 2, remove);
    let op = w.review(3);
    let (mut other, _) = attach(&w.server);
    let ws = other.workspace.as_ref().expect("workspace").id;
    open(
        &mut other,
        ws,
        path,
        GitOpen::Folder(WirePath::new(path).expect("path")),
        1,
    );
    w.action(3, 2, Action::Confirm(op));
    let result = w.result(3);
    assert!(
        !result.success && !result.refresh && result.message.contains("Git tab"),
        "{}",
        result.message
    );
    assert!(linked.join("file").is_file());
}

#[test]
fn forgetting_a_repository_in_a_second_window_revokes_an_open_offer() {
    let mut w = Checkout::new();
    let original = w.inspect(&["show", ":file"]);
    w.stage(2, 1);
    let op = w.review(2);
    let (mut other, _) = attach(&w.server);
    let ws = other.workspace.as_ref().expect("workspace").id;
    let linked = w.dir.parent().expect("root").join("docs");
    let path = linked.to_str().expect("path");
    let (tab, _) = open(
        &mut other,
        ws,
        path,
        GitOpen::Folder(WirePath::new(path).expect("path")),
        1,
    );
    ask(&other, ws, tab, 2, 1, GitQuery::Forget);
    assert!(matches!(answer(&mut other, 2), GitAnswer::Approval(_)));
    w.action(2, 1, Action::Confirm(op));
    let outcome = w.result(2);
    assert!(!outcome.success);
    assert_eq!(w.inspect(&["show", ":file"]), original);
    ask(&w.client, w.ws, w.tab, 3, 0, GitQuery::Refresh);
    assert!(matches!(
        answer(&mut w.client, 3),
        GitAnswer::Error {
            reconnect: true,
            ..
        }
    ));
}

/// Start each edit with a fresh checkout. A Git command can deliver more
/// callbacks after Sync and after the next refresh has rearmed the watch.
#[test]
fn edits_and_linked_branch_changes_each_wake_the_current_snapshot_once() {
    {
        let mut w = Checkout::new();
        for line in ["first", "second", "third"] {
            fs::write(w.dir.join("file"), line).expect("edit");
        }
        w.expect_change("file edit", 1);
    }
    {
        let mut w = Checkout::new();
        w.refresh(2);
        let linked = w.dir.parent().expect("home").join("docs");
        git(&linked, &["branch", "another-branch"]);
        w.expect_change("linked branch", 2);
    }
    let mut w = Checkout::new();
    w.refresh(3);
    git(&w.dir, &["add", "file"]);
    w.expect_change("index", 3);
}

#[test]
fn quick_return_reuses_real_file_rows_and_keeps_the_watch_armed() {
    let mut w = Checkout::new();
    let terminal = w.client.workspace.as_ref().expect("workspace").tabs[0].id;
    w.client.send(&ClientMsg::SelectTab { tab: terminal });
    w.client.wait_workspace(|ws| ws.active_tab == 0);
    fs::write(w.dir.join("file"), "edited while hidden\n").expect("edit");
    w.expect_change("hidden file edit", 1);
    w.client.send(&ClientMsg::SelectTab { tab: w.tab });
    w.client.wait_workspace(|ws| ws.active_tab == 1);
    ask(
        &w.client,
        w.ws,
        w.tab,
        2,
        1,
        GitQuery::File {
            row: 0,
            staged: false,
        },
    );
    assert!(
        matches!(answer(&mut w.client, 2), GitAnswer::Preview { text, .. } if text.contains("+edited while hidden"))
    );
}

/// Keep the real Git reads but control when the listener wakes the router and
/// when a refresh may publish its result.
struct HeldRefresh {
    git: witty_git::Git,
    listener: crossbeam_channel::Sender<Box<dyn Fn() + Send>>,
    release: crossbeam_channel::Receiver<()>,
}

impl Reader for HeldRefresh {
    fn read(
        &self,
        folder: &str,
        pin: Option<&Identity>,
        query: &Query,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Identity, Data), Failure> {
        let result = self.git.read(folder, pin, query, cancelled)?;
        if pin.is_some() {
            self.release
                .recv_timeout(common::LIVENESS)
                .expect("release refresh");
        }
        Ok(result)
    }

    fn observe(&self, _: &Identity, changed: Box<dyn Fn() + Send>) -> Option<Box<dyn Send>> {
        self.listener.try_send(changed).expect("one listener");
        Some(Box::new(()))
    }
}

#[test]
fn a_refresh_rearms_the_watch_at_the_start_of_the_check() {
    let (listener, events) = crossbeam_channel::bounded(1);
    let (release, gate) = crossbeam_channel::bounded(1);
    let mut w = Checkout::with_reader(|git| {
        Arc::new(HeldRefresh {
            git,
            listener,
            release: gate,
        })
    });
    let changed = events.recv_timeout(common::LIVENESS).expect("listener");

    changed();
    changed();
    w.check_changes(&[1]);

    ask(&w.client, w.ws, w.tab, 2, 1, GitQuery::Refresh);
    w.client.sync(); // The check started. Its result cannot yet reach the router.
    changed();
    changed();
    w.check_changes(&[1]);
    release.try_send(()).expect("release snapshot");
    assert!(matches!(answer(&mut w.client, 2), GitAnswer::Snapshot(_)));

    // Installing the result does not rearm the watch a second time.
    changed();
    w.check_changes(&[]);
    release.try_send(()).expect("allow next refresh");
    w.refresh(3);
    changed();
    changed();
    w.check_changes(&[3]);
}
