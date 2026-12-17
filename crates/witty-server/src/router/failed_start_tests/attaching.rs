//! What a window reads when starting a terminal has something to say (its shell fell back to another, or it could not
//! start) while the window attaches, or before any window did. It shows only its newest notice, so all of it is one.

use std::sync::Arc;

use witty_core::{SavedLayout, WindowId};
use witty_protocol::CrashProtectionOffView::KeeperLost;
use witty_protocol::{AttachTo, ClientMsg, ClientPrefs, WindowModeView, WireText};
use witty_term::ports::EmulatorSettings;

use super::notice::notices;
use super::restore::{saved, workspace};
use super::{Disk, GONE, NeverStarts, attach, config_on, turn};
use crate::LiveSettings;
use crate::client::Inbox;
use crate::router::test_support::router_of;
use crate::router::{Router, RouterMsg, Wake};

const TRAY: AttachTo = AttachTo::Tray { launch_token: None };
const NEW: AttachTo = AttachTo::NewWorkspace {
    cwd_from: None,
    name: None,
};
const HINT: &str = "No tray here.";
const NOTHING: [&str; 0] = [];

/// A router that loads `layout`, with the shell `sh` and the fallback shells `zsh`, then `bash`.
fn router_on(layout: SavedLayout) -> (Router, Arc<NeverStarts>) {
    let (mut cfg, _saves) = config_on(Disk {
        sessions: Vec::new(),
        layout,
    });
    let spawner = NeverStarts::new();
    cfg.spawner = spawner.clone();
    cfg.settings.shell = vec!["sh".into()];
    cfg.settings.fallback_shells = vec![vec!["zsh".into()], vec!["bash".into()]];
    (router_of(cfg), spawner)
}

/// The notices a window was sent since the last call, each line on a start cut to what it is about: `sh to zsh` for a
/// shell that fell back, `no terminal` for a start that failed.
fn read(inbox: &Inbox) -> Vec<String> {
    let short = |line: &str| {
        if line.starts_with("Could not start a terminal: ") {
            return "no terminal".to_owned();
        }
        let fell_back = line
            .strip_prefix("Could not start the shell ")
            .and_then(|l| l.strip_suffix(" instead. Check the `shell` setting in config.toml."))
            .and_then(|l| Some((l.split_once(" (")?.0, l.rsplit_once("; using ")?.1)));
        fell_back.map_or_else(|| line.to_owned(), |(bad, used)| format!("{bad} to {used}"))
    };
    notices(inbox)
        .iter()
        .map(|n| n.split('\n').map(short).collect::<Vec<_>>().join("\n"))
        .collect()
}

/// Window `w` sends `msg`, in one turn.
fn from(r: &mut Router, w: u64, msg: ClientMsg) {
    turn(r, Wake::Msg(RouterMsg::FromClient(WindowId::from(w), msg)));
}

/// Empty window `w` chooses a new workspace.
fn choose_new(r: &mut Router, w: u64) {
    let to = NEW;
    from(r, w, ClientMsg::SwitchWorkspace { to, launch: None });
}

/// A router with one workspace, detached, whose shells all fail from now on.
fn one_detached_and_no_shell() -> Router {
    let (mut r, spawner) = router_on(SavedLayout::default());
    let _ = attach(&mut r, 1, AttachTo::Default);
    from(&mut r, 1, ClientMsg::Detach);
    for shell in ["sh", "zsh", "bash"] {
        spawner.inner.refuse(shell);
    }
    r
}

#[test]
fn a_shell_that_falls_back_is_a_line_of_the_attach_notice() {
    for to in [AttachTo::Default, NEW] {
        let (mut r, spawner) = router_on(SavedLayout::default());
        spawner.inner.refuse("sh");
        r.desktop_services(false, true, Some(WireText::cut(HINT)));

        let window = attach(&mut r, 1, to.clone());

        assert_eq!(read(&window), ["sh to zsh\nNo tray here."], "{to:?}");
    }
}

