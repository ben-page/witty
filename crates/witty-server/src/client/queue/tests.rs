use witty_core::WindowId;
use witty_protocol::{
    ActivityEntryView, ConsentView, MAX_ACTIVITY_ENTRIES, MAX_ACTIVITY_OUTPUT, MAX_COMMAND,
    MAX_CONSENT_TEXT, Pos, PosRange, WireText, encoded_len,
};
use witty_term::TermState;
use witty_term::ports::TerminalIo;

use super::*;
use crate::query::Ask;
use crate::router::test_support::kill_counting;
use crate::term_op::TermAct;

#[test]
fn a_configured_budget_limits_the_backlog() {
    let (out, _inbox) = outbox(QueueBudget {
        bytes: 2 * 1024 * 1024,
        msgs: QueueBudget::default().msgs,
    });
    let big = || ServerMsg::SelectedText {
        text: witty_protocol::WireText::cut("x".repeat(1024 * 1024)),
    };
    // The check is on the backlog already queued: two messages (2 MiB
    // plus overhead) put it over, so the third is refused.
    assert!(out.msg(big()) && out.msg(big()));
    assert!(!out.msg(big()), "a third message is over 2 MiB");
}

#[test]
fn stuck_client_overflows_and_is_refused() {
    let (out, _inbox) = outbox(QueueBudget::default());
    let big = || ServerMsg::SelectedText {
        text: witty_protocol::WireText::cut("x".repeat(1024 * 1024)),
    };
    for i in 0..64 {
        assert!(out.msg(big()), "message {i} is accepted");
    }
    assert!(!out.msg(big()), "the 65th is refused");
}

#[test]
fn taking_a_message_makes_room_for_the_next() {
    let (out, inbox) = outbox(QueueBudget::default());
    let big = || ServerMsg::SelectedText {
        text: witty_protocol::WireText::cut("x".repeat(1024 * 1024)),
    };
    while out.msg(big()) {}
    assert!(!out.msg(big()), "full");
    let Ok(Outgoing::Msg(m)) = inbox.rx.try_recv() else {
        panic!("a queued message");
    };
    inbox.latest.uncount(&m);
    assert!(out.msg(big()), "room after the session took one");
    while let Ok(Outgoing::Msg(m)) = inbox.rx.try_recv() {
        inbox.latest.uncount(&m);
    }
    assert_eq!(inbox.latest.queued_bytes.load(Ordering::Relaxed), 0);
    assert_eq!(inbox.latest.queued_msgs.load(Ordering::Relaxed), 0);
}

#[test]
fn busy_flags_coalesce_per_terminal() {
    let (out, inbox) = outbox(QueueBudget::default());
    // Terminal 1 ends false, terminal 2 ends true.
    for i in 0..100u64 {
        let (term, busy) = if i % 2 == 0 {
            (1, i < 98)
        } else {
            (2, i < 100)
        };
        out.msg(ServerMsg::ForegroundBusy {
            term: term.into(),
            busy,
        });
    }
    assert_eq!(inbox.rx.len(), 1);
    let mut got = Vec::new();
    inbox.latest.take_into(&mut got);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(matches!(&got[0], ServerMsg::ForegroundBusy { term, busy: false } if term.0 == 1));
    assert!(matches!(&got[1], ServerMsg::ForegroundBusy { term, busy: true } if term.0 == 2));
}

fn workspace(ids: &[u64]) -> WorkspaceView {
    let terminals = ids.iter().map(|&id| witty_protocol::TerminalView {
        id: id.into(),
        ..Default::default()
    });
    WorkspaceView {
        terminals: WireVec::try_new(terminals.collect()).unwrap(),
        ..Default::default()
    }
}

