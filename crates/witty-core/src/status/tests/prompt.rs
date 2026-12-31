use super::*;
use crate::program::Prompt;

const SSH: Prompt = Prompt {
    failure_exit: Some(255),
};
const DATABASE: Prompt = Prompt { failure_exit: None };

fn at_prompt(prompt: Prompt) -> StatusInput {
    StatusInput::Prompt(Some(prompt))
}

/// A command started at 0 s whose program was seen to be an ssh prompt at 1 s.
fn ssh_command() -> StatusEngine {
    let mut e = engine();
    e.apply(started(), secs(0));
    e.apply(StatusInput::ForegroundShell(false), secs(1));
    e.apply(at_prompt(SSH), secs(1));
    e
}

/// An ssh prompt at 1 s with no start mark: a launched one, or a shell without integration.
fn ssh_without_marks() -> StatusEngine {
    let mut e = engine();
    e.apply(StatusInput::ForegroundShell(false), secs(1));
    e.apply(at_prompt(SSH), secs(1));
    e
}

/// The start mark of a shell with Witty's integration: it carries the nonce.
fn started_with_nonce() -> StatusInput {
    StatusInput::Command(CommandEvent::Started(CommandRun {
        text: None,
        trusted: true,
    }))
}

/// One poll a second from `from` to `to`, each seeing output and the program still in front.
fn print_each_second(e: &mut StatusEngine, from: u64, to: u64) {
    for s in from..=to {
        e.apply(StatusInput::Output, secs(s));
        e.apply(StatusInput::ForegroundShell(false), secs(s));
    }
}

/// The pending deadline is `at`: a tick just before it changes nothing, and one at it does.
fn assert_next_change(e: &StatusEngine, at: Duration) {
    assert_eq!(e.next_deadline(), Some(at));
    assert!(!e.clone().tick(at.saturating_sub(Duration::from_millis(1))));
    assert!(e.clone().tick(at));
}

/// No timer is pending and none fires.
fn assert_no_change_ahead(e: &StatusEngine) {
    assert_eq!(e.next_deadline(), None);
    assert!(!e.clone().tick(secs(100_000)));
}

#[test]
fn an_idle_prompt_shows_nothing() {
    let mut e = ssh_command();
    assert_no_change_ahead(&e);
    // Every poll reports the program again.
    for s in 2..=60 {
        assert!(!e.apply(StatusInput::ForegroundShell(false), secs(s)));
    }
    assert_eq!(e.status(), Status::Idle);
    assert_eq!(e.next_deadline(), None);
}

#[test]
fn steady_output_at_a_prompt_is_working() {
    for mut e in [ssh_command(), ssh_without_marks()] {
        print_each_second(&mut e, 5, 14);
        assert_eq!(e.status(), Status::Idle);
        assert_eq!(e.next_deadline(), None);
        assert!(e.apply(StatusInput::Output, secs(15)));
        assert_eq!(e.status(), Status::Working);
        assert_next_change(&e, secs(45));
        e.tick(secs(45));
        assert_eq!(e.status(), Status::GoneQuiet);
        assert_no_change_ahead(&e);
    }
}

#[test]
fn output_with_pauses_over_two_seconds_never_counts() {
    let mut e = ssh_command();
    for s in (3..=60).step_by(3) {
        e.apply(StatusInput::Output, secs(s));
        assert_eq!(e.status(), Status::Idle, "{s}");
    }
    assert_no_change_ahead(&e);
}

#[test]
fn a_pause_of_two_seconds_keeps_the_output_steady() {
    let mut e = ssh_command();
    for s in (5..=15).step_by(2) {
        assert_eq!(e.status(), Status::Idle, "{s}");
        e.apply(StatusInput::Output, secs(s));
    }
    assert_eq!(e.status(), Status::Working);
}

#[test]
fn one_last_line_after_a_build_still_goes_quiet() {
    let mut e = ssh_command();
    print_each_second(&mut e, 5, 20);
    e.apply(StatusInput::Output, secs(25));
    e.tick(secs(26));
    assert_next_change(&e, secs(55));
    e.tick(secs(54));
    assert_eq!(e.status(), Status::Working);
    e.tick(secs(55));
    assert_eq!(e.status(), Status::GoneQuiet);
}

#[test]
fn a_short_listing_at_a_prompt_never_goes_quiet() {
    for mut e in [ssh_command(), ssh_without_marks()] {
        print_each_second(&mut e, 2, 5);
        assert_no_change_ahead(&e);
        assert!(!e.tick(secs(60)));
        assert_eq!(e.status(), Status::Idle);
    }
}

