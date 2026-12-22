//! What counts as a running program, through the router: the busy flag of a window and of the Overview, and the answer
//! asked for now.

use witty_core::{
    LayoutStore, SavedLayout, SavedPane, SavedTab, SavedTerminal, StoreError, TerminalId, WindowId,
};
use witty_protocol::{AttachTo, ClientMsg, ServerMsg};

use crate::router::restore::cap_tests::workspace;
use crate::router::test_support::{RouterHarness, config, orphan_keeper};

/// The shell marks (OSC 133) of a command's start, its end and the next prompt.
pub(in crate::router) const START: &str = "\x1b]133;C\x07";
pub(in crate::router) const END: &str = "\x1b]133;D;0\x07";
pub(in crate::router) const PROMPT: &str = "\x1b]133;A\x07";

/// Window 1, and its terminal: a shell in front, with no mark yet.
pub(in crate::router) fn one_shell() -> (RouterHarness, TerminalId) {
    let mut h = RouterHarness::new(config());
    h.attach(1, AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(1))[0];
    (h, t)
}

/// `t`'s shell prints `marks`, and the router handles them before the next poll.
pub(in crate::router) fn prints(h: &mut RouterHarness, t: TerminalId, marks: &str) {
    h.terminal(t).output(marks.as_bytes());
    let now = h.r.now;
    h.tick(now);
}

/// The turn the next poll is due in.
pub(in crate::router) fn poll(h: &mut RouterHarness) {
    let mut now = h.r.now;
    now.at = h.next_poll;
    h.tick(now);
}

/// The last busy flag for `t` in `sent`.
pub(in crate::router) fn busy(sent: &[ServerMsg], t: TerminalId) -> Option<bool> {
    sent.iter().rev().find_map(|m| match m {
        ServerMsg::ForegroundBusy { term, busy } if *term == t.into() => Some(*busy),
        _ => None,
    })
}

/// `t`'s busy flag in the last Overview in `sent`.
pub(in crate::router) fn overview_busy(sent: &[ServerMsg], t: TerminalId) -> Option<bool> {
    let view = sent.iter().rev().find_map(|m| match m {
        ServerMsg::Overview(v) => Some(v),
        _ => None,
    })?;
    view.workspaces
        .iter()
        .flat_map(|ws| ws.tabs.iter())
        .flat_map(|tab| tab.terminals.iter())
        .find(|o| o.view.id == t.into())
        .map(|o| o.busy)
}

/// The shell marked a command and the process is no longer a shell, its pid unchanged: both busy flags say so after
/// one poll.
#[test]
fn an_execed_program_is_running() {
    let (mut h, t) = one_shell();
    h.attach(2, AttachTo::Default);
    let now = h.r.now;
    h.from(2, ClientMsg::SubscribeOverview { on: true }, now);
    poll(&mut h);
    assert_eq!(busy(&h.sent(1), t), Some(false), "a shell at its prompt");
    assert_eq!(overview_busy(&h.sent(2), t), Some(false));
    assert!(!h.r.running_now(t));

    prints(&mut h, t, START);
    h.terminal(t).set_replaced(true);
    assert!(
        h.r.terminals
            .get(t)
            .expect("its terminal")
            .foreground_is_shell(),
        "the pid is the shell's"
    );
    poll(&mut h);

    assert_eq!(busy(&h.sent(1), t), Some(true));
    assert_eq!(overview_busy(&h.sent(2), t), Some(true));
    assert!(h.r.running_now(t));
}

/// Neither fact alone makes the shell's own process a program: not a name no shell has (a shell Witty does not know),
/// not a command with no end (`exec zsh`, or a loop in the shell itself).
#[test]
fn a_shell_at_its_prompt_is_never_running() {
    let cases = [
        ("no mark", String::new(), true),
        ("a command in a shell", START.to_owned(), false),
        ("back at the prompt", format!("{START}{END}{PROMPT}"), true),
    ];
    for (what, marks, replaced) in cases {
        let (mut h, t) = one_shell();
        prints(&mut h, t, &marks);
        h.terminal(t).set_replaced(replaced);
        poll(&mut h);
        assert_eq!(busy(&h.sent(1), t), Some(false), "{what}");
        assert!(!h.r.running_now(t), "{what}");
    }
}

