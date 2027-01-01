use super::*;
use crate::command::{CommandRun, FinishedCommand};

fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

fn engine() -> StatusEngine {
    StatusEngine::new(StatusThresholds::default())
}

#[test]
fn set_thresholds_applies_to_a_running_command() {
    let run = |new: Option<StatusThresholds>| {
        let mut e = engine();
        e.apply(started(), secs(0));
        e.apply(StatusInput::ForegroundShell(false), secs(0));
        if let Some(t) = new {
            e.set_thresholds(t);
        }
        let changed = e.tick(secs(2));
        (changed, e.status())
    };
    assert_eq!(run(None), (false, Status::Idle));
    let short = StatusThresholds {
        long_running: secs(1),
        ..StatusThresholds::default()
    };
    assert_eq!(run(Some(short)), (true, Status::Working));
}

#[test]
fn a_command_runs_from_its_start_mark_to_its_end_mark_or_the_next_prompt() {
    let mut e = engine();
    assert!(!e.command_running());
    e.apply(started(), secs(0));
    assert!(e.command_running());
    e.apply(StatusInput::ForegroundShell(true), secs(1));
    assert!(e.command_running(), "the shell in front ends no command");
    e.apply(finished(Some(0)), secs(2));
    assert!(!e.command_running());
    e.apply(started(), secs(3));
    e.apply(StatusInput::Command(CommandEvent::Prompt), secs(4));
    assert!(!e.command_running());
}

fn report(state: ReportState, id: Option<&str>) -> StatusReport {
    StatusReport {
        progress: None,
        state,
        id: id.map(str::to_owned),
        app: None,
        title: None,
        msg: None,
    }
}

fn rep(e: &mut StatusEngine, state: ReportState, id: Option<&str>) {
    e.apply(StatusInput::Report(report(state, id)), secs(0));
}

fn started() -> StatusInput {
    StatusInput::Command(CommandEvent::Started(CommandRun {
        text: None,
        trusted: false,
    }))
}

fn finished(exit: Option<i32>) -> StatusInput {
    StatusInput::Command(CommandEvent::Finished(FinishedCommand {
        text: None,
        trusted: false,
        exit,
    }))
}

fn prompt() -> StatusInput {
    StatusInput::Command(CommandEvent::Prompt)
}

#[test]
fn loudest_follows_declared_order() {
    use Status::*;
    assert_eq!(loudest([Working, Done, NewOutput]), Done);
    assert_eq!(loudest([]), Idle);
    assert!(NeedsYou > Failed);
    assert!(Failed > Done);
    assert!(Done > GoneQuiet);
    assert!(GoneQuiet > Working);
    assert!(Working > NewOutput);
    assert!(NewOutput > Idle);
}

#[test]
fn report_states_map() {
    let cases = [
        (ReportState::Blocked, Status::NeedsYou),
        (ReportState::Error, Status::Failed),
        (ReportState::Done, Status::Done),
        (ReportState::Working, Status::Working),
        (ReportState::Idle, Status::Idle),
    ];
    for (state, want) in cases {
        let mut e = engine();
        rep(&mut e, state, None);
        assert_eq!(e.status(), want, "{state:?}");
    }
    let mut e = engine();
    let mut r = report(ReportState::Working, None);
    r.msg = Some("compiling".into());
    assert!(e.apply(StatusInput::Report(r), secs(0)));
    assert_eq!(e.message(), Some("compiling"));
}

#[test]
fn records_combine_loudest_and_clear_subtrees() {
    let mut e = engine();
    rep(&mut e, ReportState::Idle, None);
    rep(&mut e, ReportState::Blocked, Some("build/test"));
    assert_eq!(e.status(), Status::NeedsYou);
    rep(&mut e, ReportState::Working, Some("build"));
    rep(&mut e, ReportState::Clear, Some("build"));
    assert_eq!(e.status(), Status::Idle);
    rep(&mut e, ReportState::Blocked, Some("a"));
    rep(&mut e, ReportState::Working, Some("b/c"));
    rep(&mut e, ReportState::Clear, None);
    assert_eq!(e.status(), Status::Idle);
    assert!(e.records.is_empty());
}

#[test]
fn clear_by_prefix_keeps_siblings_with_a_shared_prefix() {
    let mut e = engine();
    rep(&mut e, ReportState::Blocked, Some("build2"));
    rep(&mut e, ReportState::Working, Some("build/x"));
    rep(&mut e, ReportState::Clear, Some("build"));
    assert_eq!(e.status(), Status::NeedsYou);
}

