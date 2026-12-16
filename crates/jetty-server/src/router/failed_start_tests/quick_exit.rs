//! A reopened entry whose launched command fails right after starting: its start failed, so the entry goes back.

use jetty_core::{SavedLayout, SessionRecord, TerminalId};
use jetty_protocol::{
    AttachTo, ClientMsg, LaunchCwd, LaunchPlace, LaunchSpec, ServerMsg, WirePath,
};

use super::restore::folders;
use super::{Disk, Saves, config_on, launching, record};
use crate::router::test_support::{LIVENESS, RouterHarness, config};

/// Window 1 reopens the one closed session, in `/w`, at `at(0)`, with its profile's `command` (none: a shell): the
/// harness, what it saves, the record before the reopen and the reopened terminal.
fn reopened(command: &[&str]) -> (RouterHarness, Saves, SessionRecord, TerminalId) {
    let original = record(5, "/w");
    let (cfg, saves) = config_on(Disk {
        sessions: vec![original.clone()],
        layout: SavedLayout::default(),
    });
    let mut h = RouterHarness::new(cfg);
    h.attach(1, AttachTo::Default);
    let before: Vec<TerminalId> = h.r.terminals.ids().collect();
    h.from(
        1,
        ClientMsg::ReopenClosed {
            session: original.id.into(),
            rerun: false,
            launch: Some(launching(command)),
        },
        RouterHarness::at(0),
    );
    assert!(h.r.model.recently_closed().is_empty(), "still listed");
    let t =
        h.r.terminals
            .ids()
            .find(|t| !before.contains(t))
            .expect("the reopened terminal");
    let _ = h.sent(1);
    (h, saves, original, t)
}

/// How many times window 1 was told, since it was last read, that a command failed right after starting.
fn quick_exit_notices(h: &mut RouterHarness) -> usize {
    h.sent(1)
        .iter()
        .filter(|m| {
            matches!(m, ServerMsg::Notice { text } if text.as_str().contains("right after starting"))
        })
        .count()
}

/// [`reopened`], its program then exiting with `code` at `at(ms)`. The record before the reopen, the list after the
/// exit, and how many notices window 1 was sent for the exit.
fn reopened_then_exited(
    command: &[&str],
    code: i32,
    ms: u64,
) -> (SessionRecord, Vec<SessionRecord>, usize) {
    let (mut h, _saves, original, t) = reopened(command);
    h.terminal(t).exit(Some(code));
    h.tick(RouterHarness::at(ms));
    let notices = quick_exit_notices(&mut h);
    (original, h.r.model.recently_closed().to_vec(), notices)
}

/// The quick-exit time, in milliseconds.
fn quick_exit() -> u64 {
    u64::try_from(config().intervals.quick_exit.as_millis()).expect("in range")
}

#[test]
fn a_reopened_program_that_fails_at_once_keeps_its_record() {
    let (original, closed, notices) = reopened_then_exited(&["deploy"], 127, 100);
    assert_eq!(notices, 1, "the quick-exit notice");
    assert_eq!(closed, [original]);
}

/// A program that ended well, one that failed only after the quick-exit time, and a shell whatever its exit: each
/// started, so its end is recorded as any exit is, under a new id and with no notice.
#[test]
fn a_reopened_program_that_started_is_recorded_as_any_exit() {
    for (what, command, code, ms) in [
        ("ended well", &["deploy"][..], 0, 100),
        ("failed later", &["deploy"], 127, quick_exit()),
        ("a shell", &[], 1, 100),
    ] {
        let (original, closed, notices) = reopened_then_exited(command, code, ms);
        assert_eq!(notices, 0, "{what}: a notice");
        let [new] = closed.as_slice() else {
            panic!("{what}: not one record: {closed:?}");
        };
        assert_ne!(new.id, original.id, "{what}: the old record came back");
        assert_eq!(new.closed_at_unix, RouterHarness::at(ms).unix, "{what}");
        assert_eq!(new.last_command, None, "{what}");
    }
}

/// The layouts are saved in the turn of the exit, though the clock never passes the save delay: a crash right after
/// must not bring back both the entry and its tab.
#[test]
fn the_layouts_saved_with_the_record_put_back_do_not_name_its_tab() {
    let (mut h, saves, _original, t) = reopened(&["deploy"]);
    let tab = Some("/w".to_owned());
    while !folders(
        &saves
            .layouts
            .recv_timeout(LIVENESS)
            .expect("a save with the reopened tab"),
    )
    .contains(&tab)
    {}

    h.terminal(t).exit(Some(127));
    h.tick(RouterHarness::at(100));
    h.r.persist.finish();

    let last = saves
        .layouts
        .try_iter()
        .last()
        .expect("no save in the turn");
    assert!(!folders(&last).contains(&tab), "{last:?}");
}

/// A profile's command that is no reopened session fails at once: nothing goes back, so the layouts are not saved
/// early. An early save at logout, when shells have just ended on their own, would overwrite the good layouts without
/// them.
#[test]
fn a_new_command_that_fails_at_once_does_not_save_the_layouts_in_that_turn() {
    let (on_disk, saves) = config_on(Disk {
        sessions: Vec::new(),
        layout: SavedLayout::default(),
    });
    let mut h = RouterHarness::new(on_disk);
    h.attach(1, AttachTo::Default);
    let before: Vec<TerminalId> = h.r.terminals.ids().collect();
    h.from(
        1,
        ClientMsg::Launch {
            spec: LaunchSpec {
                cwd: LaunchCwd::Path(WirePath::new("/w".to_owned()).expect("within the cap")),
                ..launching(&["deploy"])
            },
            place: LaunchPlace::NewTab,
        },
        RouterHarness::at(0),
    );
    let t =
        h.r.terminals
            .ids()
            .find(|t| !before.contains(t))
            .expect("the new terminal");
    let tab = Some("/w".to_owned());
    while !folders(
        &saves
            .layouts
            .recv_timeout(LIVENESS)
            .expect("a save with the new tab"),
    )
    .contains(&tab)
    {}

    h.terminal(t).exit(Some(127));
    h.tick(RouterHarness::at(100));
    h.r.persist.finish();

    let early: Vec<_> = saves.layouts.try_iter().collect();
    assert!(early.is_empty(), "saved in the turn: {early:?}");
}

/// An exit held during an upgrade is judged by when it came, though the upgrade aborts past the quick-exit time.
#[test]
fn a_quick_exit_held_during_an_upgrade_that_aborts_keeps_the_record() {
    let (mut h, _saves, original, t) = reopened(&["deploy"]);
    h.r.takeover.set_paused();
    h.terminal(t).exit(Some(127));
    h.tick(RouterHarness::at(100));
    assert!(h.r.model.recently_closed().is_empty(), "not held");
    h.tick(RouterHarness::at(quick_exit() + 1000));

    h.r.abort_takeover("a test");

    assert_eq!(quick_exit_notices(&mut h), 1, "the quick-exit notice");
    assert_eq!(h.r.model.recently_closed(), [original]);
}
