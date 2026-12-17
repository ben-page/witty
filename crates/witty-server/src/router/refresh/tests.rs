//! A window's streamed terminals as its queue takes them: a `Show` counts against the budget like a message.

use witty_core::WindowId;
use witty_protocol::{AttachTo, ClientMsg};

use crate::router::test_support::RouterHarness;
use crate::{QueueBudget, ServerConfig};

/// A window with two tabs that stops reading, then switches tabs: each switch queues a `Show`, the queue refuses
/// one once the window's backlog is over its budget, and the router lets the window go.
#[test]
fn a_window_whose_queue_refuses_a_show_is_dropped() {
    let mut cfg = ServerConfig::for_tests();
    cfg.queue_budget = QueueBudget {
        bytes: usize::MAX,
        msgs: 2,
    };
    let mut h = RouterHarness::new(cfg);
    let now = RouterHarness::at(0);
    h.attach(1, AttachTo::Default);
    // Attaching queues three counted items (a `Show`, the activity list, the needs-you count): more than the
    // budget, so they are taken first. From here on nothing is taken.
    let _ = h.sent(1);
    h.from(1, ClientMsg::NewTab { cwd_from: None }, now);
    let _ = h.sent(1);
    let ws =
        h.r.connections
            .workspace_of(WindowId::from(1))
            .expect("window 1 shows a workspace");
    let tabs: Vec<_> =
        h.r.model
            .workspace(ws)
            .expect("window 1's workspace")
            .tabs
            .iter()
            .map(|t| t.id)
            .collect();
    assert_eq!(tabs.len(), 2, "two tabs");
    assert_eq!(h.cuts(1), 0, "cut before any switch");
    for i in 0..8 {
        if h.cuts(1) == 1 {
            break;
        }
        let tab = tabs[i % 2];
        h.from(1, ClientMsg::SelectTab { tab: tab.into() }, now);
    }
    assert_eq!(h.cuts(1), 1, "the window was not let go once");
}
