//! A restored terminal's held command, answered at a `now` the test chooses: the busy poll's timing, which the
//! integration tests in `tests/restore.rs` cannot control.

use std::time::Duration;

use jetty_core::{
    LayoutStore, SavedLayout, SavedPane, SavedTab, SavedTerminal, SavedWorkspace, StoreError,
    TerminalId, WindowId,
};
use jetty_protocol::{AttachTo, ClientMsg, ServerMsg};

use crate::router::test_support::{RouterHarness, config};

/// The command the restored terminal holds.
const HELD: &str = "echo held-42";

/// A saved layout of one workspace with one terminal, whose shell was running [`HELD`].
struct HeldLayout;

impl LayoutStore for HeldLayout {
    fn load(&self) -> Result<SavedLayout, StoreError> {
        Ok(SavedLayout {
            workspaces: vec![SavedWorkspace {
                id: None,
                name: "restored".into(),
                renamed: false,
                repo: None,
                tabs: vec![SavedTab {
                    id: None,
                    tree: SavedPane::Leaf(SavedTerminal {
                        title: "a".into(),
                        running: Some(HELD.to_owned()),
                        ..SavedTerminal::default()
                    }),
                    focused: 0,
                    custom_title: None,
                }],
                active_tab: 0,
                scratch: None,
                shown: false,
            }],
        })
    }

    fn save(&self, _: &SavedLayout) -> Result<(), StoreError> {
        Ok(())
    }
}

#[test]
fn a_held_command_waits_for_a_program_started_since_the_last_poll() {
    let mut cfg = config();
    cfg.layouts = Box::new(HeldLayout);
    let mut h = RouterHarness::new(cfg);
    h.r.restore_layouts();
    h.attach(1, AttachTo::Default);
    let t: TerminalId = h.r.connections.terms_of(WindowId::from(1))[0];
    let held = |h: &RouterHarness| h.r.model.terminal(t).and_then(|i| i.held.clone());
    assert_eq!(
        held(&h).as_deref(),
        Some(HELD),
        "restored with its command held"
    );

    // The poll sees the shell in the foreground.
    let poll = h.r.intervals.busy_poll;
    let ms = |d: Duration| u64::try_from(d.as_millis()).expect("a poll in range");
    let now = RouterHarness::at(ms(poll));
    h.tick(now);
    assert_eq!(
        h.r.status.board().sampled_shell_foreground(t),
        Some(true),
        "the poll sampled the shell"
    );

    // A program starts after that poll, and the held command is answered before the next one.
    let shell = h.r.terminals.get(t).expect("its terminal").shell_pid();
    let script = h.terminal(t);
    let _ = script.take_written();
    script.set_foreground(Some(shell + 1));
    let _ = h.sent(1);
    h.from(
        1,
        ClientMsg::AnswerHeld {
            term: t.into(),
            run: true,
        },
        now,
    );

    let typed = String::from_utf8_lossy(&script.take_written()).into_owned();
    assert!(!typed.contains(HELD), "typed into the program: {typed:?}");
    assert_eq!(held(&h).as_deref(), Some(HELD), "the command is still held");
    let told = h.sent(1).iter().any(
        |m| matches!(m, ServerMsg::Notice { text } if text.as_str().contains("held command waits")),
    );
    assert!(told, "the window was not told the command waits");
}
