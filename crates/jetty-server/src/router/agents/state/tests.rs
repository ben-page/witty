//! [`Agents`] on its own: a terminal's end purges it, and consent requests asked of a window are held again when it
//! goes; plus the delivery of an event sent before the router's first turn.

use super::*;
use jetty_core::ActivityKey;
use parking_lot::Mutex;

/// Records the commands sent to the host.
#[derive(Default)]
struct Recorder(Mutex<Vec<AgentCmd>>);

impl AgentService for Recorder {
    fn send(&self, cmd: AgentCmd) {
        self.0.lock().push(cmd);
    }

    fn launch_plan(&self, _: &AdapterId, _: &LaunchRequest) -> Option<LaunchPlan> {
        None
    }
}

impl Recorder {
    fn take(&self) -> Vec<AgentCmd> {
        std::mem::take(&mut *self.0.lock())
    }
}

#[test]
fn forget_ends_once_and_purges_the_terminal() {
    let host = Arc::new(Recorder::default());
    let mut a = Agents::new(Arc::clone(&host) as Arc<dyn AgentService>, None);
    let (t, other) = (TerminalId::from(1), TerminalId::from(2));
    a.started(t, None, None);
    let ev = ActivityEvent::CommandStarted {
        key: ActivityKey::new("k").expect("key"),
        command: "make".into(),
        at_unix_ms: None,
    };
    assert_eq!(a.apply_activity(t, vec![ev]).len(), 1);
    a.hold(
        t,
        AdapterId::new("claude-code").expect("adapter id"),
        ConsentView::default(),
    );
    a.hold(other, AdapterId::generic(), ConsentView::default());
    a.foreground(t, Some(7), false);
    a.status_app(t, Some("demo"));
    assert_eq!(host.take().len(), 3, "started, foreground, app");

    a.forget(t);
    a.forget(t);
    // #634: its held consent request is dropped, and the host told once.
    assert_eq!(
        host.take(),
        [
            AgentCmd::TerminalEnded { terminal: t },
            AgentCmd::ConsentDropped {
                adapter: AdapterId::new("claude-code").expect("adapter id"),
            },
        ]
    );
    assert_eq!(a.snapshot(t), [], "its activity log is gone");
    assert!(!a.reset_activity(t));
    assert_eq!(a.take_held(t), [], "its held consent is gone");
    assert_eq!(a.take_held(other).len(), 1, "another terminal's stays");
    // The samples went too: the same values count as new again.
    a.foreground(t, Some(7), false);
    a.status_app(t, Some("demo"));
    assert_eq!(host.take().len(), 2);
    // Never started: never told it ended.
    a.forget(other);
    assert_eq!(host.take(), []);
}

/// A request asked of a window is kept until answered; when that window
/// goes it is held again, once per adapter, unless its terminal ended.
#[test]
fn an_asked_request_is_held_again_when_its_window_goes() {
    let mut a = Agents::new(Arc::new(NoAgents), None);
    let (t, u) = (TerminalId::from(1), TerminalId::from(2));
    let (w1, w2) = (WindowId::from(1), WindowId::from(2));
    let claude = AdapterId::new("claude-code").expect("adapter id");
    let view = |path: &str| ConsentView {
        path: WireText::cut(path),
        ..ConsentView::default()
    };

    a.ask(w1, t, claude.clone(), view("old"));
    // A newer request for the same adapter replaces it, held or asked.
    a.ask(w1, t, claude.clone(), view("new"));
    a.ask(w2, u, AdapterId::generic(), view("other"));
    assert_eq!(a.take_held(t), [], "asked, not held");
    assert_eq!(a.window_gone(w1), [t]);
    assert_eq!(a.window_gone(w1), [], "moved once");
    assert_eq!(a.take_held(t), [(claude.clone(), view("new"))]);
    assert_eq!(a.take_held(u), [], "window 2's stays asked");

    // An answer drops every copy for its adapter.
    a.ask(w1, t, claude.clone(), view("again"));
    a.answered(&claude);
    assert_eq!(a.window_gone(w1), []);
    a.hold(t, claude.clone(), view("held"));
    a.answered(&claude);
    assert_eq!(a.take_held(t), []);

    // Holding replaces an asked copy too: at most one per adapter.
    a.ask(w1, t, claude.clone(), view("asked"));
    a.hold(u, claude.clone(), view("held"));
    assert_eq!(a.window_gone(w1), []);
    assert_eq!(a.take_held(u), [(claude, view("held"))]);

    // A terminal's end keeps the requests asked for it open in their window;
    // that window going drops them instead of holding them again.
    a.forget(u);
    assert_eq!(a.window_gone(w2), []);
    assert_eq!(a.take_held(u), []);
}

/// #386: an event the agent host sends once its sink exists, before the
/// router's first turn, waits in the inbox and the router handles it.
/// The harness handles the attach before it drains the inbox, so the
/// notice's broadcast has a window to show it; in production a notice
/// queued before any window attaches reaches no window. What this proves
/// is the delivery to the router, not the notice's audience.
#[test]
fn an_event_sent_before_the_routers_first_turn_is_delivered() {
    use jetty_protocol::{AttachTo, ServerMsg};

    use crate::ServerConfig;
    use crate::router::test_support::RouterHarness;

    let cfg = ServerConfig::for_tests();
    cfg.inbox
        .agent_events()
        .event(AgentEvent::Notice("early".to_owned()));
    let mut h = RouterHarness::new(cfg);
    h.attach(1, AttachTo::Default);
    let sent = h.sent(1);
    assert!(
        sent.contains(&ServerMsg::notice("early")),
        "the early notice reached the window: {sent:?}"
    );
}