/// The process's name is read from `/proc`, so only while a marked command runs and the shell's own pid is in front:
/// a terminal at its prompt, or with a program in front, costs no read however many polls pass.
#[test]
fn the_name_is_read_only_while_a_marked_command_has_the_shells_pid() {
    let (mut h, t) = one_shell();
    let script = h.terminal(t);
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    poll(&mut h);
    poll(&mut h);
    assert_eq!(script.replaced_reads(), 0, "no mark yet");

    prints(&mut h, t, START);
    script.set_foreground(Some(shell + 1));
    poll(&mut h);
    assert_eq!(script.replaced_reads(), 0, "a program in front");

    script.set_foreground(Some(shell));
    poll(&mut h);
    let reads = script.replaced_reads();
    assert!(reads > 0, "a marked command under the shell's pid");

    prints(&mut h, t, &format!("{END}{PROMPT}"));
    poll(&mut h);
    poll(&mut h);
    assert_eq!(script.replaced_reads(), reads, "back at the prompt");
}

/// Loads one workspace with two tabs: terminal 5, launched as `ssh box`, and terminal 6, a plain shell.
struct SshAndShell;

impl LayoutStore for SshAndShell {
    fn load(&self) -> Result<SavedLayout, StoreError> {
        let tab = |id: u64, command: &[&str]| SavedTab {
            layers: Vec::new(),
            id: None,
            content: witty_core::TabContent::Terminals {
                layout: SavedPane::Leaf(SavedTerminal {
                    id: Some(TerminalId::from(id)),
                    command: command.iter().map(|&a| a.to_owned()).collect(),
                    ..SavedTerminal::default()
                }),
                focused: 0,
            },
            custom_title: None,
        };
        let tabs = vec![tab(5, &["ssh", "box"]), tab(6, &[])];
        Ok(SavedLayout {
            workspaces: vec![workspace(tabs, false)],
        })
    }

    fn save(&self, _: &SavedLayout) -> Result<(), StoreError> {
        Ok(())
    }
}

/// A profile's program keeps the pid its terminal was started with, and no shell ever marks it: a server that takes
/// it over knows it by the launch saved with it.
#[test]
fn a_taken_over_profile_program_is_running() {
    let mut cfg = config();
    let _calls = orphan_keeper(&mut cfg, &[5, 6]);
    cfg.layouts = Box::new(SshAndShell);
    let mut h = RouterHarness::new(cfg);
    h.r.take_orphans();
    h.r.restore_layouts();
    h.attach(1, AttachTo::Default);
    let (ssh, shell) = (TerminalId::from(5), TerminalId::from(6));
    assert_eq!(h.adopted(), [ssh, shell]);
    poll(&mut h);
    let sent = h.sent(1);
    assert_eq!(busy(&sent, ssh), Some(true), "`ssh box`");
    assert_eq!(busy(&sent, shell), Some(false), "a plain shell");
    assert!(h.r.running_now(ssh));
    assert!(!h.r.running_now(shell));
}

/// The process has ended and its exit is not handled yet: nothing is left to lose, in a shell's terminal and in one
/// launched for a program.
#[test]
fn an_ended_program_is_not_running_now() {
    let (mut h, t) = one_shell();
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    h.terminal(t).set_foreground(Some(shell + 1));
    assert!(h.r.running_now(t), "a program in front, before any poll");
    h.terminal(t).set_foreground(None);
    assert!(!h.r.running_now(t));

    h.r.status.mark_command(t);
    assert!(!h.r.running_now(t), "a launched program");
    h.terminal(t).set_foreground(Some(shell));
    assert!(h.r.running_now(t));
}