#[test]
fn what_a_program_says_of_itself_ignores_how_long_it_runs() {
    let mut e = engine();
    e.apply(started(), secs(0));
    e.apply(StatusInput::ForegroundShell(false), secs(0));
    e.tick(secs(10));
    assert_eq!((e.status(), e.reported()), (Status::Working, None));
    rep(&mut e, ReportState::Done, None);
    assert_eq!(e.reported(), Some(Status::Done));
    e.apply(StatusInput::Seen, secs(11));
    assert_eq!(e.status(), Status::Working);
    assert_eq!(e.reported(), Some(Status::Idle));
    rep(&mut e, ReportState::Working, Some("step"));
    assert_eq!(e.reported(), Some(Status::Working));
    // A result that is left after its program says nothing of the next one.
    rep(&mut e, ReportState::Done, None);
    e.apply(StatusInput::ForegroundShell(true), secs(12));
    assert_eq!((e.status(), e.reported()), (Status::Done, None));
}

#[test]
fn report_replaces_whole_record() {
    let mut e = engine();
    let mut r = report(ReportState::Working, Some("x"));
    r.msg = Some("one".into());
    e.apply(StatusInput::Report(r), secs(0));
    assert_eq!(e.message(), Some("one"));
    assert!(e.apply(
        StatusInput::Report(report(ReportState::Working, Some("x"))),
        secs(1)
    ));
    assert_eq!(e.message(), None);
}

#[test]
fn app_and_title_come_from_root_or_nearest() {
    let mut e = engine();
    let mut r = report(ReportState::Working, Some("a/b/c"));
    r.app = Some("deep".into());
    e.apply(StatusInput::Report(r), secs(0));
    let mut r = report(ReportState::Working, Some("a"));
    r.app = Some("near".into());
    r.title = Some("child title".into());
    e.apply(StatusInput::Report(r), secs(0));
    assert_eq!(e.app(), Some("near"));
    assert_eq!(e.title(), None);
    let mut r = report(ReportState::Idle, None);
    r.app = Some("root".into());
    r.title = Some("T".into());
    e.apply(StatusInput::Report(r), secs(0));
    assert_eq!(e.app(), Some("root"));
    assert_eq!(e.title(), Some("T"));
}

fn full_report(state: ReportState, id: Option<&str>, title: &str, app: &str) -> StatusInput {
    let mut r = report(state, id);
    r.title = Some(title.into());
    r.app = Some(app.into());
    StatusInput::Report(r)
}

#[test]
fn a_record_that_outlives_its_program_frees_the_title_and_the_bell() {
    let mut e = engine();
    e.apply(StatusInput::ForegroundShell(false), secs(0));
    e.apply(full_report(ReportState::Done, None, "X", "agent"), secs(1));
    e.apply(StatusInput::ForegroundShell(true), secs(2));
    e.apply(StatusInput::Seen, secs(3));
    e.apply(StatusInput::ForegroundShell(false), secs(4));
    assert!(e.apply(StatusInput::Bell, secs(5)));
    assert_eq!(e.status(), Status::NeedsYou);
    assert_eq!(e.title(), None);
    assert_eq!(e.app(), None);
}

#[test]
fn a_later_program_is_not_silenced_by_an_unseen_result() {
    for via_prompt in [false, true] {
        let mut e = engine();
        e.apply(StatusInput::ForegroundShell(false), secs(0));
        e.apply(full_report(ReportState::Done, None, "X", "agent"), secs(1));
        e.apply(
            if via_prompt {
                prompt()
            } else {
                StatusInput::ForegroundShell(true)
            },
            secs(2),
        );
        assert_eq!(e.status(), Status::Done);
        e.apply(StatusInput::ForegroundShell(false), secs(3));
        assert!(e.apply(StatusInput::Bell, secs(4)));
        assert_eq!(e.status(), Status::NeedsYou);
        assert_eq!(e.title(), None);
        assert_eq!(e.app(), None);
        e.apply(StatusInput::UserInput, secs(5));
        assert!(e.apply(StatusInput::Notification("n".into()), secs(6)));
        e.apply(StatusInput::UserInput, secs(7));
        assert_eq!(e.status(), Status::Done);
        assert!(e.apply(StatusInput::Seen, secs(8)));
        assert_eq!(e.status(), Status::Idle);
        assert!(e.records.is_empty());
    }
}

#[test]
fn an_idle_record_goes_when_the_shell_returns() {
    for via_prompt in [false, true] {
        let mut e = engine();
        e.apply(StatusInput::ForegroundShell(false), secs(0));
        e.apply(full_report(ReportState::Idle, None, "X", "agent"), secs(1));
        assert_eq!(e.title(), Some("X"));
        e.apply(
            if via_prompt {
                prompt()
            } else {
                StatusInput::ForegroundShell(true)
            },
            secs(2),
        );
        assert_eq!(e.title(), None);
        assert_eq!(e.app(), None);
        assert!(e.records.is_empty());
    }
}

#[test]
fn a_title_the_shells_return_drops_counts_as_a_change() {
    for via_prompt in [false, true] {
        for state in [ReportState::Idle, ReportState::Done] {
            let mut e = engine();
            e.apply(StatusInput::ForegroundShell(false), secs(0));
            e.apply(full_report(state, None, "X", "agent"), secs(1));
            let changed = e.apply(
                if via_prompt {
                    prompt()
                } else {
                    StatusInput::ForegroundShell(true)
                },
                secs(2),
            );
            assert!(changed, "{state:?} via_prompt={via_prompt}");
            assert_eq!(e.title(), None);
        }
    }
}

