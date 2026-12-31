//! Attach, input, detach/reattach and workspace views over a real socket.
//! Most run on scripted terminals; a real shell stays where the test is about
//! one: the tty's echo, a signal to a foreground program, and the one end to
//! end check of the folder only the OS (`/proc`) sees.

mod common;

use common::{
    PROGRAM, TestServer, active_terms, attach, canonical_tempdir, cwd_of, leaves, print_and_wait,
    script, type_reaches,
};
use witty_protocol::{
    ClientMsg, LayoutNode, Pos, PosRange, ServerMsg, SplitDir, TabId, TerminalId,
};

/// The `Sync` id the view count reads to: above every id `TestClient::sync` uses.
const COUNTING_SYNC: u64 = 1 << 40;

/// 60 numbered lines, `L100` to `L159`: more than a screen.
fn sixty_lines() -> Vec<u8> {
    (100..160)
        .flat_map(|n| format!("L{n}\r\n").into_bytes())
        .collect()
}

/// A generated name: two lowercase words joined by a dash.
fn is_generated(name: &str) -> bool {
    name.split_once('-').is_some_and(|(a, b)| {
        [a, b]
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_lowercase()))
    })
}

#[test]
fn attach_gets_workspace_and_full_update() {
    let (server, _spawner) = TestServer::scripted();
    let mut c = server.connect();
    let ws = c.wait_workspace(|w| w.tabs.len() == 1);
    assert!(is_generated(&ws.name), "{}", ws.name);
    assert_eq!(ws.active_tab, 0);
    let t = active_terms(&ws);
    assert_eq!(t.len(), 1);
    let (_, u) = c.wait_update(t[0], |_| true);
    assert!(u.full, "the first update of a newly shown terminal is full");
    assert_eq!((u.cols, u.rows), (80, 24));
    assert_eq!(u.changed.len(), 24);
    c.wait_until("closed sessions", |c| c.closed.is_some());
}

#[test]
fn input_is_echoed() {
    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    // The typed line shows `$((6*7))`; only the shell's output shows 42.
    c.type_str(t, "echo $((6*7))\n");
    c.wait_screen(t, "42");
}

#[test]
fn detach_and_reattach_keeps_terminals_running() {
    let (server, spawner) = TestServer::scripted();
    let (mut c1, t) = attach(&server);
    let ws1 = c1.workspace.clone().expect("workspace");
    print_and_wait(&mut c1, &spawner, t, "ok2");
    c1.send(&ClientMsg::Detach);
    c1.wait_eof();

    let mut c2 = server.connect();
    let ws2 = c2.wait_workspace(|w| !w.tabs.is_empty());
    assert_eq!(ws2.id, ws1.id, "reattached to the detached workspace");
    assert_eq!(active_terms(&ws2), vec![t]);
    // The same terminal: its screen, and input reaches its program.
    c2.wait_screen(t, "ok2");
    type_reaches(&mut c2, &spawner, t, "echo again\n");
}

#[test]
fn second_client_gets_separate_workspace() {
    let (server, spawner) = TestServer::scripted();
    let (mut c1, t1) = attach(&server);
    let (mut c2, t2) = attach(&server);
    let w1 = c1.workspace.clone().expect("ws1");
    let w2 = c2.workspace.clone().expect("ws2");
    assert_ne!(w1.id, w2.id);
    assert!(is_generated(&w1.name), "{}", w1.name);
    assert!(is_generated(&w2.name), "{}", w2.name);
    assert_ne!(w1.name, w2.name);
    assert_ne!(t1, t2);
    // Each client sees only its own terminal.
    print_and_wait(&mut c1, &spawner, t1, "one1");
    print_and_wait(&mut c2, &spawner, t2, "two2");
    // An update of t2 due to c1 would come before this later one of t1.
    print_and_wait(&mut c1, &spawner, t1, " again1");
    assert_eq!(c1.screen_text(t2), "");
}

