use super::*;
use witty_core::{Layout, ReportState, SplitDir, StatusReport, TabId};

fn report(state: ReportState) -> StatusInput {
    StatusInput::Report(StatusReport {
        progress: None,
        state,
        id: None,
        app: None,
        title: None,
        msg: None,
    })
}

#[test]
fn tab_status_is_loudest_terminal() {
    let (a, b) = (TerminalId::from(1), TerminalId::from(2));
    let mut board = StatusBoard::new(StatusThresholds::default());
    board.register(a, Duration::ZERO);
    board.register(b, Duration::ZERO);
    let mut layout = Layout::leaf(a);
    assert!(layout.split(a, SplitDir::Right, b));
    let tab = Tab {
        layers: Vec::new(),
        id: TabId::from(1),
        content: witty_core::TabContent::Terminals { layout, focused: a },
        custom_title: None,
    };
    assert_eq!(board.tab_status(&tab), Status::Idle);
    assert!(board.apply(a, report(ReportState::Working), Duration::ZERO));
    assert_eq!(board.tab_status(&tab), Status::Working);
    assert!(board.apply(b, report(ReportState::Done), Duration::ZERO));
    assert_eq!(board.status(a), Status::Working);
    assert_eq!(board.status(b), Status::Done);
    assert_eq!(board.tab_status(&tab), Status::Done);
}

#[test]
fn a_terminal_shown_elsewhere_stays_visible() {
    let t = TerminalId::from(1);
    let mut board = StatusBoard::new(StatusThresholds::default());
    board.register(t, Duration::ZERO);
    let now = Duration::ZERO;
    publish_visibility(&mut board, |_| false, (&[], &[t]), now);
    // It leaves this connection, but a preview (or another window) shows it.
    publish_visibility(&mut board, |_| true, (&[t], &[]), now);
    board.apply(t, StatusInput::Output, now);
    assert_eq!(board.status(t), Status::Idle, "still visible");
    // Shown nowhere else: hidden, so output is new.
    publish_visibility(&mut board, |_| true, (&[], &[t]), now);
    publish_visibility(&mut board, |_| false, (&[t], &[]), now);
    board.apply(t, StatusInput::Output, now);
    assert_eq!(board.status(t), Status::NewOutput);
}

/// State as `statuses_count_from_the_epoch` (`tracker.rs`): a program in
/// front, output from 0 s to 3 s, so the quiet timer is due at 33 s.
#[test]
fn publishing_visibility_returns_the_terminals_a_due_timer_changed() {
    let secs = Duration::from_secs;
    let mut board = StatusBoard::new(StatusThresholds::default());
    let (t, both, unchanged) = (
        TerminalId::from(1),
        TerminalId::from(2),
        TerminalId::from(3),
    );
    for id in [t, both] {
        board.register(id, Duration::ZERO);
        board.apply(id, StatusInput::ForegroundShell(false), Duration::ZERO);
        for s in 0..=3 {
            board.apply(id, StatusInput::Output, secs(s));
        }
        assert_eq!(board.status(id), Status::NewOutput, "hidden, so new");
    }
    // Already shown: publishing it shown again changes nothing.
    board.register(unchanged, Duration::ZERO);
    publish_visibility(&mut board, |_| false, (&[], &[unchanged]), secs(1));

    let changed = publish_visibility(
        &mut board,
        |_| false,
        (&[both], &[t, both, unchanged]),
        secs(40),
    );
    assert_eq!(changed, [t], "only the terminal whose timer fired");
    assert_eq!(board.status(t), Status::GoneQuiet);
    assert_eq!(
        board.status(both),
        Status::NewOutput,
        "in both sets: not applied"
    );
    assert_eq!(board.status(unchanged), Status::Idle);
}

#[test]
fn output_flood_sets_new_output_once() {
    let t = TerminalId::from(1);
    let activity = OutputActivity::default();
    activity.register(t);
    let mut board = StatusBoard::new(StatusThresholds::default());
    // A new terminal is hidden until a window shows it.
    board.register(t, Duration::ZERO);
    let mut changes = 0;
    for round in 1..=3_u64 {
        if round == 2 {
            for _ in 0..10_000 {
                activity.bump(t);
            }
        }
        let now = Duration::from_millis(500 * round);
        if board.sample(t, &activity, true, now) {
            changes += 1;
        }
        changes += board.tick_all(now).len();
    }
    assert_eq!(changes, 1);
    assert_eq!(board.status(t), Status::NewOutput);
}

#[test]
fn a_command_terminal_never_has_the_shell_in_front() {
    let (shell, command) = (TerminalId::from(1), TerminalId::from(2));
    let mut board = StatusBoard::new(StatusThresholds::default());
    board.register(shell, Duration::ZERO);
    board.register(command, Duration::ZERO);
    board.mark_command(command);
    let (h, _) = crate::router::test_support::kill_counting();
    let pid = h.shell_pid();
    assert!(board.shell_owns(shell, Some(pid), &*h));
    assert!(!board.shell_owns(shell, Some(pid + 1), &*h));
    assert!(!board.shell_owns(shell, None, &*h));
    assert!(
        !board.shell_owns(command, Some(pid), &*h),
        "exec kept the pid"
    );
    assert!(board.runs_command(command));
    assert!(!board.runs_command(shell));
}
