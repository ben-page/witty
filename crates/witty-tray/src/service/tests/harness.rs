//! A running service with both ends of everything it talks to, and the helpers tests read it with.

use super::*;

/// A running service and both ends of everything it talks to. The clock starts at `t0` and moves only when the
/// test moves it; the wall clock starts at [`wall0`], moves with it, and moves alone on [`Harness::suspend`]. The next
/// local midnight is `wall0() + 5 h`.
pub(super) struct Harness {
    pub(super) out: Receiver<ClientMsg>,
    pub(super) server: Option<Sender<ServerMsg>>,
    pub(super) tray: Sender<TrayEvent>,
    pub(super) settings: Sender<NotificationSettings>,
    pub(super) enabled: Sender<(bool, bool)>,
    /// Each reload's settings errors, through a rendezvous: [`Harness::reload`] returns once the loop has taken
    /// them, so whatever the test sends next is handled after them.
    pub(super) settings_errors: Sender<Vec<SettingsError>>,
    pub(super) note_starts: Arc<AtomicUsize>,
    pub(super) tray_starts: Arc<AtomicUsize>,
    pub(super) check: Sender<ServiceCheck>,
    pub(super) note_calls: Receiver<NoteCall>,
    /// One message per `body_markup` call of any notifier.
    pub(super) cap_calls: Receiver<()>,
    /// What the first notifier answers to `body_markup`.
    pub(super) caps: Arc<Mutex<Option<bool>>>,
    /// The first notifier's last id.
    pub(super) next_id: Arc<AtomicU32>,
    /// The server every notifier's shows reach ([`FakeNotifier::server`]).
    pub(super) answering: Arc<Mutex<String>>,
    pub(super) icon_calls: Receiver<IconCall>,
    pub(super) launches: Receiver<(Launch, Option<String>)>,
    pub(super) writes: Receiver<()>,
    pub(super) now: Arc<Mutex<Instant>>,
    pub(super) wall: Arc<Mutex<SystemTime>>,
    pub(super) ended: Receiver<Ended>,
    /// Dropping it is the session bus going away.
    pub(super) bus_closed: Option<Sender<()>>,
    /// The hints the service saved, in order.
    pub(super) saved_hints: Arc<Mutex<Vec<Hints>>>,
    pub(super) subscribers: Subscribers,
    /// The fake timer's ends ([`Harness::next_timer`], [`Harness::fire`]).
    pub(super) timer: TimerEnds,
}

/// The service's exit wait in a test that sets none: long enough that a starved worker still closes everything.
pub(super) const TEST_EXIT_WAIT: Duration = Duration::from_secs(10);

pub(super) const MIDNIGHT: Duration = Duration::from_hours(5);

/// The wall clock's start.
pub(super) fn wall0() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_hours(500_000)
}

/// The notifiers' ends that a test reads.
pub(super) struct NoteEnds {
    pub(super) calls: Receiver<NoteCall>,
    pub(super) cap_calls: Receiver<()>,
    pub(super) caps: Arc<Mutex<Option<bool>>>,
    pub(super) next_id: Arc<AtomicU32>,
    pub(super) answering: Arc<Mutex<String>>,
    pub(super) subscribers: Subscribers,
}

/// A notification client: `notifier` built around the sending end of its own events channel, a rendezvous
/// when `rendezvous`. It starts from the server its shows reach now.
pub(super) fn client(
    rendezvous: bool,
    notifier: impl FnOnce(Sender<NotificationEvent>) -> FakeNotifier,
) -> NotificationClient<FakeNotifier> {
    let (tx, events) = if rendezvous { bounded(0) } else { unbounded() };
    let notifier = notifier(tx);
    let owner = Some(notifier.server.lock().unwrap().clone());
    NotificationClient {
        notifier,
        events,
        owner,
    }
}

/// The first notification client (if `o.notifier`), the starter of later ones, and their ends.
pub(super) fn notifiers(
    o: &mut Options,
    starts: &Arc<AtomicUsize>,
) -> (
    Option<NotificationClient<FakeNotifier>>,
    FakeStarter<NotificationClient<FakeNotifier>>,
    NoteEnds,
) {
    let (calls_tx, calls) = unbounded();
    let (cap_tx, cap_calls) = unbounded();
    let caps = Arc::new(Mutex::new(o.caps));
    let next_id = Arc::new(AtomicU32::new(0));
    let answering = Arc::new(Mutex::new(FIRST.to_owned()));
    let subscribers = Subscribers::default();
    let first = o.notifier.then(|| {
        client(o.rendezvous, |events| FakeNotifier {
            calls: calls_tx.clone(),
            server: Arc::clone(&answering),
            next: Arc::clone(&next_id),
            caps: Arc::clone(&caps),
            cap_calls: cap_tx.clone(),
            gate: o.gate.take(),
            close_gate: o.close_gate.take(),
            cap_gate: o.cap_gate.take(),
            _events: subscribe(&subscribers, events),
        })
    });
    let (shared_caps, subs) = (Arc::clone(&caps), Arc::clone(&subscribers));
    let shared_server = Arc::clone(&answering);
    let starter = FakeStarter {
        make: Box::new(move || {
            Some(client(false, |events| FakeNotifier {
                calls: calls_tx.clone(),
                server: Arc::clone(&shared_server),
                next: Arc::new(AtomicU32::new(0)),
                caps: Arc::clone(&shared_caps),
                cap_calls: cap_tx.clone(),
                gate: None,
                close_gate: None,
                cap_gate: None,
                _events: subscribe(&subs, events),
            }))
        }),
        starts: Arc::clone(starts),
    };
    let ends = NoteEnds {
        calls,
        cap_calls,
        caps,
        next_id,
        answering,
        subscribers,
    };
    (first, starter, ends)
}