#[test]
fn output_after_gone_quiet_at_a_prompt_starts_the_count_again() {
    let mut e = ssh_command();
    print_each_second(&mut e, 5, 15);
    e.tick(secs(45));
    assert_eq!(e.status(), Status::GoneQuiet);
    assert!(e.apply(StatusInput::Output, secs(50)));
    assert_eq!(e.status(), Status::Idle);
    print_each_second(&mut e, 51, 59);
    assert_eq!(e.status(), Status::Idle);
    e.apply(StatusInput::Output, secs(60));
    assert_eq!(e.status(), Status::Working);
}

#[test]
fn typing_ends_working_at_a_prompt() {
    let mut e = ssh_command();
    print_each_second(&mut e, 5, 15);
    assert_eq!(e.status(), Status::Working);
    assert!(e.apply(StatusInput::UserInput, secs(16)));
    assert_eq!(e.status(), Status::Idle);
    assert_no_change_ahead(&e);
    // Output that goes on counts from the key press.
    print_each_second(&mut e, 17, 26);
    assert_eq!(e.status(), Status::Idle);
    e.apply(StatusInput::Output, secs(27));
    assert_eq!(e.status(), Status::Working);
}

#[test]
fn leaving_a_prompt_shows_no_result() {
    for exit in [Some(0), Some(1), Some(130), None] {
        for working in [false, true] {
            for shell_first in [false, true] {
                let mut e = ssh_command();
                if working {
                    print_each_second(&mut e, 45, 59);
                    assert_eq!(e.status(), Status::Working);
                }
                if shell_first {
                    e.apply(StatusInput::ForegroundShell(true), secs(60));
                    e.apply(StatusInput::Prompt(None), secs(60));
                }
                e.apply(finished(exit), secs(60));
                let case = format!("{exit:?} working={working} shell_first={shell_first}");
                assert_eq!(e.status(), Status::Idle, "{case}");
                assert_no_change_ahead(&e);
            }
        }
    }
}

#[test]
fn a_lost_connection_shows_failed() {
    for (at, want) in [
        (secs(60), Status::Failed),
        (secs(10), Status::Failed),
        (secs(5), Status::Idle),
    ] {
        let mut mark_first = ssh_command();
        mark_first.apply(finished(Some(255)), at);
        assert_eq!(mark_first.status(), want, "{at:?}");
        mark_first.apply(prompt(), at);
        mark_first.apply(StatusInput::ForegroundShell(true), at);
        mark_first.apply(StatusInput::Prompt(None), at);
        assert_eq!(mark_first.status(), want, "{at:?}");

        let mut shell_first = ssh_command();
        shell_first.apply(StatusInput::ForegroundShell(true), at);
        shell_first.apply(StatusInput::Prompt(None), at);
        assert_eq!(shell_first.status(), Status::Idle);
        shell_first.apply(finished(Some(255)), at);
        assert_eq!(shell_first.status(), want, "{at:?}");
    }
}

#[test]
fn only_the_prompts_own_failure_code_shows_failed() {
    for exit in [None, Some(0), Some(255)] {
        let mut e = engine();
        e.apply(started(), secs(0));
        e.apply(StatusInput::ForegroundShell(false), secs(1));
        e.apply(at_prompt(DATABASE), secs(1));
        e.apply(finished(exit), secs(60));
        assert_eq!(e.status(), Status::Idle, "{exit:?}");
    }
}

/// `make; ssh build-box`: a connection that fails at once isn't a lost one, however long `make` ran.
#[test]
fn a_prompt_after_the_shells_return_is_timed_from_its_own_start() {
    for (end, want) in [(63, Status::Idle), (71, Status::Failed)] {
        let mut e = engine();
        e.apply(started(), secs(0));
        e.apply(StatusInput::ForegroundShell(false), secs(1));
        e.apply(StatusInput::ForegroundShell(true), secs(60));
        e.apply(StatusInput::ForegroundShell(false), secs(61));
        e.apply(at_prompt(SSH), secs(61));
        e.apply(finished(Some(255)), secs(end));
        assert_eq!(e.status(), want, "{end}");
    }
}

/// `ssh build-box && make`.
#[test]
fn a_program_after_a_prompt_counts_from_its_own_start() {
    for (exit, want) in [
        (0, Status::Done),
        (1, Status::Failed),
        (255, Status::Failed),
    ] {
        let mut e = ssh_command();
        print_each_second(&mut e, 45, 59);
        assert_eq!(e.status(), Status::Working);
        e.apply(StatusInput::ForegroundShell(false), secs(60));
        assert!(e.apply(StatusInput::Prompt(None), secs(60)));
        assert_eq!(e.status(), Status::Idle);
        assert_next_change(&e, secs(70));
        let mut short = e.clone();
        short.apply(finished(Some(exit)), secs(65));
        assert_eq!(short.status(), Status::Idle);
        e.tick(secs(70));
        assert_eq!(e.status(), Status::Working);
        e.apply(finished(Some(exit)), secs(75));
        assert_eq!(e.status(), want);
    }
}

