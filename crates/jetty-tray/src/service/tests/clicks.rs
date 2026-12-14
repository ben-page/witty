//! Notification clicks, reveals, closes and the overview a tray click asks for.

use super::*;

#[test]
fn click_reveals_with_the_token() {
    let h = start(Options::default());
    prime_then(&h, StatusView::NeedsYou);
    let n = h.next_note();
    assert_eq!(notified(&n).summary, "t1");
    h.broadcast(&NotificationEvent::Clicked {
        id: 1,
        token: Some("tok".into()),
    });
    assert_eq!(
        h.next_out(),
        ClientMsg::Reveal {
            term: tid(1),
            activation_token: Some(
                jetty_protocol::WireToken::try_new("tok").expect("a valid token")
            ),
        }
    );
}

#[test]
fn a_click_that_overtakes_its_id_still_reveals() {
    let (gate_tx, gate) = unbounded();
    let h = start(Options {
        gate: Some(gate),
        ..Options::default()
    });
    prime_then(&h, StatusView::NeedsYou);
    // The notification is on its way; its id is not back yet when the click comes.
    h.next_note();
    h.broadcast(&NotificationEvent::Clicked {
        id: 1,
        token: Some("early".into()),
    });
    gate_tx.send(()).unwrap();
    assert_eq!(
        h.next_out(),
        ClientMsg::Reveal {
            term: tid(1),
            activation_token: Some(
                jetty_protocol::WireToken::try_new("early").expect("a valid token")
            ),
        }
    );
}

/// A record store in memory; its clones share the entries.
#[derive(Clone, Default)]
struct MemShown(Arc<Mutex<Vec<(u32, String)>>>);

impl MemShown {
    fn entries(&self) -> Vec<(u32, String)> {
        self.0.lock().unwrap().clone()
    }

    /// Waits for the entries to become `want` (the loop saves on its own thread).
    fn wait_for(&self, want: &[(u32, String)]) {
        let end = Instant::now() + WAIT;
        while self.entries() != want && Instant::now() < end {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(self.entries(), want);
    }
}

impl ShownStore for MemShown {
    fn load(&self) -> Vec<(u32, String)> {
        self.entries()
    }