#[test]
fn a_return_survives_a_reorder_and_a_rename_until_the_view_is_taken() {
    let (out, inbox) = outbox(QueueBudget::default());
    for ids in [&[1, 2][..], &[2], &[1, 2], &[2, 1]] {
        assert!(out.msg(ServerMsg::Workspace(workspace(ids))));
    }
    let mut renamed = workspace(&[2, 1]);
    renamed.name = witty_protocol::WireName::cut("new");
    assert!(out.msg(ServerMsg::Workspace(renamed.clone())));
    assert_eq!(inbox.rx.len(), 1);
    renamed.resize_after_return = [1.into()].into();
    assert_eq!(written(&inbox), [ServerMsg::Workspace(renamed)]);

    // A new group, just a reorder.
    assert!(out.msg(ServerMsg::Workspace(workspace(&[2, 1]))));
    assert!(out.msg(ServerMsg::Workspace(workspace(&[1, 2]))));
    assert_eq!(written(&inbox), [ServerMsg::Workspace(workspace(&[1, 2]))]);
}

#[test]
fn only_current_members_are_marked_even_when_full_workspaces_replace_one_another() {
    let (out, inbox) = outbox(QueueBudget::default());
    let n = u64::try_from(witty_protocol::MAX_WORKSPACE_TERMINALS).unwrap();
    for i in 0..3 {
        let ids = (i * n..(i + 1) * n).collect::<Vec<_>>();
        assert!(out.msg(ServerMsg::Workspace(workspace(&ids))));
    }
    let written = written(&inbox);
    let [ServerMsg::Workspace(view)] = written.as_slice() else {
        panic!("expected one workspace");
    };
    assert_eq!(
        view.resize_after_return.len(),
        witty_protocol::MAX_WORKSPACE_TERMINALS
    );
    assert!(
        view.resize_after_return
            .iter()
            .map(|id| id.0)
            .eq(2 * n..3 * n)
    );
}

#[test]
fn a_coalesced_workspace_keeps_its_place_before_both_shows() {
    let (out, inbox) = outbox(QueueBudget::default());
    assert!(out.msg(ServerMsg::Workspace(workspace(&[1]))));
    assert!(out.show(vec![shown(1)]));
    assert!(out.msg(ServerMsg::Workspace(workspace(&[1, 2]))));
    assert!(out.msg(ServerMsg::Workspace(workspace(&[1]))));
    assert!(out.msg(ServerMsg::Workspace(workspace(&[1, 3]))));
    assert!(out.show(vec![shown(3)]));
    assert!(matches!(inbox.rx.try_recv(), Ok(Outgoing::Latest)));
    let mut got = Vec::new();
    inbox.latest.take_into(&mut got);
    let mut expected = workspace(&[1, 3]);
    expected.resize_after_return = [3.into()].into();
    assert_eq!(got, [ServerMsg::Workspace(expected)]);
    for id in [1, 3] {
        let Ok(Outgoing::Show(list)) = inbox.rx.try_recv() else {
            panic!("expected Show {id}");
        };
        assert_eq!(list[0].id, TerminalId::from(id));
        inbox.latest.uncount_show(list.len());
    }
    assert!(inbox.rx.is_empty());
    assert_eq!(inbox.latest.queued_msgs(), 0);
}

#[test]
fn workspaces_list_is_coalesced() {
    let (out, inbox) = outbox(QueueBudget::default());
    let list = |name: &str| {
        let mut s = WorkspaceSummary::default();
        s.name = witty_protocol::WireChars::cut(name);
        vec![s]
    };
    out.workspaces(witty_protocol::WireVec::cut(list("old")));
    out.workspaces(witty_protocol::WireVec::cut(list("new")));
    assert_eq!(inbox.rx.len(), 1, "one Latest queued");
    let mut got = Vec::new();
    inbox.latest.take_into(&mut got);
    assert_eq!(
        got,
        vec![ServerMsg::Workspaces(witty_protocol::WireVec::cut(list(
            "new"
        )))]
    );
}

#[test]
fn overview_is_coalesced() {
    let (out, inbox) = outbox(QueueBudget::default());
    let view = |name: &str| {
        let mut w = witty_protocol::OverviewWorkspace::default();
        w.name = witty_protocol::WireChars::cut(name);
        let mut v = OverviewView::default();
        v.workspaces = [w].into();
        v
    };
    assert!(out.overview(view("old")));
    assert!(out.overview(view("new")));
    assert_eq!(inbox.rx.len(), 1, "one Latest queued");
    let mut got = Vec::new();
    inbox.latest.take_into(&mut got);
    assert_eq!(got, vec![ServerMsg::Overview(view("new"))]);
    drop(inbox);
    assert!(!out.overview(view("gone")), "the session has ended");
}