/// An empty window that then shows a new workspace. It is told at once what comes while it is open, so what is held is
/// put there directly.
#[test]
fn an_empty_window_that_chooses_a_new_workspace_reads_it_in_one() {
    let (mut r, spawner) = router_on(SavedLayout::default());
    let window = attach(&mut r, 1, AttachTo::Overview);
    spawner.inner.refuse("sh");
    r.connections.hold_hint(HINT.to_owned());

    choose_new(&mut r, 1);

    assert_eq!(read(&window), ["sh to zsh\nNo tray here."]);
}

/// The windows open before are told alone and at once. So is the one that attached, of a start after its attach.
#[test]
fn every_open_window_is_told_once_that_a_shell_fell_back() {
    let (mut r, spawner) = router_on(SavedLayout::default());
    let window = attach(&mut r, 1, AttachTo::Default);
    let empty = attach(&mut r, 2, AttachTo::Overview);
    let tray = attach(&mut r, 3, TRAY);
    spawner.inner.refuse("sh");

    let attaching = attach(&mut r, 4, NEW);

    assert_eq!(read(&window), ["sh to zsh"], "the window");
    assert_eq!(read(&empty), ["sh to zsh"], "the empty window");
    assert_eq!(read(&attaching), ["sh to zsh"], "the one attaching");

    spawner.inner.refuse("zsh");
    from(&mut r, 4, ClientMsg::NewTab { cwd_from: None });

    assert_eq!(read(&window), ["zsh to bash"], "the window");
    assert_eq!(read(&empty), ["zsh to bash"], "the empty window");
    assert_eq!(read(&attaching), ["zsh to bash"], "the one that attached");
    assert_eq!(read(&tray), NOTHING, "the tray");
    let later = attach(&mut r, 5, AttachTo::Default);
    assert_eq!(read(&later), NOTHING, "a later window");
}

/// With a workspace or empty; neither the tray before it nor the window after it is told.
#[test]
fn the_first_window_after_a_restore_is_told_once_that_the_shell_fell_back() {
    for first in [AttachTo::Default, AttachTo::Overview] {
        let (mut r, spawner) = router_on(SavedLayout {
            workspaces: vec![workspace("w", vec![saved("a", "/w")], None)],
        });
        spawner.inner.refuse("sh");
        r.restore_layouts();

        let tray = attach(&mut r, 1, TRAY);
        let window = attach(&mut r, 2, first.clone());
        let later = attach(&mut r, 3, AttachTo::Default);

        assert_eq!(read(&window), ["sh to zsh"], "{first:?}");
        assert_eq!(read(&tray), NOTHING, "the tray");
        assert_eq!(read(&later), NOTHING, "a later window");
    }
}

/// The terminals that could not start are counted in one line, not told one by one.
#[test]
fn the_lines_of_an_attach_notice_keep_their_order() {
    let (mut r, spawner) = router_on(SavedLayout {
        workspaces: vec![
            workspace("older", vec![saved("a", "/w")], None),
            workspace("newest", vec![saved("b", "/w"), saved("c", GONE)], None),
        ],
    });
    spawner.inner.refuse("sh");
    r.restore_layouts();
    r.desktop_services(false, true, Some(WireText::cut(HINT)));
    r.crash_protection_ends(KeeperLost);

    let window = attach(&mut r, 1, AttachTo::Default);

    let crash_protection = KeeperLost.lines().join(" ");
    assert_eq!(
        read(&window),
        [format!(
            "Reattached newest (1 more detached)\n\
             sh to zsh\n\
             1 terminal could not start again and is in Recently Closed.\n\
             No tray here.\n\
             {crash_protection}"
        )]
    );
}