    fn save(&self, shown: &[(u32, String)]) -> Result<(), TrayError> {
        *self.0.lock().unwrap() = shown.to_vec();
        Ok(())
    }
}

#[test]
fn a_dismissed_notification_leaves_the_record() {
    // The fake notifier is not recording: the record starts as a recording notifier would have left it.
    let store = MemShown(Arc::new(Mutex::new(vec![
        (1, FIRST.to_owned()),
        (2, FIRST.to_owned()),
    ])));
    let h = start(Options {
        record: Some(ShownRecord::new(Box::new(store.clone()))),
        ..Options::default()
    });
    prime_then(&h, StatusView::NeedsYou);
    h.next_note(); // id 1
    h.broadcast(&NotificationEvent::Closed { id: 1 });
    store.wait_for(&[(2, FIRST.to_owned())]);
    // An id the service does not track (and that does not exist) leaves the record as it is.
    h.broadcast(&NotificationEvent::Closed { id: 2 });
    h.broadcast(&NotificationEvent::Closed { id: 9 });
    thread::sleep(Duration::from_millis(100));
    assert_eq!(store.entries(), [(2, FIRST.to_owned())]);
}

#[test]
fn a_close_that_overtakes_its_id_leaves_the_record_when_replayed() {
    let (gate_tx, gate) = unbounded();
    let store = MemShown(Arc::new(Mutex::new(vec![(1, FIRST.to_owned())])));
    let h = start(Options {
        gate: Some(gate),
        record: Some(ShownRecord::new(Box::new(store.clone()))),
        ..Options::default()
    });
    prime_then(&h, StatusView::NeedsYou);
    h.next_note();
    h.broadcast(&NotificationEvent::Closed { id: 1 });
    thread::sleep(Duration::from_millis(100));
    assert_eq!(store.entries(), [(1, FIRST.to_owned())], "not known yet");
    gate_tx.send(()).unwrap();
    store.wait_for(&[]);
}

#[test]
fn a_hung_notification_server_does_not_stall_the_loop() {
    let (gate_tx, gate) = unbounded();
    let h = start(Options {
        gate: Some(gate),
        ..Options::default()
    });
    prime_then(&h, StatusView::NeedsYou);
    h.next_note(); // now blocked inside `notify`
    h.tray
        .send(TrayEvent::Activated {
            token: Some("a".into()),
        })
        .unwrap();
    assert!(matches!(h.next_out(), ClientMsg::ShowOverview { .. }));
    gate_tx.send(()).unwrap();
}

#[test]
fn reveal_of_detached_launches_with_the_saved_token() {
    let h = start(Options::default());
    let v = prime_then(&h, StatusView::Idle);
    h.menu(&v, false, &TrayAction::Reveal(tid(1)), Some("tok"));
    assert_eq!(
        h.next_out(),
        ClientMsg::Reveal {
            term: tid(1),
            activation_token: Some(
                jetty_protocol::WireToken::try_new("tok").expect("a valid token")
            ),
        }
    );
    // The terminal's workspace was detached: the server asks for a window.
    h.send(ServerMsg::OpenWindow {
        workspace: WorkspaceId::from(3),
    });
    assert_eq!(
        h.next_launch(),
        (
            Launch::AttachWorkspace(WorkspaceId::from(3)),
            Some("tok".into())
        )
    );
    // A token is used once.
    h.send(ServerMsg::OpenWindow {
        workspace: WorkspaceId::from(4),
    });
    assert_eq!(
        h.next_launch(),
        (Launch::AttachWorkspace(WorkspaceId::from(4)), None)
    );

    // Too late: a token is kept 5 s.
    h.menu(&v, false, &TrayAction::Reveal(tid(1)), Some("tok2"));
    h.next_out();
    h.advance(Duration::from_secs(6));
    h.send(ServerMsg::OpenWindow {
        workspace: WorkspaceId::from(3),
    });
    assert_eq!(
        h.next_launch(),
        (Launch::AttachWorkspace(WorkspaceId::from(3)), None)
    );
}

#[test]
fn tray_click_and_close_all_ask_for_the_overview() {
    let h = start(Options::default());
    h.tray
        .send(TrayEvent::Activated {
            token: Some("a".into()),
        })
        .unwrap();
    assert_eq!(
        h.next_out(),
        ClientMsg::ShowOverview {
            activation_token: Some(jetty_protocol::WireToken::try_new("a").expect("a valid token")),
            request: OverviewRequest::Show,
        }
    );
    // Before any view the menu is the empty one.
    let empty = OverviewView::default();
    h.menu(&empty, false, &TrayAction::CloseAll, Some("b"));
    assert_eq!(
        h.next_out(),
        ClientMsg::ShowOverview {
            activation_token: Some(jetty_protocol::WireToken::try_new("b").expect("a valid token")),
            request: OverviewRequest::ConfirmQuitAll,
        }
    );
    h.menu(&empty, false, &TrayAction::NewWindow, Some("c"));
    assert_eq!(h.next_launch(), (Launch::NewWorkspace, Some("c".into())));
}

#[test]
fn open_overview_reply_launches_it() {
    let h = start(Options::default());
    let empty = OverviewView::default();
    h.menu(&empty, false, &TrayAction::OpenOverview, Some("o"));
    assert_eq!(
        h.next_out(),
        ClientMsg::ShowOverview {
            activation_token: Some(jetty_protocol::WireToken::try_new("o").expect("a valid token")),
            request: OverviewRequest::Show,
        }
    );
    // No window is open: the server asks the tray to open one for the Overview.
    h.send(ServerMsg::OpenOverview {
        request: OverviewRequest::ConfirmQuitAll,
    });
    assert_eq!(
        h.next_launch(),
        (
            Launch::Overview(OverviewRequest::ConfirmQuitAll),
            Some("o".into())
        )
    );
}
