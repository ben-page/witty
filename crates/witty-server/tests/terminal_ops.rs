//! Scrolls and resizes while another thread holds the terminal's lock, as its PTY reader does for each parse: each waits
//! on the session of the window that asked. The router goes on, and so does every other window.
#![allow(clippy::expect_used)]

mod common;

use common::locking::{Locking, open_tab};
use common::{
    ClientOptions, LIVENESS, TestClient, active_terms, attach, pos, scratch_of, script,
    type_reaches, written,
};
use witty_protocol::{AttachTo, ClientMsg, Pos, PosRange, ServerMsg, TerminalId};
use witty_server::QueueBudget;
use witty_term::TermState;
use witty_term::ports::SharedTerm;

/// A size no terminal here starts at.
const BIG: (u16, u16) = (100, 40);

fn resize(t: u64) -> ClientMsg {
    ClientMsg::Resize {
        term: TerminalId::from(t),
        cols: BIG.0,
        rows: BIG.1,
        cell_px: None,
    }
}

fn size(state: &SharedTerm) -> (u16, u16) {
    state.with(|s| s.size())
}

fn offset(state: &SharedTerm) -> u32 {
    state.with(|s| s.viewport_offset())
}

/// Prints sixty numbered lines on `c`'s terminal `t`, more than its screen holds, and scrolls 7 rows back.
fn scrolled_back(f: &Locking, c: &mut TestClient, t: u64) {
    let lines: Vec<u8> = (100..160)
        .flat_map(|n| format!("L{n}\r\n").into_bytes())
        .collect();
    script(&f.spawner, t).output(&lines);
    c.wait_screen(t, "L159");
    c.send(&ClientMsg::ScrollToOffset {
        term: TerminalId::from(t),
        offset: 7,
    });
    c.wait_update(t, |u| u.viewport_offset == 7);
}

/// What a terminal of [`scrolled_back`] is like once a command was applied, and not before.
type Applied = fn(&TermState) -> bool;

/// Every command that waits for terminal `t`'s lock. `oldest` is the first position the terminal holds.
fn locking_commands(t: u64, oldest: Pos) -> [(ClientMsg, Applied); 5] {
    let term = TerminalId::from(t);
    [
        (resize(t), |s| s.size() == BIG),
        (ClientMsg::Scroll { term, delta: 3 }, |s| {
            s.viewport_offset() == 10
        }),
        (ClientMsg::ScrollToBottom { term }, |s| {
            s.viewport_offset() == 0
        }),
        (ClientMsg::ScrollTo { term, at: oldest }, |s| {
            s.viewport_offset() == s.history()
        }),
        (ClientMsg::ScrollToOffset { term, offset: 20 }, |s| {
            s.viewport_offset() == 20
        }),
    ]
}

#[test]
fn router_stays_responsive_while_a_terminal_lock_is_held() {
    for n in 0..5 {
        let f = Locking::start();
        let (mut a, t) = attach(&f.server);
        let (mut b, other) = attach(&f.server);
        scrolled_back(&f, &mut a, t);
        let (command, applied) = locking_commands(t, a.oldest[&t])[n].clone();
        let state = f.state(t);

        let guard = state.try_lock_for(LIVENESS).expect("the terminal is free");
        a.send(&command);
        open_tab(&mut a);
        b.type_str(other, "echo b\n");
        b.send(&resize(other));
        open_tab(&mut b);
        b.sync();
        let to_other = written(&f.spawner, other);
        let other_size = size(&f.state(other));
        let early = applied(&guard);
        drop(guard);
        a.sync();

        assert_eq!(to_other, "echo b\n", "{command:?}");
        assert_eq!(other_size, BIG, "{command:?}");
        assert!(!early, "{command:?} was applied under another's lock");
        assert!(state.with(|s| applied(s)), "{command:?} was not applied");
    }
}

