//! Fake just the blocking adapter. Retain actual Git discovery, wire framing,
//! workspace lifetime, operation scheduling, prompts and delivery.
use super::*;
use crossbeam_channel::{Receiver, Sender, bounded};
use witty_core::git::{
    Data, Failure, Identity, Query, Reader,
    write::{Basis, Control, Prepared, Preview, Problem, Prompt, Request as Work, Success, Writer},
};
use witty_protocol::AttachTo;

struct Blocking {
    git: witty_git::Git,
    started: Sender<()>,
    release: Receiver<()>,
    prompt: bool,
}

impl Reader for Blocking {
    fn read(
        &self,
        folder: &str,
        pinned: Option<&Identity>,
        query: &Query,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Identity, Data), Failure> {
        self.git.read(folder, pinned, query, cancelled)
    }
    fn writer(&self) -> Option<&dyn Writer> {
        Some(self)
    }
}

impl Writer for Blocking {
    fn prepare(
        &self,
        _: Option<&Identity>,
        _: &Basis,
        _: &Work,
        _: &dyn Control,
    ) -> Result<Prepared, Problem> {
        self.started.send(()).expect("prepared");
        Ok(Prepared::Confirm(Preview {
            title: "Review files".into(),
            description: "Selected paths only".into(),
            confirm: "Go".into(),
            ..Preview::default()
        }))
    }

    fn apply(
        &self,
        _: Option<&Identity>,
        _: &Basis,
        _: &Work,
        _: &Preview,
        c: &dyn Control,
    ) -> Result<Success, Problem> {
        c.progress("Starting test operation");
        if self.prompt {
            let answer = c.prompt(Prompt::Secret, "Test prompt");
            if answer.as_deref() != Some("fixture") {
                return Err(Problem::new("Answer declined."));
            }
        } else {
            self.release
                .recv_timeout(common::LIVENESS)
                .expect("test released the worker");
        }
        Ok(Success::new("One change complete."))
    }
}

struct Fixture {
    first: Checkout,
    started: Receiver<()>,
    release: Sender<()>,
}

fn begin(prompt: bool) -> (Fixture, u64) {
    let (home, base) = common::canonical_tempdir();
    let root = Path::new(&base);
    let (dir, _, _) = linked_checkouts(root);
    let (tx, started) = bounded(4);
    let (release, rx) = bounded(1);
    let (server, _) = TestServer::scripted_with(|cfg| {
        cfg.git = Some(Arc::new(Blocking {
            git: common::git_reader(cfg, env(root)),
            started: tx,
            release: rx,
            prompt,
        }));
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
    let mut first = Checkout {
        client,
        ws,
        tab,
        dir,
        server,
        _home: home,
    };
    first.stage(2, 1);
    let operation = first.review(2);
    started
        .recv_timeout(common::LIVENESS)
        .expect("first preparation");
    first.action(2, 1, Action::Confirm(operation));
    first.client.wait_for("worker started", |_, m| {
        matches!(m,ServerMsg::GitEvent{event,..}
        if matches!(event.as_ref(),Event::Progress(p) if p.as_str()=="Starting test operation"))
    });
    (
        Fixture {
            first,
            started,
            release,
        },
        operation,
    )
}

fn reconnect(w: &mut Checkout) {
    w.client.send(&ClientMsg::Detach);
    w.client.wait_eof();
    w.client = common::attach_with(&w.server, AttachTo::Workspace(w.ws));
    w.client
        .wait_workspace(|ws| ws.id == w.ws && ws.tabs[ws.active_tab as usize].id == w.tab);
    w.action(7, 0, Action::Recover);
}

#[test]
fn prompt_is_single_use_and_only_the_originating_window_can_reply() {
    let (mut f, operation) = begin(true);
    let w = &mut f.first;
    let (_, event) = w.reply(2);
    let Event::Prompt {
        challenge,
        kind: Prompt::Secret,
        ..
    } = event
    else {
        panic!("expected prompt")
    };
    let reply = |challenge, value: &str| Action::Reply {
        operation,
        challenge,
        answer: Some(WireText::cut(value)),
    };
    let (mut other, _) = attach(&w.server);
    other.send(&w.message(2, 1, reply(challenge, "unrelated")));
    flush(&mut other);
    w.action(2, 1, reply(challenge + 1, "stale"));
    w.action(2, 1, reply(challenge, "fixture"));
    w.action(2, 1, reply(challenge, "duplicate"));
    let result = w.result(2);
    assert!(result.success && !result.message.contains("fixture"));
}

#[test]
fn losing_a_prompt_declines_it_and_recovery_never_reopens_the_question() {
    let (mut f, _) = begin(true);
    let w = &mut f.first;
    assert!(matches!(w.reply(2).1, Event::Prompt { .. }));
    reconnect(w);
    let result = w.result(7);
    assert!(!result.success);
    assert_eq!(result.message.as_str(), "Answer declined.");
}

#[test]
fn detached_changes_finish_once_and_block_a_linked_worktree_until_completion() {
    let (mut f, _) = begin(false);
    let w = &mut f.first;
    let (mut other, _) = attach(&w.server);
    let ws = other.workspace.as_ref().expect("workspace").id;
    let docs = w.dir.parent().expect("parent").join("docs");
    let path = docs.to_str().expect("path");
    let (tab, _) = open(
        &mut other,
        ws,
        path,
        GitOpen::Folder(WirePath::new(path).expect("path")),
        1,
    );
    other.send(&ClientMsg::GitAction {
        workspace: ws,
        tab,
        request: 2,
        generation: 1,
        command: Box::new(Action::Prepare(Request::Stage(Box::new(
            stage::Request::Files {
                action: stage::Action::Unstage,
                paths: [PathKey::status(1, 0, false)].into(),
            },
        )))),
    });
    other.wait_for(
        "queued",
        |_, m| matches!(m,ServerMsg::GitEvent{event,..} if matches!(**event,Event::Progress(_))),
    );
    reconnect(w);
    w.client.wait_for("reattached",|_,m|matches!(m,ServerMsg::GitEvent{request:7,event,..} if matches!(**event,Event::Progress(_))));
    assert!(
        f.started.try_recv().is_err(),
        "linked worktree ran before release"
    );
    f.release.send(()).expect("release");
    assert!(w.result(7).success);
    f.started
        .recv_timeout(common::LIVENESS)
        .expect("linked checkout may now run");
    other.wait_for(
        "offer",
        |_, m| matches!(m,ServerMsg::GitEvent{event,..} if matches!(**event,Event::Review(_))),
    );
    assert!(
        f.started.try_recv().is_err(),
        "recovery retried the operation"
    );
}
