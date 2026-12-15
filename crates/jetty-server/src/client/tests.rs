use super::*;

#[test]
fn a_configured_budget_limits_the_backlog() {
    let (out, _inbox) = outbox(QueueBudget {
        bytes: 2 * 1024 * 1024,
        msgs: QueueBudget::default().msgs,
    });
    let big = || ServerMsg::SelectedText {
        text: jetty_protocol::WireText::cut("x".repeat(1024 * 1024)),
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
        text: jetty_protocol::WireText::cut("x".repeat(1024 * 1024)),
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
        text: jetty_protocol::WireText::cut("x".repeat(1024 * 1024)),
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

#[test]
fn workspaces_list_is_coalesced() {
    let (out, inbox) = outbox(QueueBudget::default());
    let list = |name: &str| {
        let mut s = WorkspaceSummary::default();
        s.name = jetty_protocol::WireChars::cut(name);
        vec![s]
    };
    out.workspaces(jetty_protocol::WireVec::cut(list("old")));
    out.workspaces(jetty_protocol::WireVec::cut(list("new")));
    assert_eq!(inbox.rx.len(), 1, "one Latest queued");
    let mut got = Vec::new();
    inbox.latest.take_into(&mut got);
    assert_eq!(
        got,
        vec![ServerMsg::Workspaces(jetty_protocol::WireVec::cut(list(
            "new"
        )))]
    );
}

#[test]
fn overview_is_coalesced() {
    let (out, inbox) = outbox(QueueBudget::default());
    let view = |name: &str| {
        let mut w = jetty_protocol::OverviewWorkspace::default();
        w.name = jetty_protocol::WireChars::cut(name);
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

/// The session's writes, in order, for what `inbox` holds now.
fn written(inbox: &Inbox) -> Vec<ServerMsg> {
    let mut got = Vec::new();
    while let Ok(o) = inbox.rx.try_recv() {
        match o {
            Outgoing::Msg(m) => got.push(m),
            Outgoing::Latest => inbox.latest.take_into(&mut got),
            Outgoing::Show(_)
            | Outgoing::Forget(_)
            | Outgoing::Close(_)
            | Outgoing::Query(_)
            | Outgoing::Sync(_) => {}
        }
    }
    got
}

#[test]
fn a_notification_is_written_before_a_later_overview() {
    let (out, inbox) = outbox(QueueBudget::default());
    let view = |name: &str| {
        let mut w = jetty_protocol::OverviewWorkspace::default();
        w.name = jetty_protocol::WireChars::cut(name);
        let mut v = OverviewView::default();
        v.workspaces = [w].into();
        v
    };
    let mut n = jetty_protocol::NotificationView::default();
    n.body = jetty_protocol::WireChars::cut("done");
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