#[test]
fn a_selection_after_a_scroll_reads_its_text() {
    let f = Locking::start();
    let (mut c, t) = attach(&f.server);
    scrolled_back(&f, &mut c, t);
    let top = c.screen_rows(t)[0].trim_end().to_owned();
    assert!(top.starts_with('L'), "the top row: {top:?}");
    let range = PosRange::new(pos(&c, t, 0, 0), pos(&c, t, 0, 79));
    let term = TerminalId::from(t);
    let state = f.state(t);

    let guard = state.try_lock_for(LIVENESS).expect("the terminal is free");
    c.send(&ClientMsg::Scroll { term, delta: 3 });
    c.send(&ClientMsg::SelectRange {
        term,
        range,
        block: false,
    });
    c.send(&ClientMsg::Sync { id: 9 });
    open_tab(&mut c);
    let early = (c.selected.clone(), c.synced.clone());
    drop(guard);
    c.wait_until("the text", |c| c.selected.is_some());
    let synced = c.synced.clone();
    c.wait_until("Synced", |c| !c.synced.is_empty());

    assert_eq!(early, (None, vec![]), "answered while locked");
    assert_eq!(c.selected.as_deref().map(str::trim_end), Some(top.as_str()));
    assert_eq!(synced, [0; 0], "Synced before the text");
    assert_eq!((c.synced.as_slice(), offset(&state)), (&[9][..], 10));
}

#[test]
fn resize_of_a_background_terminal_applies() {
    let f = Locking::start();
    let (mut a, t) = attach(&f.server);
    a.send(&ClientMsg::ToggleScratch);
    a.wait_workspace(|w| scratch_of(w).is_some_and(|(_, shown)| shown));
    a.send(&ClientMsg::ToggleScratch);
    let ws = a.wait_workspace(|w| scratch_of(w).is_some_and(|(_, shown)| !shown));
    let (scratch, _) = scratch_of(&ws).expect("a scratch terminal");
    open_tab(&mut a);
    for background in [t, scratch] {
        a.send(&resize(background));
        a.sync();
        assert_eq!(size(&f.state(background)), BIG, "terminal {background}");
    }

    // Another window previews one that its own window does not show.
    let third = {
        a.send(&ClientMsg::NewTab { cwd_from: None });
        let ws = a.wait_workspace(|w| w.tabs.len() == 3);
        active_terms(&ws)[0]
    };
    a.send(&ClientMsg::SelectTab {
        tab: a.workspace.as_ref().expect("a workspace").tabs[0].id,
    });
    a.wait_workspace(|w| w.active_tab == 0);
    let (mut b, _) = attach(&f.server);
    b.send(&ClientMsg::SubscribeOverview { on: true });
    b.send(&ClientMsg::Preview {
        term: Some(TerminalId::from(third)),
    });
    b.wait_until("the preview", |c| c.size_of(third).is_some());
    a.send(&resize(third));
    let (_, update) = b.wait_update(third, |u| (u.cols, u.rows) == BIG);
    assert!(update.full, "{update:?}");
    assert_eq!(update.changed.len(), usize::from(BIG.1));
}

#[test]
fn command_after_terminal_exit_is_harmless() {
    for closed_by_the_window in [true, false] {
        let f = Locking::start();
        let (mut c, t) = attach(&f.server);
        let state = f.state(t);
        let before = size(&state);

        let guard = state.try_lock_for(LIVENESS).expect("the terminal is free");
        c.send(&resize(t));
        // The router has handed the resize over once it shows the new tab.
        open_tab(&mut c);
        if closed_by_the_window {
            c.send(&ClientMsg::CloseTerminal {
                term: TerminalId::from(t),
            });
        } else {
            script(&f.spawner, t).exit(Some(0));
        }
        let ws = c.wait_workspace(|w| w.tabs.len() == 1);
        drop(guard);
        c.sync();

        let left = active_terms(&ws)[0];
        assert_ne!(left, t);
        assert_eq!(size(&state), before, "resized after its end");
        assert_eq!(c.notices, [""; 0]);
        type_reaches(&mut c, &f.spawner, left, "echo alive\n");
    }
}

#[test]
fn a_close_while_an_op_waits_ends_the_window() {
    let f = Locking::start();
    let (mut c, t) = attach(&f.server);
    scrolled_back(&f, &mut c, t);
    let term = TerminalId::from(t);
    let state = f.state(t);

    let guard = state.try_lock_for(LIVENESS).expect("the terminal is free");
    c.send(&ClientMsg::Scroll { term, delta: 3 });
    c.send(&ClientMsg::Sync { id: 9 });
    c.send(&ClientMsg::CloseTerminal { term });
    c.wait_for("WindowClosed", |_, m| matches!(m, ServerMsg::WindowClosed));
    let synced = c.synced.clone();
    drop(guard);

    assert_eq!(synced, [9], "answered before the last message");
    assert_eq!(offset(&state), 7, "scrolled after the close");
}