/// The new workspace ends with its only terminal, and a window that switches shows the detached one instead.
#[test]
fn a_window_that_outlives_its_failed_start_reads_why_in_its_attach_notice() {
    let mut r = one_detached_and_no_shell();
    let window = attach(&mut r, 2, AttachTo::Overview);
    let prefs = ClientPrefs {
        window_mode: WindowModeView::Switcher,
        ..ClientPrefs::default()
    };
    from(&mut r, 2, ClientMsg::SetPrefs(prefs));
    r.connections.hold_hint(HINT.to_owned());

    choose_new(&mut r, 2);

    assert!(
        r.connections.workspace_of(WindowId::from(2)).is_some(),
        "the window is open"
    );
    assert_eq!(read(&window), ["no terminal\nNo tray here."]);
}

/// A window in window mode closes with the workspace that could not start, before it can show anything: with no other
/// window open, the next one reads why.
#[test]
fn a_window_closed_by_its_failed_start_leaves_why_for_the_next() {
    let mut r = one_detached_and_no_shell();
    r.desktop_services(false, true, Some(WireText::cut(HINT)));

    let closed = attach(&mut r, 2, NEW);
    let next = attach(&mut r, 3, AttachTo::Default);
    let later = attach(&mut r, 4, AttachTo::Overview);

    assert_eq!(read(&closed), NOTHING, "the window that closed");
    assert_eq!(read(&next), ["no terminal\nNo tray here."], "the next");
    assert_eq!(read(&later), NOTHING, "a later window");
}

/// Each attempt names its own terminal, so the lines differ: only the newest is kept.
#[test]
fn several_failed_attaches_leave_one_line_for_the_next_window() {
    let mut r = one_detached_and_no_shell();
    let _ = attach(&mut r, 2, NEW);
    let _ = attach(&mut r, 3, NEW);

    let next = attach(&mut r, 4, AttachTo::Default);

    assert_eq!(read(&next), ["no terminal"]);
}

/// Its shell starts, so it is not told that a terminal could not start.
#[test]
fn a_failed_start_is_forgotten_once_a_terminal_starts() {
    let mut r = one_detached_and_no_shell();
    let _ = attach(&mut r, 2, NEW);
    r.terminals.set_shells(
        vec!["fish".into()],
        Vec::new(),
        EmulatorSettings::default(),
        false,
    );

    let next = attach(&mut r, 3, NEW);

    assert_eq!(read(&next), NOTHING);
}

/// The `shell` setting fixed, and one still broken: that one falls back again, and is said once.
#[test]
fn a_settings_reload_forgets_that_the_shell_fell_back() {
    for (shell, expected) in [("fish", &[][..]), ("sh", &["sh to zsh"])] {
        let (mut r, spawner) = router_on(SavedLayout {
            workspaces: vec![workspace("w", vec![saved("a", "/w")], None)],
        });
        spawner.inner.refuse("sh");
        r.restore_layouts();
        let mut settings = LiveSettings::new(vec![shell.into()]);
        settings.fallback_shells = vec![vec!["zsh".into()]];
        turn(&mut r, Wake::Live(settings));

        let window = attach(&mut r, 1, NEW);

        assert_eq!(read(&window), expected, "{shell}");
    }
}

/// As the shell that fell back: the settings it was started with are gone.
#[test]
fn a_settings_reload_forgets_a_failed_start() {
    let mut r = one_detached_and_no_shell();
    let _ = attach(&mut r, 2, NEW);
    turn(&mut r, Wake::Live(LiveSettings::new(vec!["fish".into()])));

    let next = attach(&mut r, 3, AttachTo::Default);

    assert_eq!(read(&next), NOTHING);
}

#[test]
fn a_failed_start_the_open_windows_were_told_of_is_not_held() {
    let mut r = one_detached_and_no_shell();
    let open = attach(&mut r, 2, AttachTo::Overview);

    let _ = attach(&mut r, 3, NEW);
    let next = attach(&mut r, 4, AttachTo::Default);

    assert_eq!(read(&open), ["no terminal"], "the window open before");
    assert_eq!(read(&next), NOTHING, "the next");
}
