use super::*;
use crossbeam_channel::{Receiver, unbounded};
use std::sync::Mutex;

/// The window the tests give the launch budget.
const WINDOW: Duration = Duration::from_secs(600);

/// Counts launches, records each one's address and token and keeps its exit reporter; refuses to launch
/// while `fail` is set.
#[derive(Default)]
struct Fake {
    launched: Mutex<usize>,
    buses: Mutex<Vec<Option<String>>>,
    tokens: Mutex<Vec<WireToken>>,
    exits: Mutex<Vec<HelperExit>>,
    fail: Mutex<bool>,
}

impl HelperLauncher for Fake {
    fn launch(
        &self,
        exit: HelperExit,
        session_bus: Option<&str>,
        token: &WireToken,
    ) -> io::Result<()> {
        if *self.fail.lock().unwrap() {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        *self.launched.lock().unwrap() += 1;
        self.buses
            .lock()
            .unwrap()
            .push(session_bus.map(str::to_owned));
        self.tokens.lock().unwrap().push(token.clone());
        self.exits.lock().unwrap().push(exit);
        Ok(())
    }
}

impl Fake {
    fn launches(&self) -> usize {
        *self.launched.lock().unwrap()
    }
    /// The address each launch was given, in order.
    fn buses(&self) -> Vec<Option<String>> {
        self.buses.lock().unwrap().clone()
    }
    fn fail(&self, on: bool) {
        *self.fail.lock().unwrap() = on;
    }
    /// The token the latest launch was given.
    fn token(&self) -> WireToken {
        self.tokens
            .lock()
            .unwrap()
            .last()
            .cloned()
            .expect("a launch")
    }
}

#[test]
fn the_helper_fake_meets_the_launcher_contract() {
    let fake = Fake::default();
    conformance::fake_launches(&fake, || {
        (
            fake.exits.lock().unwrap().pop().expect("exit reporter"),
            fake.buses().pop().expect("session bus"),
            fake.token(),
        )
    });
    fake.fail(true);
    conformance::missing_program(&fake);
    assert_eq!(fake.launches(), 2);
}

/// The server's own helper's connection, of the latest launch.
fn own(h: &Helper) -> TrayKind {
    TrayKind::Own { launch: h.launches }
}

fn helper() -> (Helper, Arc<Fake>, Receiver<RouterMsg>) {
    helper_seeded(false)
}

/// A helper whose file wanted it at start as `wanted`.
fn helper_seeded(wanted: bool) -> (Helper, Arc<Fake>, Receiver<RouterMsg>) {
    let fake = Arc::new(Fake::default());
    let (tx, rx) = unbounded();
    (
        Helper::new(Some(fake.clone()), tx, wanted, WINDOW),
        fake,
        rx,
    )
}

/// Ends the latest launch as `end`, delivered the way the router hears it.
fn end_latest(h: &mut Helper, fake: &Fake, rx: &Receiver<RouterMsg>, end: HelperEnd, now: Instant) {
    let exit = fake.exits.lock().unwrap().pop().expect("a launch");
    exit.ended(end);
    let Ok(RouterMsg::HelperEnded(launch, end)) = rx.try_recv() else {
        panic!("no HelperEnded");
    };
    h.ended(launch, end, now);
}

/// A window with a workspace attaching with `bus`, as the router reports it.
fn attach(h: &mut Helper, bus: Option<&str>, now: Instant) {
    h.session_bus_seen(now, bus);
    h.window_attached(now);
}

fn failed() -> HelperEnd {
    HelperEnd::Failed {
        how: "signal: 9 (SIGKILL)".into(),
    }
}

#[test]
fn a_goodbye_with_nothing_running_owes_no_restart() {
    let (mut h, fake, rx) = helper_seeded(true);
    let t0 = Instant::now();
    attach(&mut h, Some("unix:path=/a"), t0);
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    h.session_bus_seen(t0, Some("unix:path=/b"));
    h.said_goodbye(own(&h));
    assert_eq!(fake.launches(), 1, "nothing is started by the goodbye");
    h.window_attached(t0);
    assert_eq!(fake.launches(), 2, "the goodbye was not kept");
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 2, "no restart was owed");
}