/// A tab goes back and forth between two windows while its terminal is locked. Each time the window that gives it has a
/// resize waiting by then, and the window that takes it sends one. Whichever session is first once the lock is let go,
/// the size is the one the window that has the tab sent.
#[test]
fn terminal_op_after_tab_moved_is_harmless() {
    /// Which of the two sessions gets the lock first is chance, so a wrong answer needs a few tries to show.
    const MOVES: u16 = 10;
    let f = Locking::start_with(|cfg| cfg.intervals.drop_claim = LIVENESS);
    let (mut gives, t) = attach(&f.server);
    let tab = gives.workspace.as_ref().expect("a workspace").tabs[0].id;
    open_tab(&mut gives);
    let (mut takes, _) = attach(&f.server);
    let state = f.state(t);
    let resize_to = |cols| ClientMsg::Resize {
        term: TerminalId::from(t),
        cols,
        rows: 30,
        cell_px: None,
    };
    for n in 0..MOVES {
        let (late, current) = (100 + 2 * n, 101 + 2 * n);
        let guard = state.try_lock_for(LIVENESS).expect("the terminal is free");
        gives.send(&resize_to(late));
        gives.send(&ClientMsg::DropTabOutside { tab });
        takes.wait_until("the offer", |c| c.offers.contains(&tab.0));
        takes.offers.clear();
        takes.send(&ClientMsg::ClaimDroppedTab { tab, index: None });
        takes.send(&resize_to(current));
        // This view comes after the resize, so its session has that waiting.
        gives.wait_workspace(|w| w.tabs.iter().all(|x| x.id != tab));
        takes.wait_workspace(|w| w.tabs.iter().any(|x| x.id == tab));
        drop(guard);
        gives.sync();
        takes.sync();
        assert_eq!(size(&state), (current, 30), "move {n}");
        std::mem::swap(&mut gives, &mut takes);
    }
}

/// A window that floods scrolls of a locked terminal is dropped once they are over its budget, as one that floods
/// queries is (`a_window_flooding_queries_without_reading_is_dropped`): each is counted until it is done.
#[test]
fn terminal_ops_count_against_the_queue_budget() {
    let f = Locking::start_with(|cfg| {
        cfg.queue_budget = QueueBudget {
            bytes: 1024 * 1024,
            msgs: 64,
        };
    });
    let (mut b, b_term) = attach(&f.server);
    let x = f.server.connect_with(ClientOptions {
        read: false,
        attach: AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        },
        ..ClientOptions::default()
    });
    let view = x.workspace.as_ref().expect("a workspace");
    let (ws, t) = (view.id, active_terms(view)[0]);
    let state = f.state(t);

    let guard = state.try_lock_for(LIVENESS).expect("the terminal is free");
    for _ in 0..20_000 {
        let scroll = ClientMsg::Scroll {
            term: TerminalId::from(t),
            delta: 1,
        };
        if x.try_send(&scroll).is_err() {
            break; // already dropped
        }
    }
    b.wait_until("the window flooding scrolls dropped", |c| {
        c.workspaces
            .as_ref()
            .is_some_and(|l| l.iter().any(|s| s.id == ws && !s.shown))
    });
    drop(guard);
    // Another window still works.
    type_reaches(&mut b, &f.spawner, b_term, "echo alive\n");
}

/// A new font size can keep the cell count. The program is told of the new pixels in band, once.
#[test]
fn new_cell_pixels_reach_a_program_that_reads_its_size_in_band() {
    let f = Locking::start();
    let (mut c, t) = attach(&f.server);
    let resize_with = |cell_px| ClientMsg::Resize {
        term: TerminalId::from(t),
        cols: BIG.0,
        rows: BIG.1,
        cell_px,
    };
    c.send(&resize_with(None));
    c.sync();
    let program = script(&f.spawner, t);
    program.output(b"\x1b[?2048h");
    assert_eq!(program.take_replies(), b"\x1b[48;40;100;0;0t");
    for cell_px in [Some((9, 18)), Some((9, 18)), None] {
        c.send(&resize_with(cell_px));
    }
    c.sync();
    assert_eq!(program.take_replies(), b"\x1b[48;40;100;720;900t");
}
