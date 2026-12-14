//! A restored terminal's held command, answered at a `now` the test chooses: the busy poll's timing, which the
//! integration tests in `tests/restore.rs` cannot control.

use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, unbounded};
use jetty_core::{
    LayoutStore, SavedLayout, SavedPane, SavedTab, SavedTerminal, SavedWorkspace, StoreError,
    TerminalId, WindowId,
};
use jetty_protocol::{AttachTo, ClientMsg, ServerMsg, SplitDir};

use crate::layout_saver::SAVE_DELAY;
use crate::router::test_support::{LIVENESS, RouterHarness, config};

/// The command the restored terminal holds.
const HELD: &str = "echo held-42";

/// A saved layout of one workspace with one terminal, whose shell was running [`HELD`].
struct HeldLayout;

impl LayoutStore for HeldLayout {
    fn load(&self) -> Result<SavedLayout, StoreError> {
        Ok(held_layout())
    }

    fn save(&self, _: &SavedLayout) -> Result<(), StoreError> {
        Ok(())
    }
}

/// The layout [`HeldLayout`] loads.
fn held_layout() -> SavedLayout {
    SavedLayout {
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
    }
}

/// Loads `loads`, and sends every layout saved on a channel.
struct SendingLayouts {
    loads: SavedLayout,
    saved: Sender<SavedLayout>,
}

impl LayoutStore for SendingLayouts {
    fn load(&self) -> Result<SavedLayout, StoreError> {
        Ok(self.loads.clone())
    }

    fn save(&self, layout: &SavedLayout) -> Result<(), StoreError> {
        let _ = self.saved.send(layout.clone());
        Ok(())
    }
}

/// A harness whose layouts load `loads`, and the layouts it saves.
fn saving_harness(loads: SavedLayout) -> (RouterHarness, Receiver<SavedLayout>) {
    let (tx, rx) = unbounded();
    let mut cfg = config();
    cfg.layouts = Box::new(SendingLayouts { loads, saved: tx });
    (RouterHarness::new(cfg), rx)
}

/// Terminal `t`'s leaf in `layout`.
fn leaf(layout: &SavedLayout, t: TerminalId) -> Option<SavedTerminal> {
    layout
        .workspaces
        .iter()
        .flat_map(|w| w.tabs.iter().flat_map(|tab| tab.tree.terminals()))
        .find(|l| l.id == Some(t))
        .cloned()
}

/// The next layout saved whose leaf for `t` passes `cond`, waiting at most [`LIVENESS`] for each save.
fn next_save(
    saves: &Receiver<SavedLayout>,
    t: TerminalId,
    cond: impl Fn(&SavedTerminal) -> bool,
) -> SavedLayout {
    loop {
        let layout = saves
            .recv_timeout(LIVENESS)
            .expect("a save within LIVENESS");
        if leaf(&layout, t).is_some_and(|l| cond(&l)) {
            return layout;
        }
    }
}

/// A new tab is saved in the turn that made it, though the clock never passes the save delay (#444); a ratio change
/// after it still waits the delay.
#[test]
fn a_new_tab_is_saved_in_the_turn_that_made_it() {
    let (mut h, saves) = saving_harness(SavedLayout::default());
    let t0 = RouterHarness::at(0);
    h.attach(1, AttachTo::Default);
    let before: Vec<TerminalId> = h.r.terminals.ids().collect();

    h.from(1, ClientMsg::NewTab { cwd_from: None }, t0);

    let new =
        h.r.terminals
            .ids()
            .find(|t| !before.contains(t))
            .expect("the new tab's terminal");
    next_save(&saves, new, |_| true);

    // A split saves at once too; the drag of its ratio then waits the delay.
    h.from(
        1,
        ClientMsg::Split {
            term: new.into(),
            dir: SplitDir::Right,
        },
        t0,
    );
    let other =
        h.r.terminals
            .ids()
            .find(|t| *t != new && !before.contains(t))
            .expect("the split's terminal");
    let ws = h.r.model.workspace_of(new).expect("its workspace");
    let tab =
        h.r.model
            .workspace(ws)
            .and_then(|w| {
                w.tabs
                    .iter()
                    .find(|tab| tab.layout.terminals().contains(&new))
            })
            .map(|tab| tab.id)
            .expect("its tab");
    h.from(
        1,
        ClientMsg::SetRatio {
            tab: tab.into(),
            a: new.into(),
            b: other.into(),
            ratio: 0.3,
        },
        t0,
    );
    assert_eq!(h.r.layouts.deadline(), Some(t0.at + SAVE_DELAY));
}

/// A held command dismissed at the re-run prompt is saved in that turn (#576), so a crash after it does not offer
/// it again.
#[test]
fn a_held_command_taken_is_saved_in_that_turn() {
    let (mut h, saves) = saving_harness(held_layout());
    let t0 = RouterHarness::at(0);
    h.r.restore_layouts();
    h.attach(1, AttachTo::Default);
    let t: TerminalId = h.r.connections.terms_of(WindowId::from(1))[0];
    next_save(&saves, t, |l| l.held.as_deref() == Some(HELD));

    h.from(
        1,
        ClientMsg::AnswerHeld {
            term: t.into(),
            run: false,
        },
        t0,
    );

    next_save(&saves, t, |l| l.held.is_none());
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