/// `ssh build-box; make`, with the shell seen between the two.
#[test]
fn a_program_after_a_prompt_and_the_shell_is_not_the_prompt() {
    for (exit, want) in [
        (0, Status::Done),
        (1, Status::Failed),
        (255, Status::Failed),
    ] {
        let mut e = ssh_command();
        e.apply(StatusInput::ForegroundShell(true), secs(60));
        e.apply(StatusInput::Prompt(None), secs(60));
        e.apply(StatusInput::ForegroundShell(false), secs(61));
        assert_next_change(&e, secs(71));
        // A short one gives nothing, 255 included: the time at the prompt isn't its own.
        let mut short = e.clone();
        short.apply(finished(Some(exit)), secs(65));
        assert_eq!(short.status(), Status::Idle);
        e.tick(secs(71));
        assert_eq!(e.status(), Status::Working);
        e.apply(finished(Some(exit)), secs(75));
        assert_eq!(e.status(), want);
    }
}

#[test]
fn a_prompt_seen_late_takes_back_working() {
    let mut e = engine();
    e.apply(started(), secs(0));
    e.apply(StatusInput::ForegroundShell(false), secs(1));
    e.tick(secs(11));
    assert_eq!(e.status(), Status::Working);
    assert!(e.apply(at_prompt(SSH), secs(12)));
    assert_eq!(e.status(), Status::Idle);
    assert_no_change_ahead(&e);
    e.apply(finished(Some(1)), secs(60));
    assert_eq!(e.status(), Status::Idle);
}

#[test]
fn a_prompt_seen_late_counts_output_from_then_and_takes_back_gone_quiet() {
    let program = || {
        let mut e = engine();
        e.apply(StatusInput::ForegroundShell(false), secs(1));
        e
    };
    let mut quiet = program();
    print_each_second(&mut quiet, 2, 5);
    quiet.tick(secs(35));
    assert_eq!(quiet.status(), Status::GoneQuiet);
    assert!(quiet.apply(at_prompt(SSH), secs(36)));
    assert_eq!(quiet.status(), Status::Idle);

    let mut printing = program();
    print_each_second(&mut printing, 2, 6);
    printing.apply(at_prompt(SSH), secs(6));
    print_each_second(&mut printing, 7, 16);
    assert_eq!(printing.status(), Status::Idle);
    printing.apply(StatusInput::Output, secs(17));
    assert_eq!(printing.status(), Status::Working);
}

/// `make && ssh build-box`: the shell is in front between the two too briefly for a poll to see it.
#[test]
fn an_earlier_programs_output_is_not_the_prompts() {
    let mut e = engine();
    e.apply(started_with_nonce(), secs(0));
    print_each_second(&mut e, 1, 60);
    assert_eq!(e.status(), Status::Working);
    e.apply(at_prompt(SSH), secs(61));
    assert_eq!(e.status(), Status::Idle);
    assert_no_change_ahead(&e);
    for s in 62..=100 {
        assert!(!e.apply(StatusInput::ForegroundShell(false), secs(s)));
    }
    assert_eq!(e.status(), Status::Idle);
}

#[test]
fn a_prompt_reported_again_keeps_its_state_and_takes_the_new_failure_code() {
    let mut e = engine();
    e.apply(started(), secs(0));
    e.apply(StatusInput::ForegroundShell(false), secs(1));
    e.apply(at_prompt(DATABASE), secs(1));
    print_each_second(&mut e, 5, 15);
    assert!(!e.apply(at_prompt(SSH), secs(16)));
    assert_eq!(e.status(), Status::Working);
    assert_next_change(&e, secs(45));
    e.apply(finished(Some(255)), secs(20));
    assert_eq!(e.status(), Status::Failed);
}

#[test]
fn a_prompt_is_ignored_while_the_shell_is_in_front() {
    let mut e = engine();
    e.apply(at_prompt(SSH), secs(0));
    e.apply(started(), secs(1));
    e.apply(StatusInput::ForegroundShell(false), secs(1));
    assert_next_change(&e, secs(11));
}

