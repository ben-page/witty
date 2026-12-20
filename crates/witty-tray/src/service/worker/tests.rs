#![allow(clippy::unwrap_used)]
use super::*;
use crate::TrayError;
use witty_protocol::TerminalId;

/// A tray icon whose calls go to `calls`; each call first reports itself on `entered` and waits on `gate`.
struct GatedIcon {
    entered: Sender<()>,
    gate: Receiver<()>,
    calls: Sender<Option<String>>,
}

impl GatedIcon {
    fn call(&self, what: Option<String>) {
        self.entered.send(()).unwrap();
        let _ = self.gate.recv();
        self.calls.send(what).unwrap();
    }
}

impl TrayIcon for GatedIcon {
    /// Reports the model's tooltip.
    fn set(&self, m: TrayModel) -> Result<(), TrayError> {
        self.call(Some(m.tooltip));
        Ok(())
    }

    /// Reports `None`.
    fn hide(&self) -> Result<(), TrayError> {
        self.call(None);
        Ok(())
    }
}

fn model(tooltip: &str) -> TrayModel {
    TrayModel {
        tooltip: tooltip.into(),
        ..TrayModel::default()
    }
}

#[test]
fn a_hung_host_gets_the_latest_model_and_still_the_hide() {
    let wait = Duration::from_secs(2);
    let (entered_tx, entered) = unbounded();
    let (gate_tx, gate) = unbounded();
    let (calls_tx, calls) = unbounded();
    let w = IconWorker::start(GatedIcon {
        entered: entered_tx,
        gate,
        calls: calls_tx,
    })
    .unwrap();
    w.set(model("first"));
    entered.recv_timeout(wait).unwrap(); // the host hangs inside this call
    for i in 0..100 {
        w.set(model(&format!("m{i}")));
    }
    w.hide();
    for _ in 0..3 {
        gate_tx.send(()).unwrap();
    }
    let got: Vec<_> = (0..3).map(|_| calls.recv_timeout(wait).unwrap()).collect();
    assert_eq!(got, [Some("first".into()), Some("m99".into()), None]);
}

/// A notification service whose `notify` reports itself on `entered` and waits on `gate`, then answers id 1
/// from the server `:1.7`; `close` reports the id and the server on `closes`; `body_markup` answers `false`.
struct GatedNotifier {
    entered: Sender<()>,
    gate: Receiver<()>,
    closes: Sender<(u32, String)>,
}

impl Notifier for GatedNotifier {
    fn body_markup(&self) -> Result<bool, TrayError> {
        Ok(false)
    }

    fn notify(&self, _: &Notification) -> Result<Shown, TrayError> {
        self.entered.send(()).unwrap();
        let _ = self.gate.recv();
        Ok(Shown {
            id: 1,
            server: ":1.7".into(),
        })
    }

    fn close(&self, id: u32, server: &str) -> Result<(), TrayError> {
        self.closes.send((id, server.into())).unwrap();
        Ok(())
    }
}

/// The closes a [`GatedNotifier`] made: each id and the server it was closed at.
type Closes = Receiver<(u32, String)>;

/// A worker on a [`GatedNotifier`]: the worker, `entered`, the gate's sender and `closes`.
fn gated() -> (NoteWorker, Receiver<()>, Sender<()>, Closes) {
    let (entered_tx, entered) = unbounded();
    let (gate_tx, gate) = unbounded();
    let (closes_tx, closes) = unbounded();
    let notifier = GatedNotifier {
        entered: entered_tx,
        gate,
        closes: closes_tx,
    };
    let w = NoteWorker::start(
        NotificationClient {
            notifier,
            events: crossbeam_channel::never(),
            owner: Some(":1.1".into()),
        },
        0,
    )
    .unwrap();
    (w, entered, gate_tx, closes)
}

fn note() -> Notification {
    Notification {
        workspace: String::new(),
        summary: "s".into(),
        body: "b".into(),
        urgency: 1,
        expiry: crate::model::Expiry::ServiceDefault,
    }
}

#[test]
fn a_show_answered_after_retirement_is_closed_at_the_server_that_answered() {
    let wait = Duration::from_secs(2);
    let (w, entered, gate_tx, closes) = gated();
    assert!(w.show(Subject::Terminal(TerminalId::from(1)), note()));
    entered.recv_timeout(wait).unwrap(); // the server hangs inside this show
    assert_eq!(
        w.retire(),
        [NoteDone::Markup {
            markup: false,
            generation: 0
        }]
    );
    // `:1.7` answers; whoever owns the service's name by now, the close goes to `:1.7`, which gave the id.
    gate_tx.send(()).unwrap();
    assert_eq!(closes.recv_timeout(wait).unwrap(), (1, ":1.7".to_owned()));
}