/// The fake local midnight: the first is `wall0() + MIDNIGHT`; after it, the next day's.
fn next_midnight(after: SystemTime) -> SystemTime {
    let first = wall0() + MIDNIGHT;
    if after < first {
        first
    } else {
        first + Duration::from_hours(24)
    }
}

pub(super) fn start(mut o: Options) -> Harness {
    let (out_tx, out) = unbounded();
    let (server_tx, server) = unbounded();
    let (tray_tx, tray) = unbounded();
    let (settings_tx, settings) = unbounded();
    let (check_tx, check) = unbounded();
    let (enabled_tx, enabled) = unbounded();
    let (errors_tx, settings_errors) = bounded(0);
    let (ic_tx, icon_calls) = unbounded();
    let (l_tx, launches) = unbounded();
    let (w_tx, writes) = unbounded();
    let saved_hints = Arc::new(Mutex::new(Vec::new()));
    let t0 = Instant::now();
    let now = Arc::new(Mutex::new(t0));
    let wall = Arc::new(Mutex::new(wall0()));
    let note_starts = Arc::new(AtomicUsize::new(0));
    let tray_starts = Arc::new(AtomicUsize::new(0));
    let (notifier, note_starter, ends) = notifiers(&mut o, &note_starts);
    let (timer, timer_ends) = fake_timer();
    let icon = o.tray.then(|| FakeIcon(ic_tx.clone()));
    let tray_starter = FakeStarter {
        make: Box::new(move || Some(FakeIcon(ic_tx.clone()))),
        starts: Arc::clone(&tray_starts),
    };
    let service = TrayService::new(
        notifier,
        icon,
        FakeLauncher {
            launches: l_tx,
            park: o.park,
        },
        FakeWriter(w_tx),
        o.settings,
        o.hints,
        Box::new(FakeHintStore(Arc::clone(&saved_hints))),
    )
    .with_starters(note_starter, tray_starter)
    .with_exit_wait(o.exit_wait.unwrap_or(TEST_EXIT_WAIT))
    .with_settings_errors(o.settings_errors)
    .with_click_token(Box::new(o.click_token))
    .with_timer(timer);
    let service = match o.record {
        Some(record) => service.with_shown_record(record),
        None => service,
    };
    let (ended_tx, ended) = bounded(1);
    let (bus_tx, bus_closed) = bounded::<()>(0);
    let (service, bus_tx) = closing_bus(service, bus_tx, o.close_bus_on_enabled);
    let clock_now = Arc::clone(&now);
    let clock_wall = Arc::clone(&wall);
    thread::spawn(move || {
        let clock = move || *clock_now.lock().unwrap();
        let wall = move || *clock_wall.lock().unwrap();
        let why = service.run(
            out_tx,
            Inputs {
                server,
                tray,
                settings,
                enabled,
                check,
                bus_closed,
                settings_errors,
            },
            &clock,
            &wall,
            &|after| Some(next_midnight(after)),
        );
        let _ = ended_tx.send(why);
    });
    Harness {
        out,
        server: Some(server_tx),
        tray: tray_tx,
        settings: settings_tx,
        enabled: enabled_tx,
        settings_errors: errors_tx,
        note_starts,
        tray_starts,
        check: check_tx,
        note_calls: ends.calls,
        cap_calls: ends.cap_calls,
        caps: ends.caps,
        next_id: ends.next_id,
        answering: ends.answering,
        icon_calls,
        launches,
        writes,
        now,
        wall,
        ended,
        bus_closed: bus_tx,
        saved_hints,
        subscribers: ends.subscribers,
        timer: timer_ends,
    }
}

/// The service the harness runs.
type Service = TrayService<FakeNotifier, FakeIcon, FakeLauncher, FakeWriter>;

/// `service`, and `bus_tx`, the sender that keeps the bus open; when `close`, the service holds the sender instead
/// and drops it (closing the bus) when `select!` returns an enable change.
fn closing_bus(service: Service, bus_tx: Sender<()>, close: bool) -> (Service, Option<Sender<()>>) {
    if !close {
        return (service, Some(bus_tx));
    }
    let mut held = Some(bus_tx);
    let service = service.with_after_select(move |e| {
        if matches!(e, Event::Enabled(_)) {
            // Dropping the sender closes the bus.
            drop(held.take());
        }
    });
    (service, None)
}