#[test]
fn new_tab_split_close_reflected_in_workspace_view() {
    let (server, _spawner) = TestServer::scripted();
    let (mut c, _) = attach(&server);

    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    assert_eq!(ws.active_tab, 1, "a new tab becomes active");
    let t2 = leaves(&ws.tabs[1])[0];

    c.send(&ClientMsg::Split {
        term: TerminalId::from(t2),
        dir: SplitDir::Right,
    });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2 && leaves(&w.tabs[1]).len() == 2);
    assert!(matches!(
        ws.tabs[1].nodes()[0],
        LayoutNode::Split {
            dir: SplitDir::Right,
            ..
        }
    ));
    let new = leaves(&ws.tabs[1])[1];
    assert_eq!(
        ws.tabs[1].focused().expect("terminal tab").0,
        new,
        "the new pane takes focus"
    );

    c.send(&ClientMsg::CloseTerminal {
        term: TerminalId::from(new),
    });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2 && leaves(&w.tabs[1]).len() == 1);
    assert_eq!(leaves(&ws.tabs[1]), vec![t2]);

    let tab: TabId = ws.tabs[1].id;
    c.send(&ClientMsg::CloseTab { tab });
    let ws = c.wait_workspace(|w| w.tabs.len() == 1);
    assert_eq!(ws.active_tab, 0);
}

#[test]
fn title_and_cwd_propagate() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, t) = attach(&server);
    let (_dir, path) = canonical_tempdir();
    script(&spawner, t)
        .output(format!("\x1b]7;file://localhost{path}\x07\x1b]2;jt-42\x07").as_bytes());
    c.wait_workspace(|w| w.tabs[0].title == "jt-42");

    // The cwd reported by OSC 7 is inherited by a new tab.
    c.send(&ClientMsg::NewTab {
        cwd_from: Some(TerminalId::from(t)),
    });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let t2 = leaves(&ws.tabs[1])[0];
    assert_eq!(cwd_of(&spawner, t2).as_deref(), Some(path.as_str()));
    c.sync();
    assert!(c.notices.is_empty(), "unexpected notices: {:?}", c.notices);
}

#[test]
fn switching_tab_sends_full_update_for_newly_visible_terminals() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, t1) = attach(&server);
    print_and_wait(&mut c, &spawner, t1, "first2");
    c.send(&ClientMsg::NewTab { cwd_from: None });
    c.wait_workspace(|w| w.tabs.len() == 2 && w.active_tab == 1);

    // t1 is hidden and idle: its emulator has no damage, yet showing it again
    // must resend every row.
    let first_tab = c.workspace.as_ref().expect("view").tabs[0].id;
    c.send(&ClientMsg::SelectTab { tab: first_tab });
    let (_, u) = c.wait_update(t1, |_| true);
    assert!(u.full);
    assert_eq!(u.changed.len(), usize::from(u.rows));
    assert!(c.screen_text(t1).contains("first2"));
}

#[test]
fn foreground_busy_reported_on_change() {
    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    c.wait_until("initial busy state", |c| c.busy.get(&t) == Some(&false));
    c.type_str(t, "sleep 30\n");
    c.wait_until("busy", |c| c.busy.get(&t) == Some(&true));
    c.type_str(t, "\x03");
    c.wait_until("idle again", |c| c.busy.get(&t) == Some(&false));
}

#[test]
fn busy_reported_for_background_tabs() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, t1) = attach(&server);
    c.wait_until("initial busy state", |c| c.busy.get(&t1) == Some(&false));
    c.send(&ClientMsg::NewTab { cwd_from: None });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2 && w.active_tab == 1);
    assert!(
        !active_terms(&ws).contains(&t1),
        "t1 is in a background tab"
    );
    // A program starts in the background tab: closing that tab must ask.
    script(&spawner, t1).set_foreground(Some(PROGRAM));
    c.wait_until("background busy", |c| c.busy.get(&t1) == Some(&true));

    // A reattached window learns about every tab, not just the active one.
    c.send(&ClientMsg::Detach);
    c.wait_eof();
    let mut c2 = server.connect();
    c2.wait_workspace(|w| w.tabs.len() == 2);
    c2.wait_until("busy on attach", |c| c.busy.get(&t1) == Some(&true));
}

