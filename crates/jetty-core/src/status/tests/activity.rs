use super::*;

#[test]
fn shell_foreground_drops_working_and_blocked_keeps_done() {
    for via_prompt in [false, true] {
        let drop_it = |e: &mut StatusEngine| {
            let input = if via_prompt {
                prompt()
            } else {
                StatusInput::ForegroundShell(true)
            };
            e.apply(input, secs(1));
        };
        let mut e = engine();
        rep(&mut e, ReportState::Working, None);
        drop_it(&mut e);
        assert_eq!(e.status(), Status::Idle);
        let mut e = engine();
        rep(&mut e, ReportState::Blocked, Some("p"));
        drop_it(&mut e);
        assert_eq!(e.status(), Status::Idle);
        let mut e = engine();
        rep(&mut e, ReportState::Done, None);
        drop_it(&mut e);
        assert_eq!(e.status(), Status::Done);
    }
}

#[test]
fn seen_clears_done_failed_new_output_but_not_blocked() {
    let mut e = engine();
    rep(&mut e, ReportState::Done, Some("a"));
    rep(&mut e, ReportState::Error, Some("b"));
    e.apply(StatusInput::Visible(false), secs(0));
    e.apply(StatusInput::Output, secs(0));
    assert_eq!(e.status(), Status::Failed);
    assert!(e.apply(StatusInput::Seen, secs(1)));
    assert_eq!(e.status(), Status::Idle);
    rep(&mut e, ReportState::Blocked, Some("c"));
    e.apply(StatusInput::Seen, secs(2));
    assert_eq!(e.status(), Status::NeedsYou);
}

#[test]
fn long_command_becomes_working_then_done_or_failed() {
    for (exit, want) in [
        (Some(0), Status::Done),
        (Some(2), Status::Failed),
        (None, Status::Done),
    ] {
        let mut e = engine();
        e.apply(StatusInput::ForegroundShell(true), secs(0));
        e.apply(started(), secs(0));
        e.apply(
            StatusInput::ForegroundShell(false),
            Duration::from_millis(500),
        );
        assert_eq!(e.next_deadline(), Some(secs(10)));
        assert!(!e.tick(secs(9)));
        assert_eq!(e.status(), Status::Idle);
        assert!(e.tick(secs(10)));
        assert_eq!(e.status(), Status::Working);
        assert!(e.apply(finished(exit), secs(12)));
        assert_eq!(e.status(), want, "{exit:?}");
    }
}

#[test]
fn command_without_foreground_program_never_works() {
    let mut e = engine();
    e.apply(StatusInput::ForegroundShell(true), secs(0));
    e.apply(started(), secs(0));
    assert_eq!(e.next_deadline(), None);
    assert!(!e.tick(secs(60)));
    assert_eq!(e.status(), Status::Idle);
    assert!(e.apply(StatusInput::ForegroundShell(false), secs(70)));
    assert_eq!(e.status(), Status::Working);
    // Finished while no program was ever seen leaves nothing.
    let mut e = engine();
    e.apply(started(), secs(0));
    e.apply(finished(Some(0)), secs(60));
    assert_eq!(e.status(), Status::Idle);
}

#[test]
fn short_command_leaves_no_status() {
    let mut e = engine();
    e.apply(started(), secs(0));
    e.apply(StatusInput::ForegroundShell(false), secs(1));
    e.apply(finished(Some(1)), secs(3));
    assert_eq!(e.status(), Status::Idle);
}

#[test]
fn busy_then_quiet_is_gone_quiet() {
    let mut e = engine();
    e.apply(StatusInput::ForegroundShell(false), secs(0));
    for s in 0..=3 {
        e.apply(StatusInput::Output, secs(s));
    }
    assert_eq!(e.next_deadline(), Some(secs(33)));
    assert!(!e.tick(secs(32)));
    assert!(e.tick(secs(33)));
    assert_eq!(e.status(), Status::GoneQuiet);
    assert!(e.apply(StatusInput::Output, secs(34)));
    assert_eq!(e.status(), Status::Idle);

    let mut e = engine();
    e.apply(StatusInput::ForegroundShell(false), secs(0));
    e.apply(StatusInput::Output, secs(0));
    e.tick(secs(40));
    assert_eq!(e.status(), Status::Idle);

    let mut e = engine();
    for s in 0..=3 {
        e.apply(StatusInput::Output, secs(s));
    }
    e.tick(secs(100));
    assert_eq!(e.status(), Status::Idle);

    let mut e = engine();
    e.apply(StatusInput::ForegroundShell(false), secs(0));
    for s in 0..=3 {
        e.apply(StatusInput::Output, secs(s));
    }
    e.tick(secs(33));
    assert!(e.apply(StatusInput::UserInput, secs(34)));
    assert_eq!(e.status(), Status::Idle);
}

#[test]
fn output_while_hidden_is_new_output() {
    let mut e = engine();
    e.apply(StatusInput::Visible(false), secs(0));
    assert!(e.apply(StatusInput::Output, secs(1)));
    assert_eq!(e.status(), Status::NewOutput);
    assert!(e.apply(StatusInput::Seen, secs(2)));
    assert_eq!(e.status(), Status::Idle);

    let mut e = engine();
    e.apply(StatusInput::Visible(true), secs(0));
    assert!(!e.apply(StatusInput::Output, secs(1)));
    assert_eq!(e.status(), Status::Idle);
}