/// The session's writes, in order, for what `inbox` holds now, each item taken
/// (and uncounted) as the session takes it.
fn written(inbox: &Inbox) -> Vec<ServerMsg> {
    let mut got = Vec::new();
    while let Ok(o) = inbox.rx.try_recv() {
        match o {
            Outgoing::Msg(m) => {
                inbox.latest.uncount(&m);
                got.push(m);
            }
            Outgoing::Latest => inbox.latest.take_into(&mut got),
            Outgoing::Show(list) => inbox.latest.uncount_show(list.len()),
            Outgoing::Query(q) => inbox.latest.uncount_query(&q),
            Outgoing::Op(_) => inbox.latest.uncount_op(),
            Outgoing::Sync(id) => {
                let m = ServerMsg::Synced { id };
                inbox.latest.uncount(&m);
                got.push(m);
            }
            Outgoing::Forget(_) | Outgoing::Close(_) => {}
        }
    }
    got
}

#[test]
fn a_notification_is_written_before_a_later_overview() {
    let (out, inbox) = outbox(QueueBudget::default());
    let view = |name: &str| {
        let mut w = witty_protocol::OverviewWorkspace::default();
        w.name = witty_protocol::WireChars::cut(name);
        let mut v = OverviewView::default();
        v.workspaces = [w].into();
        v
    };
    let mut n = witty_protocol::NotificationView::default();
    n.body = witty_protocol::WireChars::cut("done");
    // A view waits (its `Latest` queued, not yet written), then the
    // notification, then the view it caused.
    assert!(out.overview(view("before")));
    assert!(out.msg(ServerMsg::TerminalNotification(n.clone())));
    assert!(out.overview(view("after")));
    let got = written(&inbox);
    let at = |pred: &dyn Fn(&ServerMsg) -> bool| got.iter().position(pred);
    let note = at(&|m| matches!(m, ServerMsg::TerminalNotification(_)));
    let after = at(&|m| m == &ServerMsg::Overview(view("after")));
    assert!(note.is_some() && after.is_some(), "{got:?}");
    assert!(
        note < after,
        "notification after the view it caused: {got:?}"
    );
    // Counted while waiting, uncounted once taken.
    assert_eq!(inbox.latest.queued_msgs.load(Ordering::Relaxed), 0);
}

#[test]
fn busy_flags_of_departed_terminals_are_pruned() {
    let (out, inbox) = outbox(QueueBudget::default());
    for t in 1..=3u64 {
        out.msg(ServerMsg::ForegroundBusy {
            term: t.into(),
            busy: true,
        });
    }
    out.retain_busy(&[TerminalId::from(2)]);
    let mut got = Vec::new();
    inbox.latest.take_into(&mut got);
    assert_eq!(got.len(), 1, "{got:?}");
}

/// An activity output of `len` bytes.
fn activity_output(len: usize) -> ServerMsg {
    ServerMsg::ActivityOutput {
        term: 1u64.into(),
        entry: 1,
        text: WireText::cut("x".repeat(len)),
        truncated: false,
    }
}

#[test]
fn an_activity_output_weighs_its_text() {
    let (out, _inbox) = outbox(QueueBudget {
        bytes: 2 * MAX_ACTIVITY_OUTPUT,
        msgs: 4096,
    });
    let big = || activity_output(MAX_ACTIVITY_OUTPUT);
    // Two put the backlog over 2 MiB, so the third is refused.
    assert!(out.msg(big()) && out.msg(big()));
    assert!(!out.msg(big()), "a third 1 MiB output is over 2 MiB");
}

