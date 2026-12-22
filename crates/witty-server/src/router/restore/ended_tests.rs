//! A restore whose terminals the keeper reported ended during the restart (#439), seen from the router: what it
//! records, and what the router does next when nothing is left, which the integration tests cannot stop to read.

use witty_core::{
    LayoutStore, SavedLayout, SavedPane, SavedTab, SavedTerminal, SavedWorkspace, StoreError,
    TerminalId,
};
use witty_protocol::AttachTo;

use crate::router::Turn;
use crate::router::Wake;
use crate::router::test_support::{RouterHarness, config, orphan_keeper_ending};

/// Loads one workspace of one tab: terminal 5 in `/w`, its shell running `make`.
struct MakeLayout;

impl LayoutStore for MakeLayout {
    fn load(&self) -> Result<SavedLayout, StoreError> {
        Ok(SavedLayout {
            workspaces: vec![SavedWorkspace {
                id: None,
                name: "build".into(),
                renamed: true,
                directory: None,
                repo: None,
                tabs: vec![SavedTab {
                    layers: Vec::new(),
                    id: None,
                    content: witty_core::TabContent::Terminals {
                        layout: SavedPane::Leaf(SavedTerminal {
                            id: Some(TerminalId::from(5)),
                            cwd: Some("/w".into()),
                            title: "five".into(),
                            running: Some("make".into()),
                            ..SavedTerminal::default()
                        }),
                        focused: 0,
                    },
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

/// Every saved terminal ended during the restart: the restore records it in Recently closed and starts nothing, and
/// the model's `ServerMayExit` does not end the server before any window came (it was started for one); the first
/// window gets a fresh workspace, under a new id.
#[test]
fn a_restore_whose_every_terminal_ended_starts_nothing_and_serves_the_first_window() {
    let mut cfg = config();
    cfg.layouts = Box::new(MakeLayout);
    let calls = orphan_keeper_ending(&mut cfg, &[], &[(5, Some(3))]);
    let mut h = RouterHarness::new(cfg);

    h.r.take_orphans();
    h.r.restore_layouts();

    assert_eq!(h.r.model.workspaces().count(), 0, "a workspace came back");
    assert!(h.r.terminals.is_empty(), "a terminal is held");
    assert!(h.specs().is_empty(), "a shell was started");
    assert_eq!(calls.all(), Vec::new(), "the keeper was asked something");
    let closed: Vec<(Option<String>, String)> =
        h.r.model
            .recently_closed()
            .iter()
            .map(|r| (r.cwd.clone(), r.title.clone()))
            .collect();
    assert_eq!(closed, [(Some("/w".to_owned()), "five".to_owned())]);

    let now = RouterHarness::at(1);
    let turn = h.r.turn(Wake::Timeout, now, &mut None, &mut h.next_poll);
    assert!(matches!(turn, Turn::Continue), "the server ended");

    h.attach(1, AttachTo::Default);
    let specs = h.specs();
    assert_eq!(specs.len(), 1, "one fresh shell for the window");
    assert_ne!(specs[0].0, TerminalId::from(5), "the ended id was reused");
}