#[test]
fn notification_and_bell_need_a_program_and_no_7501() {
    let mut e = engine();
    e.apply(StatusInput::ForegroundShell(true), secs(0));
    assert!(!e.apply(StatusInput::Bell, secs(1)));
    assert_eq!(e.status(), Status::Idle);

    e.apply(StatusInput::ForegroundShell(false), secs(2));
    assert!(e.apply(StatusInput::Bell, secs(3)));
    assert_eq!(e.status(), Status::NeedsYou);
    assert!(e.apply(StatusInput::UserInput, secs(4)));
    assert_eq!(e.status(), Status::Idle);

    assert!(e.apply(StatusInput::Notification("t: b".into()), secs(5)));
    assert_eq!(e.status(), Status::NeedsYou);
    assert_eq!(e.message(), Some("t: b"));
    e.apply(StatusInput::UserInput, secs(6));
    assert_eq!(e.message(), None);

    let mut e = engine();
    e.apply(StatusInput::ForegroundShell(false), secs(0));
    rep(&mut e, ReportState::Idle, Some("x"));
    assert!(!e.apply(StatusInput::Bell, secs(1)));
    assert!(!e.apply(StatusInput::Notification("n".into()), secs(1)));
    assert_eq!(e.status(), Status::Idle);
}

#[test]
fn bell_works_again_once_records_are_cleared() {
    let mut e = engine();
    e.apply(StatusInput::ForegroundShell(false), secs(0));
    rep(&mut e, ReportState::Working, Some("x"));
    assert!(!e.apply(StatusInput::Bell, secs(1)));
    assert_eq!(e.status(), Status::Working);
    rep(&mut e, ReportState::Clear, None);
    assert!(e.apply(StatusInput::Bell, secs(2)));
    assert_eq!(e.status(), Status::NeedsYou);
}

#[test]
fn next_deadline_is_earliest_pending_timer() {
    let mut e = engine();
    assert_eq!(e.next_deadline(), None);
    e.apply(StatusInput::ForegroundShell(false), secs(0));
    for s in 0..=3 {
        e.apply(StatusInput::Output, secs(s));
    }
    assert_eq!(e.next_deadline(), Some(secs(33)));
    e.apply(started(), secs(4));
    assert_eq!(e.next_deadline(), Some(secs(33)));
    e.apply(StatusInput::ForegroundShell(false), secs(4));
    assert_eq!(e.next_deadline(), Some(secs(14)));
    e.tick(secs(14));
    assert_eq!(e.next_deadline(), Some(secs(33)));
}

/// A command that counted as Working at 10 s, with the shell back in the foreground at 20 s.
fn working_command_then_shell_returns() -> StatusEngine {
    let mut e = engine();
    e.apply(started(), secs(0));
    e.apply(
        StatusInput::ForegroundShell(false),
        secs(0) + Duration::from_millis(500),
    );
    assert!(e.tick(secs(10)));
    assert_eq!(e.status(), Status::Working);
    assert!(e.apply(StatusInput::ForegroundShell(true), secs(20)));
    e
}

#[test]
fn the_shells_return_ends_a_commands_working() {
    let mut e = working_command_then_shell_returns();
    assert_eq!(e.status(), Status::Idle);
    assert_eq!(e.next_deadline(), None);
    assert!(!e.tick(secs(3600)));
    assert_eq!(e.status(), Status::Idle);
}

#[test]
fn a_finish_after_the_shells_return_still_gives_the_result() {
    for (exit, want) in [(Some(0), Status::Done), (Some(2), Status::Failed)] {
        let mut e = working_command_then_shell_returns();
        e.apply(finished(exit), secs(20) + Duration::from_millis(100));
        assert_eq!(e.status(), want);
    }
    // Returned before it ever counted as Working: no result.
    let mut e = engine();
    e.apply(started(), secs(0));
    e.apply(StatusInput::ForegroundShell(false), secs(0));
    e.apply(StatusInput::ForegroundShell(true), secs(5));
    e.apply(finished(Some(2)), secs(6));
    assert_eq!(e.status(), Status::Idle);
}

#[test]
fn a_program_after_the_shells_return_counts_from_its_own_start() {
    let mut e = working_command_then_shell_returns();
    e.apply(StatusInput::ForegroundShell(false), secs(21));
    assert_eq!(e.next_deadline(), Some(secs(31)));
    assert!(!e.tick(secs(30)));
    assert_eq!(e.status(), Status::Idle);
    assert!(e.tick(secs(31)));
    assert_eq!(e.status(), Status::Working);
    e.apply(finished(Some(0)), secs(32));
    assert_eq!(e.status(), Status::Done);
}

#[test]
fn a_burst_ends_at_a_pause_longer_than_busy_min() {
    // Pauses of 1 s (under busy_min of 2 s) keep one burst going: 0..2 s is a 2 s burst.
    let mut e = engine();
    e.apply(StatusInput::ForegroundShell(false), secs(0));
    e.apply(StatusInput::Output, secs(0));
    e.apply(StatusInput::Output, secs(1));
    e.apply(StatusInput::Output, secs(2));
    assert_eq!(e.next_deadline(), Some(secs(32)));
    assert!(e.tick(secs(32)));
    assert_eq!(e.status(), Status::GoneQuiet);

    // A pause of exactly busy_min continues the burst ("longer than" excludes equal).
    let mut e = engine();
    e.apply(StatusInput::ForegroundShell(false), secs(0));
    e.apply(StatusInput::Output, secs(0));
    e.apply(StatusInput::Output, secs(2));
    assert_eq!(e.next_deadline(), Some(secs(32)));

    // A pause over busy_min ends the burst: two zero-length bursts never go quiet.
    let mut e = engine();
    e.apply(StatusInput::ForegroundShell(false), secs(0));
    e.apply(StatusInput::Output, secs(0));
    e.apply(StatusInput::Output, secs(29));
    assert_eq!(e.next_deadline(), None);
    assert!(!e.tick(secs(3600)));
    assert_ne!(e.status(), Status::GoneQuiet);
}