#[test]
fn a_consent_request_and_an_activity_batch_weigh_their_text() {
    let mut consent = ConsentView::default();
    consent.path = WireText::cut("p".repeat(MAX_CONSENT_TEXT));
    consent.addition = WireText::cut("a".repeat(MAX_CONSENT_TEXT));
    let mut entry = ActivityEntryView::default();
    entry.command = WireText::cut("c".repeat(MAX_COMMAND));
    let batch = ServerMsg::Activity {
        term: 1u64.into(),
        reset: false,
        entries: WireVec::cut(vec![entry; MAX_ACTIVITY_ENTRIES]),
    };
    for (what, m) in [
        ("consent", ServerMsg::ConsentRequest(consent)),
        ("batch", batch),
    ] {
        let len = encoded_len(&m).expect("encodable");
        let size = queued_size(&m);
        assert!(size >= len, "{what} weighs {size}, under its {len} bytes");
        assert!(
            size > QUEUED_OVERHEAD + 32 * 1024,
            "{what} weighs {size}, not its text"
        );
    }
}

#[test]
fn a_query_weighs_at_least_itself() {
    let q = Query::new(
        TerminalId::from(1),
        None,
        Ask::Text {
            range: PosRange::default(),
            block: false,
        },
        1024,
    );
    assert!(
        query_size(&q) >= size_of::<Query>(),
        "a query weighs {}, under its own {} bytes",
        query_size(&q),
        size_of::<Query>()
    );
}

/// A terminal shown, with a fresh state.
fn shown(id: u64) -> Shown {
    Shown {
        id: TerminalId::from(id),
        state: SharedTerm::new(TermState::new(10, 3, 0)),
    }
}

#[test]
fn a_show_is_counted_until_taken() {
    let (out, inbox) = outbox(QueueBudget {
        bytes: usize::MAX,
        msgs: 1,
    });
    // The check is on the backlog already queued: two put it over one.
    assert!(out.show(vec![shown(1)]) && out.show(vec![shown(1), shown(2)]));
    assert!(!out.show(vec![shown(1)]), "a third Show is over the budget");
    let Ok(Outgoing::Show(list)) = inbox.rx.try_recv() else {
        panic!("a queued Show");
    };
    inbox.latest.uncount_show(list.len());
    assert!(out.show(vec![shown(1)]), "room after the session took one");
    drop(inbox);
    let (out, inbox) = outbox(QueueBudget::default());
    drop(inbox);
    assert!(!out.show(Vec::new()), "the session has ended");
}

/// A scroll of a terminal that has ended.
fn scroll() -> TermOp {
    let Shown { id, state } = shown(1);
    let io: Arc<dyn TerminalIo> = Arc::from(kill_counting().0);
    let handle = Arc::downgrade(&io);
    TermOp::new(
        id,
        WindowId::from(1),
        TermAct::Scroll(1),
        state,
        handle,
        Arc::default(),
        Arc::default(),
    )
}

#[test]
fn the_count_returns_to_zero_when_all_is_taken() {
    let (out, inbox) = outbox(QueueBudget::default());
    let mut n = NotificationView::default();
    n.body = witty_protocol::WireChars::cut("done");
    let mut consent = ConsentView::default();
    consent.addition = WireText::cut("a".repeat(1000));
    assert!(out.msg(ServerMsg::TerminalNotification(n)));
    assert!(out.msg(ServerMsg::notice("hello")));
    assert!(out.msg(activity_output(4096)));
    assert!(out.msg(ServerMsg::ConsentRequest(consent)));
    let q = Query::new(
        TerminalId::from(1),
        None,
        Ask::Span {
            request: 1,
            at: Pos::default(),
            kind: witty_protocol::SpanKind::Word,
            word_chars: "-_".repeat(100),
        },
        1024,
    );
    assert!(out.query(q));
    assert!(out.sync(7));
    assert!(out.op(scroll()));
    assert!(out.show(vec![shown(1), shown(2), shown(3)]));
    assert_eq!(inbox.latest.queued_msgs(), 8, "each is counted");
    let got = written(&inbox);
    assert_eq!(got.len(), 5, "{got:?}");
    assert_eq!(inbox.latest.queued_bytes(), 0, "bytes drift");
    assert_eq!(inbox.latest.queued_msgs(), 0, "messages drift");
}