#[test]
fn a_bus_named_while_the_leaving_helper_runs_restarts_it_once() {
    let (mut h, fake, rx) = helper_seeded(true);
    let t0 = Instant::now();
    attach(&mut h, Some("unix:path=/a"), t0);
    h.said_goodbye(own(&h));
    h.session_bus_seen(t0, Some("unix:path=/b"));
    assert_eq!(fake.launches(), 1, "the leaving helper still runs");
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 2, "started again when it ended");
    assert_eq!(fake.buses()[1], Some("unix:path=/b".to_owned()));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 2, "once");
}

#[test]
fn turning_the_file_on_with_a_window_open_restarts_a_running_helper_when_it_ends() {
    let (mut h, fake, rx) = helper_seeded(false);
    let t0 = Instant::now();
    attach(&mut h, Some("unix:path=/a"), t0);
    h.file_wants_changed(true, true, t0);
    assert_eq!(fake.launches(), 1, "the running helper is left alone");
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 2, "started again when it ended");
}

#[test]
fn the_first_launch_gets_the_windows_address() {
    let (mut h, fake, _rx) = helper();
    attach(&mut h, Some("unix:path=/a"), Instant::now());
    assert_eq!(fake.buses(), [Some("unix:path=/a".to_owned())]);
}

#[test]
fn a_launch_without_any_address_gets_none() {
    let (mut h, fake, _rx) = helper();
    attach(&mut h, None, Instant::now());
    assert_eq!(fake.buses(), [None]);
}

#[test]
fn the_latest_address_is_used_at_the_next_launch_and_none_keeps_it() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    attach(&mut h, Some("unix:path=/a"), t0);
    attach(&mut h, Some("unix:path=/b"), t0);
    end_latest(&mut h, &fake, &rx, failed(), t0);
    attach(&mut h, None, t0);
    end_latest(&mut h, &fake, &rx, failed(), t0 + Duration::from_secs(1));
    assert_eq!(
        fake.buses(),
        [
            Some("unix:path=/a".to_owned()),
            Some("unix:path=/b".to_owned()),
            Some("unix:path=/b".to_owned())
        ],
        "a later window's address replaces the first; a window without one leaves it"
    );
}

#[test]
fn a_running_helper_is_not_started_again_for_a_new_address() {
    let (mut h, fake, _rx) = helper();
    let t0 = Instant::now();
    attach(&mut h, Some("unix:path=/a"), t0);
    attach(&mut h, Some("unix:path=/b"), t0);
    assert_eq!(fake.launches(), 1);
}

/// A helper started with `/a` that said goodbye and ended.
fn goodbye_with_a() -> (Helper, Arc<Fake>, Receiver<RouterMsg>, Instant) {
    let (mut h, fake, rx) = helper_seeded(true);
    let t0 = Instant::now();
    attach(&mut h, Some("unix:path=/a"), t0);
    h.said_goodbye(own(&h));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    (h, fake, rx, t0)
}

#[test]
fn a_window_with_a_different_address_revives_a_helper_that_said_goodbye() {
    let (mut h, fake, _rx, t0) = goodbye_with_a();
    attach(&mut h, Some("unix:path=/b"), t0 + Duration::from_secs(1));
    assert_eq!(
        fake.buses(),
        [
            Some("unix:path=/a".to_owned()),
            Some("unix:path=/b".to_owned())
        ]
    );
}

#[test]
fn a_window_with_the_same_address_revives_it_too() {
    // On systemd the bus path is the same in every login, so the address cannot decide.
    let (mut h, fake, _rx, t0) = goodbye_with_a();
    attach(&mut h, Some("unix:path=/a"), t0 + Duration::from_secs(1));
    assert_eq!(
        fake.buses(),
        [
            Some("unix:path=/a".to_owned()),
            Some("unix:path=/a".to_owned())
        ]
    );
}

#[test]
fn a_window_with_no_address_does_not_revive_it() {
    let (mut h, fake, _rx, t0) = goodbye_with_a();
    attach(&mut h, None, t0 + Duration::from_secs(1));
    assert_eq!(fake.launches(), 1);
}

#[test]
fn a_window_that_names_a_bus_while_a_launch_runs_revives_it_when_it_says_goodbye() {
    let (mut h, fake, rx) = helper_seeded(true);
    let t0 = Instant::now();
    attach(&mut h, Some("unix:path=/a"), t0);
    attach(&mut h, Some("unix:path=/b"), t0);
    h.said_goodbye(own(&h));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 2, "started again when it ended");
}