fn root_ratio(ws: &witty_protocol::WorkspaceView) -> Option<f32> {
    match ws.tabs.first()?.nodes().first()? {
        LayoutNode::Split { ratio, .. } => Some(*ratio),
        LayoutNode::Leaf(_) => None,
    }
}

#[test]
fn set_ratio_persists_across_reattach() {
    let (server, _spawner) = TestServer::scripted();
    let (mut c, t1) = attach(&server);
    c.send(&ClientMsg::Split {
        term: TerminalId::from(t1),
        dir: SplitDir::Right,
    });
    let ws = c.wait_workspace(|w| leaves(&w.tabs[0]).len() == 2);
    let t2 = leaves(&ws.tabs[0])[1];
    c.send(&ClientMsg::SetRatio {
        tab: ws.tabs[0].id,
        a: TerminalId::from(t1),
        b: TerminalId::from(t2),
        ratio: 0.3,
    });
    c.wait_workspace(|w| root_ratio(w).is_some_and(|r| (r - 0.3).abs() < 1e-6));

    c.send(&ClientMsg::Detach);
    c.wait_eof();
    let mut c2 = server.connect();
    let ws2 = c2.wait_workspace(|w| !w.tabs.is_empty());
    let r = root_ratio(&ws2).expect("still split");
    assert!((r - 0.3).abs() < 1e-6, "ratio after reattach: {r}");
}

#[test]
fn select_text_returns_the_text() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, t) = attach(&server);
    print_and_wait(&mut c, &spawner, t, "sel25");
    let last = c.screen_rows(t).len() - 1;
    let range = PosRange::new(common::pos(&c, t, 0, 0), common::pos(&c, t, last, 79));
    assert!(common::select_range(&mut c, t, range).contains("sel25"));
}

#[test]
fn copy_after_scrolling_returns_the_selected_text() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, t) = attach(&server);
    let term = TerminalId::from(t);
    // 60 numbered lines push the earlier ones into history. One output:
    // the update that shows the last line shows the final screen.
    script(&spawner, t).output(&sixty_lines());
    c.wait_screen(t, "L159");

    c.send(&ClientMsg::Scroll { term, delta: 10 });
    c.wait_update(t, |u| u.viewport_offset == 10);
    let top = c.screen_rows(t)[0].trim_end().to_owned();
    assert!(
        top.starts_with('L'),
        "viewport top after scrolling: {top:?}"
    );

    // Viewport row 0 while scrolled back.
    let range = PosRange::new(common::pos(&c, t, 0, 0), common::pos(&c, t, 0, 79));
    let select =
        |c: &mut common::TestClient| common::select_range(c, t, range).trim_end().to_owned();
    assert_eq!(select(&mut c), top, "copied while scrolled back");
    // The same positions name the same text after returning to the bottom.
    c.send(&ClientMsg::ScrollToBottom { term });
    c.wait_update(t, |u| u.viewport_offset == 0);
    assert_eq!(select(&mut c), top, "copied at the live screen");
}

#[test]
fn scroll_to_offset_sets_an_absolute_viewport_clamped_to_history() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, t) = attach(&server);
    let term = TerminalId::from(t);
    // 60 numbered lines push the earlier ones into history. One output:
    // the update that shows the last line shows the final screen.
    script(&spawner, t).output(&sixty_lines());
    c.wait_screen(t, "L159");

    c.send(&ClientMsg::ScrollToOffset { term, offset: 10 });
    c.wait_update(t, |u| u.viewport_offset == 10);
    // Absolute: a smaller offset moves toward the live screen.
    c.send(&ClientMsg::ScrollToOffset { term, offset: 4 });
    c.wait_update(t, |u| u.viewport_offset == 4);
    // Past the history clamps to it.
    c.send(&ClientMsg::ScrollToOffset {
        term,
        offset: u32::MAX,
    });
    let (_, u) = c.wait_update(t, |u| u.viewport_offset > 4);
    assert_eq!(u.viewport_offset, u.history, "clamped to the history");
    // Zero is the live screen.
    c.send(&ClientMsg::ScrollToOffset { term, offset: 0 });
    c.wait_update(t, |u| u.viewport_offset == 0);
}