#[test]
fn a_report_over_a_result_is_a_live_record_again() {
    let mut e = engine();
    e.apply(StatusInput::ForegroundShell(false), secs(0));
    e.apply(full_report(ReportState::Done, None, "X", "agent"), secs(1));
    e.apply(StatusInput::ForegroundShell(true), secs(2));
    assert_eq!(e.title(), None);
    e.apply(StatusInput::ForegroundShell(false), secs(3));
    e.apply(
        full_report(ReportState::Working, None, "Y", "agent2"),
        secs(4),
    );
    assert_eq!(e.title(), Some("Y"));
    assert_eq!(e.app(), Some("agent2"));
    assert!(!e.apply(StatusInput::Bell, secs(5)));
    // Seen with a program in the foreground does not remove a live record.
    e.apply(full_report(ReportState::Done, None, "Z", "a"), secs(6));
    e.apply(StatusInput::Seen, secs(7));
    assert_eq!(e.status(), Status::Idle);
    assert_eq!(e.title(), Some("Z"));
}

#[test]
fn a_result_keeps_its_message_until_seen_and_a_child_carries_no_app() {
    let mut e = engine();
    e.apply(StatusInput::ForegroundShell(false), secs(0));
    let mut r = report(ReportState::Error, Some("a/b"));
    r.app = Some("child".into());
    r.msg = Some("boom".into());
    e.apply(StatusInput::Report(r), secs(1));
    assert_eq!(e.app(), Some("child"));
    e.apply(StatusInput::ForegroundShell(true), secs(2));
    assert_eq!(e.app(), None);
    assert_eq!(e.status(), Status::Failed);
    assert_eq!(e.message(), Some("boom"));
    assert!(e.apply(StatusInput::Seen, secs(3)));
    assert_eq!(e.message(), None);
    assert_eq!(e.status(), Status::Idle);
}

#[test]
fn a_status_printed_at_the_prompt_is_kept_until_the_shells_next_return() {
    for via_prompt in [false, true] {
        let mut e = engine();
        e.apply(full_report(ReportState::Done, None, "X", "agent"), secs(1));
        assert_eq!(e.title(), Some("X"));
        assert_eq!(e.status(), Status::Done);
        e.apply(StatusInput::Output, secs(2));
        assert_eq!(e.title(), Some("X"));
        e.apply(StatusInput::ForegroundShell(false), secs(3));
        assert!(!e.apply(StatusInput::Bell, secs(4)));
        e.apply(
            if via_prompt {
                prompt()
            } else {
                StatusInput::ForegroundShell(true)
            },
            secs(5),
        );
        assert_eq!(e.title(), None);
        assert_eq!(e.status(), Status::Done);
    }
    // Seen with the shell in the foreground removes a Done record.
    let mut e = engine();
    e.apply(full_report(ReportState::Done, None, "X", "agent"), secs(1));
    assert!(e.apply(StatusInput::Seen, secs(2)));
    assert!(e.records.is_empty());
}

#[test]
fn record_cap_evicts_least_recently_updated() {
    let mut e = engine();
    for i in 0..=MAX_RECORDS {
        rep(&mut e, ReportState::Working, Some(&format!("id{i}")));
    }
    assert_eq!(e.records.len(), MAX_RECORDS);
    assert!(e.records.iter().all(|r| r.id.as_deref() != Some("id0")));
    assert!(e.records.iter().any(|r| r.id.as_deref() == Some("id1")));
}

mod activity;
mod prompt;

#[test]
fn progress_follows_busy_records_and_never_resurrects_old_legacy_progress() {
    let mut e = engine();
    assert!(e.apply(
        StatusInput::Progress(Some(Progress::Paused(Some(24)))),
        secs(0)
    ));
    assert_eq!(e.progress(), Some(Progress::Paused(Some(24))));
    for percent in [Some(0), Some(100), None] {
        let mut r = report(ReportState::Blocked, None);
        r.progress = percent;
        assert!(e.apply(StatusInput::Report(r), secs(1)));
        assert_eq!(e.progress(), Some(Progress::Running(percent)));
    }
    e.apply(
        StatusInput::Progress(Some(Progress::Running(Some(33)))),
        secs(2),
    );
    e.apply(StatusInput::Seen, secs(3));
    assert_eq!(e.progress(), Some(Progress::Running(None)));
    e.apply(
        StatusInput::Report(report(ReportState::Clear, None)),
        secs(4),
    );
    assert_eq!(e.progress(), None);
    e.apply(StatusInput::Progress(Some(Progress::Error(None))), secs(5));
    e.apply(StatusInput::ForegroundShell(true), secs(6));
    assert_eq!(e.progress(), None);
}