#[test]
fn a_goodbye_with_no_window_naming_a_bus_since_the_launch_stays() {
    let (mut h, fake, rx) = helper_seeded(true);
    let t0 = Instant::now();
    attach(&mut h, Some("unix:path=/a"), t0);
    attach(&mut h, None, t0);
    h.said_goodbye(own(&h));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 1);
}

#[test]
fn a_window_naming_a_bus_before_the_launch_does_not_count_for_its_goodbye() {
    let (mut h, fake, rx) = helper_seeded(true);
    let t0 = Instant::now();
    h.session_bus_seen(t0, Some("unix:path=/a"));
    h.window_attached(t0);
    h.said_goodbye(own(&h));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 1);
}

#[test]
fn a_window_naming_a_bus_during_a_launch_does_not_revive_when_the_file_does_not_want_one() {
    let (mut h, fake, rx) = helper_seeded(false);
    let t0 = Instant::now();
    attach(&mut h, Some("unix:path=/a"), t0);
    attach(&mut h, Some("unix:path=/b"), t0);
    h.said_goodbye(own(&h));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 1);
}

#[test]
fn a_different_address_does_not_revive_it_when_the_file_does_not_want_a_helper() {
    let (mut h, fake, rx) = helper_seeded(false);
    let t0 = Instant::now();
    attach(&mut h, Some("unix:path=/a"), t0);
    h.said_goodbye(own(&h));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    attach(&mut h, Some("unix:path=/b"), t0 + Duration::from_secs(1));
    assert_eq!(fake.launches(), 1);
}

#[test]
fn a_different_address_while_the_goodbye_process_still_runs_launches_when_it_ends() {
    let (mut h, fake, rx) = helper_seeded(true);
    let t0 = Instant::now();
    attach(&mut h, Some("unix:path=/a"), t0);
    h.said_goodbye(own(&h));
    attach(&mut h, Some("unix:path=/b"), t0);
    assert_eq!(fake.launches(), 1, "the old process still runs");
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(
        fake.buses(),
        [
            Some("unix:path=/a".to_owned()),
            Some("unix:path=/b".to_owned())
        ]
    );
}

#[test]
fn a_revival_still_obeys_the_respawn_budget() {
    let (mut h, fake, rx) = helper_seeded(true);
    let t0 = Instant::now();
    for (i, bus) in ["a", "b", "c", "d"].into_iter().enumerate() {
        let t = t0 + Duration::from_secs(i as u64);
        attach(&mut h, Some(bus), t);
        h.said_goodbye(own(&h));
        if fake.launches() == i + 1 {
            end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t);
        }
    }
    assert_eq!(fake.launches(), HELPER_RESPAWNS, "the fourth is refused");
}

#[test]
fn a_goodbye_from_a_launch_without_an_address_is_revived_by_any_address() {
    let (mut h, fake, rx) = helper_seeded(true);
    let t0 = Instant::now();
    attach(&mut h, None, t0);
    h.said_goodbye(own(&h));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    attach(&mut h, Some("unix:path=/a"), t0);
    assert_eq!(fake.buses(), [None, Some("unix:path=/a".to_owned())]);
}

#[test]
fn nothing_launches_before_a_window_attaches() {
    let (mut h, fake, _rx) = helper();
    h.ended(1, failed(), Instant::now());
    assert_eq!(fake.launches(), 0);
    h.window_attached(Instant::now());
    assert_eq!(fake.launches(), 1, "the first window starts it");
}

#[test]
fn a_running_helper_is_not_started_again_by_windows() {
    let (mut h, fake, _rx) = helper();
    let t0 = Instant::now();
    h.window_attached(t0);
    h.window_attached(t0 + Duration::from_secs(1));
    assert_eq!(fake.launches(), 1);
}

#[test]
fn a_failed_end_is_restarted_at_once_within_the_budget() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    h.window_attached(t0);
    for s in 1..=3 {
        end_latest(&mut h, &fake, &rx, failed(), t0 + Duration::from_secs(s));
    }
    assert_eq!(fake.launches(), 3, "the budget is three per window");
}

#[test]
fn a_clean_exit_waits_for_the_next_window() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    h.window_attached(t0);
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 1, "not at once");
    h.window_attached(t0 + Duration::from_secs(1));
    assert_eq!(fake.launches(), 2, "the next window starts it");
}

#[test]
fn a_failed_launch_is_retried_by_the_next_window() {
    let (mut h, fake, _rx) = helper();
    let t0 = Instant::now();
    fake.fail(true);
    h.window_attached(t0);
    fake.fail(false);
    assert_eq!(fake.launches(), 0);
    h.window_attached(t0 + Duration::from_secs(1));
    assert_eq!(fake.launches(), 1, "retried");
}