#[test]
fn reports_and_bells_still_count_at_a_prompt() {
    for input in [
        StatusInput::Report(report(ReportState::Blocked, None)),
        StatusInput::Bell,
        StatusInput::Notification("build finished".into()),
    ] {
        let mut e = ssh_command();
        assert!(e.apply(input.clone(), secs(20)), "{input:?}");
        assert_eq!(e.status(), Status::NeedsYou, "{input:?}");
    }
}

/// The local shell sends no marks, so the remote one's reach the engine.
#[test]
fn a_remote_shells_marks_change_nothing_at_a_prompt() {
    for exit in [None, Some(0), Some(1), Some(255)] {
        let mut e = ssh_without_marks();
        e.apply(prompt(), secs(2));
        e.apply(started(), secs(3));
        e.apply(StatusInput::ForegroundShell(false), secs(3));
        assert_no_change_ahead(&e);
        e.apply(finished(exit), secs(60));
        e.apply(prompt(), secs(60));
        assert_eq!(e.status(), Status::Idle, "{exit:?}");

        // Still at the prompt: output counts as before, and a bell is heard.
        e.apply(started(), secs(61));
        print_each_second(&mut e, 61, 70);
        assert_eq!(e.status(), Status::Idle, "{exit:?}");
        e.apply(StatusInput::Output, secs(71));
        assert_eq!(e.status(), Status::Working, "{exit:?}");
        // The end of a remote build shows as Gone quiet, with or without marks.
        e.apply(finished(exit), secs(71));
        e.apply(prompt(), secs(71));
        assert_eq!(e.status(), Status::Working, "{exit:?}");
        assert_next_change(&e, secs(101));
        e.apply(StatusInput::Bell, secs(72));
        assert_eq!(e.status(), Status::NeedsYou, "{exit:?}");
    }
}

#[test]
fn a_remote_command_does_not_outlive_the_prompt() {
    for shell_seen in [false, true] {
        let mut e = ssh_without_marks();
        // `exit` on the remote side starts and never ends.
        e.apply(started(), secs(50));
        assert!(!e.command_running());
        e.apply(StatusInput::ForegroundShell(shell_seen), secs(51));
        e.apply(StatusInput::Prompt(None), secs(51));
        e.apply(StatusInput::ForegroundShell(false), secs(52));
        assert_no_change_ahead(&e);
        // The next session's first prompt ends what the marks say was running.
        e.apply(finished(None), secs(90));
        assert_eq!(e.status(), Status::Idle);
    }
}

/// The poll can see the program before the shell's start mark arrives.
#[test]
fn a_start_mark_with_the_nonce_is_the_local_shells() {
    for (exit, want) in [(255, Status::Failed), (1, Status::Idle)] {
        let mut e = ssh_without_marks();
        e.apply(started_with_nonce(), secs(1));
        assert!(e.command_running());
        e.apply(StatusInput::ForegroundShell(false), secs(2));
        assert_no_change_ahead(&e);
        e.apply(finished(Some(exit)), secs(60));
        assert_eq!(e.status(), want);
    }
}

/// The next command can start before the poll sees that ssh has gone.
#[test]
fn a_command_typed_right_after_a_prompt_counts_as_usual() {
    let mut e = ssh_command();
    e.apply(finished(Some(0)), secs(60));
    e.apply(prompt(), secs(60));
    e.apply(started_with_nonce(), secs(60));
    e.apply(StatusInput::ForegroundShell(false), secs(61));
    e.apply(StatusInput::Prompt(None), secs(61));
    assert_next_change(&e, secs(71));
    e.tick(secs(71));
    assert_eq!(e.status(), Status::Working);
    e.apply(finished(Some(0)), secs(75));
    assert_eq!(e.status(), Status::Done);
}

#[test]
fn set_thresholds_applies_at_a_prompt() {
    let limits = |long_running, quiet_after| StatusThresholds {
        long_running: secs(long_running),
        quiet_after: secs(quiet_after),
        ..StatusThresholds::default()
    };
    // Output that is already long enough counts at the next tick.
    let mut e = ssh_command();
    print_each_second(&mut e, 5, 9);
    e.set_thresholds(limits(3, 30));
    assert_eq!(e.next_deadline(), Some(secs(8)));
    assert!(e.tick(secs(9)));
    assert_eq!(e.status(), Status::Working);
    // Silence that is already running takes the new limit.
    assert_next_change(&e, secs(39));
    e.set_thresholds(limits(3, 5));
    assert_next_change(&e, secs(14));

    // Output that stopped long ago isn't work, whatever the new limit.
    let mut e = ssh_command();
    print_each_second(&mut e, 5, 9);
    e.tick(secs(12));
    e.set_thresholds(limits(3, 30));
    assert_no_change_ahead(&e);
}
