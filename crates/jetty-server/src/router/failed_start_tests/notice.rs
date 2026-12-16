//! The first window after a restore is told how many of its terminals went to Recently closed because they could not
//! start again or be taken over.

use jetty_core::{RECENTLY_CLOSED_CAP, SavedLayout, SavedTerminal, SavedWorkspace, TerminalId};
use jetty_protocol::{AttachTo, ServerMsg, WireText};

use super::restore::{saved, workspace};
use super::{Disk, GONE, NeverStarts, attach, config_on, told};
use crate::client::Inbox;
use crate::router::Router;
use crate::router::test_support::{orphan_keeper_ending, router_of};

/// A router that restored `workspaces`: what is in [`GONE`] never starts, the keeper hands over terminal 5 (which
/// cannot be taken over) when `orphan`, and it reports terminal 6 ended during the restart.
fn restored(workspaces: Vec<SavedWorkspace>, orphan: bool) -> Router {
    let (mut cfg, _saves) = config_on(Disk {
        sessions: Vec::new(),
        layout: SavedLayout { workspaces },
    });
    let spawner = NeverStarts::new();
    spawner.inner.refuse_adoption(TerminalId::from(5));
    cfg.spawner = spawner;
    let orphans: &[u64] = if orphan { &[5] } else { &[] };
    orphan_keeper_ending(&mut cfg, orphans, &[(6, Some(0))]);
    let mut r = router_of(cfg);
    r.take_orphans();
    r.restore_layouts();
    r
}

/// The notices a window was sent since the last call.
pub(super) fn notices(inbox: &Inbox) -> Vec<String> {
    let text = |m| match m {
        ServerMsg::Notice { text } => Some(text.to_string()),
        _ => None,
    };
    told(inbox).into_iter().filter_map(text).collect()
}

/// [`saved`], as terminal `id`.
fn saved_as(id: u64, cwd: &str) -> SavedTerminal {
    SavedTerminal {
        id: Some(TerminalId::from(id)),
        ..saved("by id", cwd)
    }
}

/// With a workspace or empty; neither the tray before it nor the window after it is told.
#[test]
fn the_first_window_is_told_once_which_terminals_could_not_start() {
    let one = "1 terminal could not start again and is in Recently Closed.";
    let three = "3 terminals could not start again and are in Recently Closed.";
    for (tabs, scratch, orphan, expected) in [
        (vec![saved("a", GONE)], None, false, one),
        // Another that starts, and one that ended during the restart, which is in the list for that.
        (
            vec![saved("a", GONE), saved("b", "/w"), saved_as(6, "/w")],
            None,
            false,
            one,
        ),
        // A take-over that fails, and a scratch terminal that its workspace ends.
        (
            vec![saved("a", GONE), saved_as(5, "/w")],
            Some(saved("scratch", GONE)),
            true,
            three,
        ),
    ] {
        for first in [AttachTo::Default, AttachTo::Overview] {
            let mut r = restored(vec![workspace("w", tabs.clone(), scratch.clone())], orphan);
            let tray = attach(&mut r, 1, AttachTo::Tray { launch_token: None });
            let window = attach(&mut r, 2, first.clone());
            let later = attach(&mut r, 3, AttachTo::Default);

            assert_eq!(notices(&window), [expected], "{first:?}");
            assert_eq!(notices(&tray), Vec::<String>::new(), "the tray");
            assert_eq!(notices(&later), Vec::<String>::new(), "a later window");
        }
    }
}

#[test]
fn no_window_is_told_when_every_terminal_started() {
    let tabs = vec![saved("a", "/w"), saved_as(6, "/w")];
    let mut r = restored(vec![workspace("w", tabs, None)], false);
    assert_eq!(r.model.recently_closed().len(), 1, "the one that ended");

    let window = attach(&mut r, 1, AttachTo::Default);

    assert_eq!(notices(&window), Vec::<String>::new());
}

#[test]
fn no_more_are_named_than_the_list_keeps() {
    let lost = |_| workspace("lost", vec![saved("a", GONE)], None);
    let mut r = restored((0..=RECENTLY_CLOSED_CAP).map(lost).collect(), false);

    let window = attach(&mut r, 1, AttachTo::Default);

    let expected = format!(
        "{RECENTLY_CLOSED_CAP} terminals could not start again and are in Recently Closed."
    );
    assert_eq!(notices(&window), [expected]);
}

/// A window shows only its newest notice, so all it has to say on attach is one: that it reattached one workspace of
/// several, the restore's, and the tray's hint held for it.
#[test]
fn the_first_window_reads_all_its_notices_in_one() {
    let mut r = restored(
        vec![
            workspace("lost", vec![saved("a", GONE)], None),
            workspace("older", vec![saved("b", "/w")], None),
            workspace("newest", vec![saved("c", "/w")], None),
        ],
        false,
    );
    r.desktop_services(false, true, Some(WireText::cut("No tray here.")));

    let window = attach(&mut r, 1, AttachTo::Default);

    assert_eq!(
        notices(&window),
        ["Reattached newest (1 more detached)\n\
          1 terminal could not start again and is in Recently Closed.\n\
          No tray here."]
    );
}