#[test]
fn after_goodbye_nothing_starts_it() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    h.window_attached(t0);
    h.said_goodbye(own(&h));
    end_latest(&mut h, &fake, &rx, failed(), t0);
    h.window_attached(t0 + Duration::from_secs(1));
    assert_eq!(fake.launches(), 1);
}

#[test]
fn a_stale_launchs_end_is_ignored() {
    let (mut h, fake, _rx) = helper();
    let t0 = Instant::now();
    h.window_attached(t0);
    h.ended(99, failed(), t0);
    h.window_attached(t0);
    assert_eq!(fake.launches(), 1, "launch 1 still counts as running");
}

#[test]
fn file_wants_restarts_a_helper_that_said_goodbye_once() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    h.window_attached(t0);
    h.said_goodbye(own(&h));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    h.file_wants_changed(false, true, t0);
    assert_eq!(fake.launches(), 1, "off launches nothing");
    h.file_wants_changed(true, true, t0);
    assert_eq!(fake.launches(), 2, "back on after the goodbye");
    h.file_wants_changed(true, true, t0);
    assert_eq!(fake.launches(), 2, "once per change");
}

#[test]
fn a_helper_the_server_dropped_is_started_again() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    h.window_attached(t0);
    h.connection_dropped(own(&h));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 2, "started again when it ended");
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 2, "a plain clean exit still waits");
}

#[test]
fn a_dropped_helper_that_said_goodbye_is_not_started() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    h.window_attached(t0);
    h.said_goodbye(own(&h));
    h.connection_dropped(own(&h));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 1);
}

#[test]
fn a_helper_dropped_again_and_again_is_stopped_by_the_budget() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    h.window_attached(t0);
    for s in 1..=HELPER_RESPAWNS as u64 {
        h.connection_dropped(own(&h));
        end_latest(
            &mut h,
            &fake,
            &rx,
            HelperEnd::Exited,
            t0 + Duration::from_secs(s),
        );
    }
    assert_eq!(
        fake.launches(),
        HELPER_RESPAWNS,
        "the fourth launch is refused"
    );
}

#[test]
fn a_dropped_helper_that_then_failed_is_started_once() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    h.window_attached(t0);
    h.connection_dropped(own(&h));
    end_latest(&mut h, &fake, &rx, failed(), t0);
    assert_eq!(fake.launches(), 2);
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 2, "no second launch from the stale drop");
}

#[test]
fn a_reload_that_leaves_it_on_is_not_a_change() {
    let (mut h, fake, rx) = helper_seeded(true);
    let t0 = Instant::now();
    h.window_attached(t0);
    h.said_goodbye(own(&h));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    h.file_wants_changed(true, true, t0);
    h.file_wants_changed(true, true, t0);
    assert_eq!(fake.launches(), 1, "on at start and still on");
    h.file_wants_changed(false, true, t0);
    h.file_wants_changed(true, true, t0);
    assert_eq!(fake.launches(), 2, "off, then on again");
}

#[test]
fn file_wants_with_no_window_open_leaves_the_launch_to_the_next_window() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    h.window_attached(t0);
    h.said_goodbye(own(&h));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    h.file_wants_changed(true, false, t0);
    assert_eq!(fake.launches(), 1, "no window is open");
    h.window_attached(t0);
    assert_eq!(fake.launches(), 2, "the goodbye was forgotten");
}

#[test]
fn file_wants_before_the_goodbye_process_ends_launches_when_it_does() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    h.window_attached(t0);
    h.said_goodbye(own(&h));
    h.file_wants_changed(true, true, t0);
    assert_eq!(fake.launches(), 1, "the old process still runs");
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 2, "started when it ended");
}

#[test]
fn file_wants_without_a_launcher_launches_nothing() {
    let (tx, _rx) = unbounded();
    let mut h = Helper::new(None, tx, false, WINDOW);
    h.window_attached(Instant::now());
    h.said_goodbye(own(&h));
    h.file_wants_changed(true, true, Instant::now());
}

#[test]
fn a_window_attaching_while_a_tray_is_attached_launches_nothing() {
    let (mut h, fake, _rx) = helper();
    h.tray_attached(None);
    attach(&mut h, Some("unix:path=/a"), Instant::now());
    assert_eq!(fake.launches(), 0, "the attached tray serves");
}