#[test]
fn selecting_in_a_terminal_that_is_not_the_clients_answers_empty() {
    let (server, _spawner) = TestServer::scripted();
    let (mut c, _) = attach(&server);
    c.selected = None;
    c.send(&ClientMsg::SelectRange {
        term: TerminalId::from(9999),
        range: PosRange::new(Pos::default(), Pos::default()),
        block: false,
    });
    c.wait_until("an answer", |c| c.selected.is_some());
    assert_eq!(c.selected.as_deref(), Some(""));
}

/// How many workspace views reach `c` up to the answer of a `Sync` sent now:
/// every view the router queued for `c` before it handled that `Sync`.
fn views_through_a_sync(c: &mut common::TestClient) -> usize {
    c.send(&ClientMsg::Sync { id: COUNTING_SYNC });
    let mut views = 0;
    c.wait_for("the counting Synced", |_, m| {
        views += usize::from(matches!(m, ServerMsg::Workspace(_)));
        matches!(m, ServerMsg::Synced { id } if *id == COUNTING_SYNC)
    });
    views
}

#[test]
fn title_spam_from_a_pane_that_names_no_tab_sends_no_views_of_its_own() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, t1) = attach(&server);
    c.send(&ClientMsg::Split {
        term: TerminalId::from(t1),
        dir: SplitDir::Right,
    });
    let ws = c.wait_workspace(|w| leaves(&w.tabs[0]).len() == 2);
    let t2 = leaves(&ws.tabs[0])[1];
    assert_eq!(
        ws.tabs[0].focused().expect("terminal tab").0,
        t2,
        "the new pane takes focus"
    );
    c.sync();

    // t1 is the first pane, so t2's titles cannot change any tab title, focused
    // as it is. The titles reached the router before the `Sync`, so every view
    // they caused comes before its answer. The poll, which carries them for the
    // tab's tooltip, may fall in between.
    let spam: Vec<u8> = (0..50)
        .flat_map(|i| format!("\x1b]0;spam{i}\x07").into_bytes())
        .collect();
    script(&spawner, t2).output(&spam);
    let views = views_through_a_sync(&mut c);
    assert!(views <= 1, "{views} workspace views sent for 50 titles");

    // The first pane's title still reaches the tab, and the last of the others' its pane.
    script(&spawner, t1).output(b"\x1b]0;first42\x07");
    c.wait_workspace(|w| {
        let second = w.terminals.iter().find(|v| v.id.0 == t2);
        w.tabs[0].title == "first42" && second.is_some_and(|v| v.title == "spam49")
    });
}

/// The one end-to-end check of the folder the OS reports (`/proc`): a real
/// shell's `cd`, and real shells started there. The router's handling of that
/// folder is checked on scripted terminals below (`set_cwd`).
#[test]
fn folder_from_the_os_names_tabs_and_is_inherited_and_recorded() {
    let server = TestServer::start();
    let (mut c, t) = attach(&server);
    let (_d, dir) = canonical_tempdir();
    let name = dir.rsplit('/').next().expect("folder name").to_owned();
    // `sh` reports no folder (no OSC 7) and sets no title: the server reads
    // the folder from the OS, and the tab is named after it.
    c.type_str(t, &format!("cd {dir}\n"));
    c.wait_workspace(|w| w.tabs[0].title == name);

    // A split of it starts there.
    c.send(&ClientMsg::Split {
        term: TerminalId::from(t),
        dir: SplitDir::Down,
    });
    let ws = c.wait_workspace(|w| leaves(&w.tabs[0]).len() == 2);
    let split = leaves(&ws.tabs[0])[1];
    c.type_str(split, "pwd\n");
    c.wait_screen(split, &dir);

    // So does a new tab opened from it.
    c.send(&ClientMsg::NewTab {
        cwd_from: Some(TerminalId::from(t)),
    });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let tab2 = active_terms(&ws)[0];
    assert_eq!(ws.tabs[1].title, name, "named after the inherited folder");
    c.type_str(tab2, "pwd\n");
    c.wait_screen(tab2, &dir);

    // Closing it records the folder for Recently closed.
    c.send(&ClientMsg::CloseTerminal {
        term: TerminalId::from(t),
    });
    c.wait_until("the closed session's folder", |c| {
        c.closed
            .as_ref()
            .and_then(|l| l.first())
            .is_some_and(|s| s.cwd.as_deref() == Some(dir.as_str()))
    });
}

