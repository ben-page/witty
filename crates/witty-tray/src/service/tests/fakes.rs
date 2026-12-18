//! The fakes the service tests run against: every port the loop talks to, as a channel or a shared log.

use super::*;

/// Every wait for something that should happen.
pub(super) const WAIT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq)]
pub(super) enum NoteCall {
    Notify(Notification),
    /// A close of the id at the server.
    Close(u32, String),
}

/// The server that answers for the notification service when a test starts.
pub(super) const FIRST: &str = ":1.1";

/// A close of `id` at [`FIRST`].
pub(super) fn closed(id: u32) -> NoteCall {
    NoteCall::Close(id, FIRST.into())
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum IconCall {
    Set(TrayModel),
    Hide,
    /// The icon was dropped (it unregisters).
    Dropped,
}

/// The notification clients subscribed to the server's signals ([`Harness::broadcast`]): each one's event sender,
/// alive while the client is.
pub(super) type Subscribers = Arc<Mutex<Vec<Weak<Sender<NotificationEvent>>>>>;

/// Subscribes a client that sends its events on `events`; the client holds the returned handle.
pub(super) fn subscribe(
    subscribers: &Subscribers,
    events: Sender<NotificationEvent>,
) -> Arc<Sender<NotificationEvent>> {
    let events = Arc::new(events);
    subscribers.lock().unwrap().push(Arc::downgrade(&events));
    events
}

/// Records calls and numbers notifications 1, 2, … . With a gate, `notify` waits for one message on it first;
/// so do `close` with `close_gate` and `body_markup` with `cap_gate`, each after reporting the call.
pub(super) struct FakeNotifier {
    pub(super) calls: Sender<NoteCall>,
    /// The server a show reaches: it answers the show. A test changes it to replace the server; a show already
    /// reported is answered by the server it reached.
    pub(super) server: Arc<Mutex<String>>,
    /// The last id given out; a test sets it to make a restarted server number again.
    pub(super) next: Arc<AtomicU32>,
    /// Whether it renders body markup; `None`: `body_markup` fails (no answer yet). A test may change it: a
    /// server that was replaced.
    pub(super) caps: Arc<Mutex<Option<bool>>>,
    /// One message per `body_markup` call, sent as the call starts.
    pub(super) cap_calls: Sender<()>,
    pub(super) gate: Option<Receiver<()>>,
    pub(super) close_gate: Option<Receiver<()>>,
    pub(super) cap_gate: Option<Receiver<()>>,
    /// Its subscription to the server's signals: [`Harness::broadcast`] reaches it while it lives.
    pub(super) _events: Arc<Sender<NotificationEvent>>,
}

impl Notifier for FakeNotifier {
    fn body_markup(&self) -> Result<bool, TrayError> {
        let _ = self.cap_calls.send(());
        if let Some(g) = &self.cap_gate {
            let _ = g.recv();
        }
        self.caps
            .lock()
            .unwrap()
            .ok_or(TrayError::Handshake("no capabilities in this test"))
    }

    fn notify(&self, n: &Notification) -> Result<Shown, TrayError> {
        // The answer is fixed before the call is reported: a test that changes the server or the numbering once
        // it sees the call changes the next show's answer, never this one's.
        let shown = Shown {
            id: self.next.fetch_add(1, Ordering::SeqCst) + 1,
            server: self.server.lock().unwrap().clone(),
        };
        self.calls.send(NoteCall::Notify(n.clone())).unwrap();
        if let Some(g) = &self.gate {
            let _ = g.recv();
        }
        Ok(shown)
    }

    fn close(&self, id: u32, server: &str) -> Result<(), TrayError> {
        self.calls.send(NoteCall::Close(id, server.into())).unwrap();
        if let Some(g) = &self.close_gate {
            let _ = g.recv();
        }
        Ok(())
    }
}

pub(super) struct FakeIcon(pub(super) Sender<IconCall>);

impl Drop for FakeIcon {
    fn drop(&mut self) {
        let _ = self.0.send(IconCall::Dropped);
    }
}

/// Makes a fake on demand or refuses a start, and counts every attempt.
pub(super) struct FakeStarter<T> {
    pub(super) make: Box<dyn Fn() -> Option<T> + Send>,
    pub(super) starts: Arc<AtomicUsize>,
}

impl<T> Starter<T> for FakeStarter<T> {
    fn start(&self) -> Option<T> {
        self.starts.fetch_add(1, Ordering::SeqCst);
        let service = (self.make)();
        if service.is_none() {
            tracing::warn!("fake starter refused the service");
        }
        service
    }
}

impl TrayIcon for FakeIcon {
    fn set(&self, m: TrayModel) -> Result<(), TrayError> {
        self.0.send(IconCall::Set(m)).unwrap();
        Ok(())
    }

    fn hide(&self) -> Result<(), TrayError> {
        self.0.send(IconCall::Hide).unwrap();
        Ok(())
    }
}

/// Records launches. With `park`, each launch then reports itself on the first channel and waits for one message
/// on the second: the loop is held inside it.
pub(super) struct FakeLauncher {
    pub(super) launches: Sender<(Launch, Option<String>)>,
    pub(super) park: Option<(Sender<()>, Receiver<()>)>,
}

impl Launcher for FakeLauncher {
    fn launch(&self, what: Launch, token: Option<String>) -> std::io::Result<()> {
        self.launches.send((what, token)).unwrap();
        if let Some((entered, release)) = &self.park {
            entered.send(()).unwrap();
            let _ = release.recv();
        }
        Ok(())
    }
}

pub(super) struct FakeWriter(pub(super) Sender<()>);

impl ConfigWriter for FakeWriter {
    fn hide_permanently(&self) -> Result<(), TrayError> {
        self.0.send(()).unwrap();
        Ok(())
    }
}

/// A hints store that keeps what it is given in memory.
pub(super) struct FakeHintStore(pub(super) Arc<Mutex<Vec<Hints>>>);

impl HintStore for FakeHintStore {
    fn save(&self, hints: Hints) -> Result<(), TrayError> {
        self.0.lock().unwrap().push(hints);
        Ok(())
    }
}

/// How a test's service is built.
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent test switches, each read once by `start`"
)]
pub(super) struct Options {
    pub(super) notifier: bool,
    pub(super) tray: bool,
    /// Whether the notifier renders body markup; `None`: it does not answer.
    pub(super) caps: Option<bool>,
    pub(super) gate: Option<Receiver<()>>,
    /// The first notifier's `close` waits on it.
    pub(super) close_gate: Option<Receiver<()>>,
    /// The first notifier's `body_markup` waits on it.
    pub(super) cap_gate: Option<Receiver<()>>,
    /// The launcher's park ([`FakeLauncher`]).
    pub(super) park: Option<(Sender<()>, Receiver<()>)>,
    /// The first client's events reach the loop through a rendezvous: [`Harness::broadcast`] returns once the
    /// loop has taken the event, so whatever the test sends next is handled after it.
    pub(super) rendezvous: bool,
    pub(super) settings: NotificationSettings,
    pub(super) hints: Hints,
    /// How long the service waits for its notification worker at the end (`None`: the default).
    pub(super) exit_wait: Option<Duration>,
    /// The bus closes inside the loop, right after `select!` returns an enable change and before the loop
    /// checks the bus again ([`TrayService::with_after_select`]); [`Harness::bus_closed`] is `None`.
    pub(super) close_bus_on_enabled: bool,
    /// The settings errors at start ([`TrayService::with_settings_errors`]).
    pub(super) settings_errors: Vec<SettingsError>,
    /// The record the service keeps ([`TrayService::with_shown_record`]).
    pub(super) record: Option<ShownRecord>,
    /// The maker of tokens for clicks with none ([`TrayService::with_click_token`]).
    pub(super) click_token: FakeClickToken,
}