#[test]
fn once_the_tray_detaches_the_next_window_launches() {
    let (mut h, fake, _rx) = helper();
    let t0 = Instant::now();
    let kind = h.tray_attached(None);
    attach(&mut h, None, t0);
    h.tray_detached(kind);
    assert_eq!(fake.launches(), 0, "the detach launches nothing itself");
    attach(&mut h, None, t0);
    assert_eq!(fake.launches(), 1, "the next window launches");
}

#[test]
fn a_tray_with_the_latest_launchs_token_is_the_own_helper_and_any_other_is_hand_started() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    attach(&mut h, None, t0);
    let stale = fake.token();
    end_latest(&mut h, &fake, &rx, failed(), t0);
    assert_eq!(fake.launches(), 2, "started again at once");
    let wrong = WireToken::try_new("0123456789abcdef0123456789abcdef").expect("a valid token");
    assert_eq!(
        h.tray_attached(Some(&fake.token())),
        TrayKind::Own { launch: 2 }
    );
    assert_eq!(
        h.tray_attached(Some(&stale)),
        TrayKind::HandStarted,
        "a stale token"
    );
    assert_eq!(
        h.tray_attached(Some(&wrong)),
        TrayKind::HandStarted,
        "a wrong token"
    );
    assert_eq!(h.tray_attached(None), TrayKind::HandStarted, "no token");
}

#[test]
fn a_tray_with_a_stale_token_counts_as_hand_started() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    attach(&mut h, None, t0);
    let stale = fake.token();
    end_latest(&mut h, &fake, &rx, failed(), t0);
    h.tray_attached(Some(&stale));
    end_latest(&mut h, &fake, &rx, failed(), t0);
    assert_eq!(fake.launches(), 2, "the stale-token tray serves");
}

#[test]
fn the_own_helpers_goodbye_is_kept() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    attach(&mut h, None, t0);
    let kind = h.tray_attached(Some(&fake.token()));
    h.said_goodbye(kind);
    h.tray_detached(kind);
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    attach(&mut h, None, t0);
    assert_eq!(fake.launches(), 1, "said goodbye");
}

#[test]
fn a_goodbye_heard_after_its_process_ended_is_kept() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    attach(&mut h, None, t0);
    let kind = h.tray_attached(Some(&fake.token()));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    h.said_goodbye(kind);
    h.tray_detached(kind);
    attach(&mut h, None, t0);
    assert_eq!(fake.launches(), 1, "said goodbye");
}

#[test]
fn a_hand_started_trays_goodbye_does_not_stop_the_own_helper_starting_again() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    attach(&mut h, None, t0);
    let kind = h.tray_attached(None);
    h.said_goodbye(kind);
    h.tray_detached(kind);
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    attach(&mut h, None, t0);
    assert_eq!(fake.launches(), 2, "the next window starts the own helper");
}

#[test]
fn a_stale_launchs_goodbye_changes_nothing() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    attach(&mut h, None, t0);
    let kind = h.tray_attached(Some(&fake.token()));
    end_latest(&mut h, &fake, &rx, failed(), t0);
    h.said_goodbye(kind);
    h.tray_detached(kind);
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    attach(&mut h, None, t0);
    assert_eq!(fake.launches(), 3, "launch 2 did not say goodbye");
}

#[test]
fn a_hand_started_trays_overflow_owes_no_restart_of_the_own_helper() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    attach(&mut h, None, t0);
    let kind = h.tray_attached(None);
    h.connection_dropped(kind);
    h.tray_detached(kind);
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 1, "a clean exit waits for the next window");
}

#[test]
fn a_stale_launchs_overflow_owes_no_restart() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    attach(&mut h, None, t0);
    let kind = h.tray_attached(Some(&fake.token()));
    end_latest(&mut h, &fake, &rx, failed(), t0);
    h.connection_dropped(kind);
    h.tray_detached(kind);
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 2, "a clean exit waits for the next window");
    attach(&mut h, None, t0);
    assert_eq!(fake.launches(), 3, "the next window starts it");
}

#[test]
fn the_own_helpers_overflow_restarts_it_when_it_ends() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    attach(&mut h, None, t0);
    let kind = h.tray_attached(Some(&fake.token()));
    h.connection_dropped(kind);
    h.tray_detached(kind);
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    assert_eq!(fake.launches(), 2, "started again when it ended");
}