#[test]
fn cd_without_osc7_retitles_a_tab_started_in_a_folder() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, t) = attach(&server);
    let (_d, dir) = canonical_tempdir();
    let name = dir.rsplit('/').next().expect("folder name").to_owned();
    // The shell reports no folder (no OSC 7): the OS's is the script's.
    script(&spawner, t).set_cwd(Some(dir.clone()));
    c.wait_workspace(|w| w.tabs[0].title == name);

    // The new tab starts in `dir`; its shell then reports no folder of its own.
    c.send(&ClientMsg::NewTab {
        cwd_from: Some(TerminalId::from(t)),
    });
    let ws = c.wait_workspace(|w| w.tabs.len() == 2);
    let tab2 = active_terms(&ws)[0];
    c.wait_workspace(|w| w.tabs[1].title == name);
    script(&spawner, tab2).set_cwd(Some("/tmp".to_owned()));
    c.wait_workspace(|w| w.tabs[1].title == "tmp");
}

#[test]
fn shell_exiting_on_its_own_records_its_last_folder() {
    let (server, spawner) = TestServer::scripted();
    let (mut c, t) = attach(&server);
    let (_d, dir) = canonical_tempdir();
    let name = dir.rsplit('/').next().expect("folder name").to_owned();
    // The shell reports no folder (no OSC 7): the OS's is the script's.
    script(&spawner, t).set_cwd(Some(dir.clone()));
    c.wait_workspace(|w| w.tabs[0].title == name);
    // A second tab keeps the window open when the first shell ends.
    c.send(&ClientMsg::NewTab { cwd_from: None });
    c.wait_workspace(|w| w.tabs.len() == 2);
    // An ended terminal reports no folder, as `/proc` has none for an exited
    // shell: the server records the last one it saw.
    script(&spawner, t).exit(Some(0));
    c.wait_until("the exited shell's last folder", |c| {
        c.closed
            .as_ref()
            .and_then(|l| l.first())
            .is_some_and(|s| s.cwd.as_deref() == Some(dir.as_str()))
    });
}

/// A selection over the limit is answered empty with a notice, and a later
/// request is still answered: the window is not dropped (the session writes
/// the answer, never queued, so it cannot put the window over its budget).
/// The limit is a small test one: a real 63 MiB selection needs gigabytes of
/// cells.
#[test]
fn select_all_over_the_frame_cap_keeps_the_window_connected() {
    const LIMIT: usize = 4096;
    let (server, spawner) = TestServer::scripted_with(|cfg| {
        cfg.selection_limit = LIMIT;
        cfg.queue_budget = witty_server::QueueBudget {
            bytes: LIMIT,
            msgs: 4096,
        };
    });
    let (mut c, t) = attach(&server);
    // 100 lines of 100 columns: over the limit once selected whole. One
    // output: the update that shows its end shows the final screen.
    let lines: Vec<u8> = (0..100)
        .flat_map(|i| format!("{i:0100}\r\n").into_bytes())
        .chain(*b"done2")
        .collect();
    script(&spawner, t).output(&lines);
    c.wait_screen(t, "done2");

    // From the oldest line held to the end of the last row.
    let last = c.screen_rows(t).len() - 1;
    let whole = PosRange::new(c.oldest[&t], common::pos(&c, t, last, 79));
    assert_eq!(
        common::select_range(&mut c, t, whole),
        "",
        "over the limit: empty"
    );
    c.wait_until("notice", |c| {
        c.notices
            .iter()
            .any(|n| n == "The selection is larger than 63 MiB and was not copied.")
    });

    // Still connected, and a small selection is still answered in full.
    let small = PosRange::new(common::pos(&c, t, 0, 0), common::pos(&c, t, 0, 9));
    common::select_range(&mut c, t, small);
}