/// Counts its calls and answers `answer`; keeps a host's token unless it is `unusable`.
#[derive(Clone)]
pub(super) struct FakeClickToken {
    pub(super) calls: Arc<AtomicUsize>,
    pub(super) answer: Option<String>,
    pub(super) unusable: Option<&'static str>,
}

impl FakeClickToken {
    pub(super) fn answering(answer: Option<&str>) -> Self {
        Self {
            calls: Arc::new(AtomicUsize::new(0)),
            answer: answer.map(str::to_owned),
            unusable: None,
        }
    }

    pub(super) fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl ClickToken for FakeClickToken {
    fn mint(&self) -> Option<String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.answer.clone()
    }

    fn serves(&self, host: &str) -> bool {
        self.unusable != Some(host)
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            notifier: true,
            tray: true,
            caps: None,
            gate: None,
            close_gate: None,
            cap_gate: None,
            park: None,
            rendezvous: false,
            settings: NotificationSettings::default(),
            hints: Hints::default(),
            exit_wait: None,
            close_bus_on_enabled: false,
            settings_errors: Vec::new(),
            record: None,
            click_token: FakeClickToken::answering(None),
        }
    }
}

#[test]
fn the_fake_meets_the_starter_contract() {
    let (tx, calls) = unbounded();
    let first = std::sync::atomic::AtomicBool::new(true);
    let starter = FakeStarter {
        make: Box::new(move || {
            (!first.swap(false, Ordering::SeqCst)).then(|| FakeIcon(tx.clone()))
        }),
        starts: Arc::default(),
    };
    crate::conformance::starter(&starter, |icon| icon.hide().unwrap());
    assert_eq!(starter.starts.load(Ordering::SeqCst), 3);
    assert_eq!(
        calls.try_iter().collect::<Vec<_>>(),
        [
            IconCall::Hide,
            IconCall::Dropped,
            IconCall::Hide,
            IconCall::Dropped
        ]
    );
}