impl Harness {
    /// The notification server's signal `e` as the bus delivers it: to every notification client still
    /// subscribed. Panics when no client takes it.
    pub(super) fn broadcast(&self, e: &NotificationEvent) {
        let live: Vec<_> = self
            .subscribers
            .lock()
            .unwrap()
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        let taken = live.iter().filter(|tx| tx.send(e.clone()).is_ok()).count();
        assert!(taken > 0, "no notification client took {e:?}");
    }

    /// The notification server is replaced by `to`: shows reach it from now on, and its takeover is reported.
    pub(super) fn replace_server(&self, to: &str) {
        self.reach(to);
        self.broadcast(&changed(Some(to)));
    }

    /// Shows reach the server `to` from now on (its takeover is not reported yet).
    pub(super) fn reach(&self, to: &str) {
        to.clone_into(&mut self.answering.lock().unwrap());
    }

    pub(super) fn send(&self, m: ServerMsg) {
        self.server.as_ref().unwrap().send(m).unwrap();
    }

    pub(super) fn view(&self, v: OverviewView) {
        self.send(ServerMsg::Overview(v));
    }

    /// A reload of the settings that left `errors`; returns once the loop has taken it.
    pub(super) fn reload(&self, errors: &[&str]) {
        self.reload_errors(
            errors
                .iter()
                .map(|e| SettingsError::of(None, e, e))
                .collect(),
        );
    }

    /// A reload of the settings that left `errors`; returns once the loop has taken it.
    pub(super) fn reload_errors(&self, errors: Vec<SettingsError>) {
        self.settings_errors.send(errors).unwrap();
    }

    pub(super) fn advance(&self, d: Duration) {
        *self.now.lock().unwrap() += d;
        *self.wall.lock().unwrap() += d;
    }

    /// The machine sleeps for `d`: the wall clock moves and the monotonic clock does not.
    pub(super) fn suspend(&self, d: Duration) {
        *self.wall.lock().unwrap() += d;
    }

    pub(super) fn next_out(&self) -> ClientMsg {
        self.out
            .recv_timeout(WAIT)
            .expect("a message to the server")
    }

    pub(super) fn next_note(&self) -> NoteCall {
        self.note_calls
            .recv_timeout(WAIT)
            .expect("a notification call")
    }

    pub(super) fn next_icon(&self) -> IconCall {
        self.icon_calls.recv_timeout(WAIT).expect("a tray call")
    }

    /// Skips tray calls until one that `ok` accepts.
    pub(super) fn icon_until(&self, ok: impl Fn(&IconCall) -> bool) -> IconCall {
        loop {
            let c = self.next_icon();
            if ok(&c) {
                return c;
            }
        }
    }

    /// Waits until the tray shows the model for `v`: the service has taken `v` and its menu.
    pub(super) fn taken(&self, v: &OverviewView, paused: bool) {
        let want = IconCall::Set(tray_model(v, &MenuState { paused }).0);
        self.icon_until(|c| *c == want);
    }

    pub(super) fn next_launch(&self) -> (Launch, Option<String>) {
        self.launches.recv_timeout(WAIT).expect("a launch")
    }

    pub(super) fn menu(
        &self,
        v: &OverviewView,
        paused: bool,
        action: &TrayAction,
        token: Option<&str>,
    ) {
        let id = menu_id(v, paused, action);
        self.tray
            .send(TrayEvent::Menu {
                id,
                token: token.map(str::to_owned),
            })
            .unwrap();
    }
}

/// The menu id of `action` in the menu for `v`.
pub(super) fn menu_id(v: &OverviewView, paused: bool, action: &TrayAction) -> u32 {
    tray_model(v, &MenuState { paused })
        .1
        .id_of(action)
        .expect("the action is in the menu")
}

/// `t1` idle (a first view, which only primes), then `t1` in `status`; returns once the service has taken the
/// second view (its menu is the tray's), so menu ids from it are valid.
pub(super) fn prime_then(h: &Harness, status: StatusView) -> OverviewView {
    h.view(one(vec![term(1, StatusView::Idle)]));
    let v = one(vec![term(1, status)]);
    h.view(v.clone());
    h.taken(&v, false);
    v
}

pub(super) fn notified(c: &NoteCall) -> &Notification {
    match c {
        NoteCall::Notify(n) => n,
        other @ NoteCall::Close(..) => panic!("expected a notification, got {other:?}"),
    }
}

/// The notification service's new owner `to` (`None`: none), as the client reports it.
pub(super) fn changed(to: Option<&str>) -> NotificationEvent {
    NotificationEvent::ServerChanged {
        owner: to.map(str::to_owned),
    }
}

pub(super) fn program_note(term: u64, body: &str) -> ServerMsg {
    let mut n = NotificationView::default();
    n.term = tid(term);
    n.body = witty_protocol::WireChars::cut(body);
    ServerMsg::TerminalNotification(n)
}