#[test]
fn a_show_answered_after_retirement_is_closed_once_and_never_reported() {
    let wait = Duration::from_secs(2);
    let (w, entered, gate_tx, closes) = gated();
    assert!(w.show(Subject::Terminal(TerminalId::from(1)), note()));
    entered.recv_timeout(wait).unwrap(); // the server hangs inside this show
    assert!(matches!(w.retire().as_slice(), [NoteDone::Markup { .. }]));
    gate_tx.send(()).unwrap();
    // The worker closes it; nothing reports it, so nobody else closes it too.
    assert_eq!(closes.recv_timeout(wait).unwrap(), (1, ":1.7".to_owned()));
    w.close(9, ":1.1");
    assert_eq!(closes.recv_timeout(wait).unwrap(), (9, ":1.1".to_owned()));
    assert_eq!(w.done.try_recv().ok(), None);
}

#[test]
fn a_show_answered_before_retirement_is_reported_and_left_to_the_loop() {
    let wait = Duration::from_secs(2);
    let (w, entered, gate_tx, closes) = gated();
    let term = Subject::Terminal(TerminalId::from(1));
    assert!(w.show(term, note()));
    entered.recv_timeout(wait).unwrap();
    gate_tx.send(()).unwrap();
    // A close queued after the show is made once the worker is done with the show.
    w.close(9, ":1.1");
    assert_eq!(closes.recv_timeout(wait).unwrap(), (9, ":1.1".to_owned()));
    let shown = NoteDone::Shown {
        subject: term,
        id: 1,
        server: ":1.7".into(),
    };
    assert!(w.retire().contains(&shown));
    // The loop closes what retire reported; the worker does not close it as well.
    w.close(10, ":1.1");
    assert_eq!(closes.recv_timeout(wait).unwrap(), (10, ":1.1".to_owned()));
}

#[test]
fn a_capabilities_request_is_not_dropped_by_a_full_queue() {
    let wait = Duration::from_secs(2);
    let (w, entered, gate_tx, closes) = gated();
    let term = Subject::Terminal(TerminalId::from(1));
    assert!(w.show(term, note()));
    entered.recv_timeout(wait).unwrap(); // the server hangs inside this show
    for id in 0..NOTIFY_QUEUE {
        w.close(u32::try_from(id).unwrap(), ":1.1");
    }
    // The queue is full: the nudge is dropped, the request is not.
    w.read_capabilities(1);
    gate_tx.send(()).unwrap();
    for _ in 0..NOTIFY_QUEUE {
        closes.recv_timeout(wait).unwrap();
    }
    assert!(w.show(term, note()));
    gate_tx.send(()).unwrap();
    let mut got = Vec::new();
    while got.len() < 4 {
        got.push(w.done.recv_timeout(wait).unwrap());
    }
    let generations: Vec<_> = got
        .iter()
        .filter_map(|d| match d {
            NoteDone::Markup { generation, .. } => Some(*generation),
            NoteDone::Shown { .. } | NoteDone::Failed { .. } => None,
        })
        .collect();
    assert_eq!(
        generations,
        [0, 1],
        "read at start, then again before the next show: {got:?}"
    );
    assert!(matches!(got[3], NoteDone::Shown { .. }), "{got:?}");
}

fn click(id: u32) -> NotificationEvent {
    NotificationEvent::Clicked { id, token: None }
}

#[test]
fn early_events_replay_in_order_for_their_id_only() {
    let t0 = Instant::now();
    let mut e = Early::default();
    e.push(1, click(1), t0);
    e.push(2, click(2), t0);
    e.push(1, NotificationEvent::Closed { id: 1 }, t0);
    assert_eq!(
        e.take(1, t0),
        [click(1), NotificationEvent::Closed { id: 1 }]
    );
    assert_eq!(e.take(1, t0), []);
    assert_eq!(e.take(2, t0), [click(2)]);
}

#[test]
fn early_events_expire_and_are_capped() {
    let t0 = Instant::now();
    let mut e = Early::default();
    e.push(1, click(1), t0);
    assert_eq!(e.take(1, t0 + Early::KEEP + Duration::from_millis(1)), []);
    for id in 0..40 {
        e.push(id, click(id), t0);
    }
    assert_eq!(e.0.len(), Early::MAX);
    assert_eq!(e.take(0, t0), [], "the oldest were pushed out");
    assert_eq!(e.take(39, t0), [click(39)]);
}