#[test]
fn the_own_helpers_failed_end_launches_at_once_while_its_connection_is_attached() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    attach(&mut h, None, t0);
    let kind = h.tray_attached(Some(&fake.token()));
    end_latest(&mut h, &fake, &rx, failed(), t0);
    assert_eq!(fake.launches(), 2, "its own connection does not block");
    h.tray_detached(kind);
    assert_eq!(
        fake.launches(),
        2,
        "its connection leaving launches nothing"
    );
}

#[test]
fn a_clean_end_heard_before_its_connection_leaves_owes_nothing() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    attach(&mut h, None, t0);
    let kind = h.tray_attached(Some(&fake.token()));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    h.tray_detached(kind);
    assert_eq!(fake.launches(), 1, "a tray leaving launches nothing itself");
}

#[test]
fn the_own_helper_failing_after_its_connection_left_while_a_hand_started_tray_is_attached_launches_nothing()
 {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    attach(&mut h, None, t0);
    let own = h.tray_attached(Some(&fake.token()));
    h.tray_detached(own);
    let hand = h.tray_attached(None);
    end_latest(&mut h, &fake, &rx, failed(), t0);
    assert_eq!(fake.launches(), 1, "the hand-started tray serves");
    h.tray_detached(hand);
    assert_eq!(
        fake.launches(),
        1,
        "the hand-started tray leaving launches nothing"
    );
    attach(&mut h, None, t0);
    assert_eq!(fake.launches(), 2, "the next window launches");
}

#[test]
fn the_own_helper_failing_while_a_hand_started_tray_is_attached_launches_nothing() {
    let (mut h, fake, rx) = helper();
    let t0 = Instant::now();
    attach(&mut h, None, t0);
    let own = h.tray_attached(Some(&fake.token()));
    let hand = h.tray_attached(None);
    end_latest(&mut h, &fake, &rx, failed(), t0);
    assert_eq!(fake.launches(), 1, "the hand-started tray serves");
    h.tray_detached(own);
    assert_eq!(
        fake.launches(),
        1,
        "its own connection leaving launches nothing"
    );
    h.tray_detached(hand);
    assert_eq!(
        fake.launches(),
        1,
        "the hand-started tray leaving launches nothing"
    );
    attach(&mut h, None, t0);
    assert_eq!(fake.launches(), 2, "the next window launches");
}

#[test]
fn the_file_turning_on_while_a_tray_is_attached_launches_nothing() {
    let (mut h, fake, rx) = helper_seeded(false);
    let t0 = Instant::now();
    attach(&mut h, None, t0);
    h.said_goodbye(own(&h));
    end_latest(&mut h, &fake, &rx, HelperEnd::Exited, t0);
    h.tray_attached(None);
    h.file_wants_changed(true, true, t0);
    assert_eq!(fake.launches(), 1, "the attached tray serves");
}

#[test]
fn no_launcher_launches_nothing() {
    let (tx, _rx) = unbounded();
    let mut h = Helper::new(None, tx, false, WINDOW);
    h.window_attached(Instant::now());
    h.ended(1, failed(), Instant::now());
}

#[cfg(unix)]
#[test]
fn exit_statuses_map_to_ends() {
    use std::os::unix::process::ExitStatusExt;
    assert_eq!(
        HelperEnd::from(Ok(ExitStatus::from_raw(0))),
        HelperEnd::Exited
    );
    for raw in [1 << 8, 101 << 8, 9] {
        assert!(
            matches!(
                HelperEnd::from(Ok(ExitStatus::from_raw(raw))),
                HelperEnd::Failed { .. }
            ),
            "raw status {raw}"
        );
    }
    assert!(matches!(
        HelperEnd::from(Err(io::Error::other("x"))),
        HelperEnd::Failed { .. }
    ));
}

#[test]
fn respawn_budget_allows_three_per_window() {
    let mut b = RespawnBudget::new(WINDOW);
    let t0 = Instant::now();
    assert!(b.try_take(t0));
    assert!(b.try_take(t0 + Duration::from_secs(10)));
    assert!(b.try_take(t0 + Duration::from_secs(20)));
    assert!(
        !b.try_take(t0 + Duration::from_secs(30)),
        "a fourth within the window"
    );
    assert!(!b.try_take(t0 + Duration::from_secs(599)));
    // The first launch has left the window.
    assert!(b.try_take(t0 + Duration::from_secs(600)));
    assert!(!b.try_take(t0 + Duration::from_secs(601)));
}
