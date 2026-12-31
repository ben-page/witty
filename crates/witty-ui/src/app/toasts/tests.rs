//! The toasts through the real `ClientApp`: what the server's messages show, where, for how long, and what their
//! buttons send. The server's side of Go to Workspace is `witty-server`'s `router/placed_tests`.

use std::time::{Duration, Instant};

use egui::{Event, FullOutput, Id, Rect, Shape};
use witty_protocol::{
    AttachTo, ClientMsg, MAX_WORKSPACES, OverviewRequest, PlacedView, ServerMsg, SplitDir,
    TerminalId, WireName, WirePath, WireToken, WorkspaceId, WorkspaceSummary, WorkspaceTarget,
};

use super::drawn_at;
use crate::app::empty_window::EmptyWindow;
use crate::app::overview_tests::with_overview;
use crate::app::test_support::{AREA, FrameIn, button, shapes, split, term, term_view, window};
use crate::app::{ClientApp, Dialog};
use crate::toast::GO_TO_WORKSPACE;
use crate::token_wait::TOKEN_WAIT;
use crate::upgrade::UPGRADING_WAIT;

/// The workspace a tab went to.
const TO: u64 = 7;

/// A window showing terminals 1 and 2, with auto workspace per repo on, its first frame run.
fn app() -> ClientApp {
    let mut app = ClientApp::for_test();
    crate::chrome::install_fonts(&app.ctx);
    crate::chrome::apply_style(&app.ctx, &app.chrome);
    app.settings.get_mut().workspaces.auto_per_repo = true;
    app.show(split(SplitDir::Right, term(1), term(2)));
    for n in [1, 2] {
        app.add_term(term(n), term_view(80, 24, 0, 0));
    }
    app.settle();
    app
}

/// The server offers to move terminal 1 to repo `name`'s workspace.
fn offer(name: &str) -> ServerMsg {
    ServerMsg::RepoOffer {
        term: term(1),
        repo: WirePath::new("/src/repo/.git").expect("within the cap"),
        repo_name: WireName::cut(name),
    }
}

/// The server says a tab this window moved is in workspace [`TO`], called `name`.
fn moved_to(name: &str, elsewhere: bool) -> ServerMsg {
    ServerMsg::Placed {
        workspace: WorkspaceId::from(TO),
        name: WireName::cut(name),
        what: PlacedView::Moved,
        elsewhere,
    }
}

/// The workspace list entry `id`, shown by a window or not.
fn entry(id: u64, shown: bool) -> WorkspaceSummary {
    WorkspaceSummary {
        id: WorkspaceId::from(id),
        name: WireName::cut(format!("ws-{id}")),
        shown,
        ..WorkspaceSummary::default()
    }
}

fn list(entries: impl IntoIterator<Item = WorkspaceSummary>) -> ServerMsg {
    ServerMsg::Workspaces(witty_protocol::WireVec::cut(entries.into_iter().collect()))
}

/// Whether `text` was drawn.
fn says(out: &FullOutput, text: &str) -> bool {
    shapes(out)
        .iter()
        .any(|s| matches!(s, Shape::Text(t) if t.galley.text() == text))
}

/// A few frames in a window of `screen`: egui lays a new area out unseen first. The last one's output.
fn frames(app: &mut ClientApp, screen: Rect) -> FullOutput {
    for _ in 0..3 {
        app.frame(FrameIn::idle().after(0.2).screen(screen));
    }
    app.frame(FrameIn::idle().after(0.2).screen(screen))
}

/// Clicks the toast button labelled `label`, and what that sent.
fn click(app: &mut ClientApp, label: &str) -> Vec<ClientMsg> {
    let at = button(&frames(app, AREA), label).center();
    app.take_sent();
    app.frame(FrameIn::new(vec![Event::PointerMoved(at)]).after(0.1));
    for pressed in [true, false] {
        let press = crate::test_events::primary(at, pressed);
        app.frame(FrameIn::new(vec![press]).after(0.1));
    }
    app.frame(FrameIn::idle().after(0.1));
    app.take_sent()
}

/// Clicks Go to Workspace, and what that sent once the window has the activation token it asks for.
fn go(app: &mut ClientApp) -> Vec<ClientMsg> {
    let mut sent = click(app, GO_TO_WORKSPACE);
    app.raise.toolkit.answered("tok");
    app.frame(FrameIn::idle().after(0.1));
    sent.extend(app.take_sent());
    sent
}

/// Go to Workspace's message for [`TO`].
fn raise() -> ClientMsg {
    ClientMsg::RaiseWorkspace {
        workspace: WorkspaceId::from(TO),
        activation_token: WireToken::try_new("tok").ok(),
    }
}

/// The `RaiseWorkspace`s in `sent`.
fn raises(mut sent: Vec<ClientMsg>) -> Vec<ClientMsg> {
    sent.retain(|m| matches!(m, ClientMsg::RaiseWorkspace { .. }));
    sent
}

/// Where the area `id` is.
fn area(app: &ClientApp, id: &str) -> Rect {
    let rect = app.ctx.memory(|m| m.area_rect(Id::unique(id)));
    rect.unwrap_or_else(|| panic!("{id} was drawn"))
}

#[test]
fn an_offer_a_move_and_a_notice_are_all_shown() {
    let long = "n".repeat(40);
    let notice = "Reattached brave-otter (2 more detached), and more that takes a line or two";
    for screen in [AREA, window(400.0, 600.0)] {
        for name in ["witty", long.as_str()] {
            let mut app = app();
            for msg in [offer(name), moved_to(name, true), ServerMsg::notice(notice)] {
                app.peer().deliver(msg);
            }
            let out = frames(&mut app, screen);
            let place = format!("{name} in {screen:?}");
            for text in [
                &format!("This terminal is now in {name}"),
                &format!("Moved to {name}, open in another window."),
                GO_TO_WORKSPACE,
                notice,
            ] {
                assert!(says(&out, text), "{place}: {text:?} is not drawn");
            }
            let at = ["witty-repo-toast", "witty-placed-toast", "witty-notice"]
                .map(|id| (id, area(&app, id)));
            for (i, (a, ra)) in at.iter().enumerate() {
                assert!(screen.contains_rect(*ra), "{place}: {a} {ra:?} is cut");
                for (b, rb) in &at[i + 1..] {
                    assert!(
                        !ra.intersects(*rb),
                        "{place}: {a} {ra:?} and {b} {rb:?} overlap"
                    );
                }
            }
            // The older one is nearest the corner.
            assert!(at[0].1.top() > at[1].1.bottom(), "{place}: {at:?}");
        }
    }
}

/// The notice lifted over the toasts comes back down once they are gone, and settled toasts ask for no frame before
/// the first runs out.
#[test]
fn the_notice_moves_only_for_the_toasts() {
    let mut app = app();
    let screen = window(400.0, 600.0);
    app.deliver(ServerMsg::notice("a notice half as wide as the window"));
    frames(&mut app, screen);
    let low = area(&app, "witty-notice");
    app.deliver(moved_to("docs", false));
    let out = frames(&mut app, screen);
    let toast = drawn_at(&app.ctx).expect("the toast");
    assert!(area(&app, "witty-notice").bottom() < toast.top());
    let wait = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    assert!(
        wait > Duration::from_secs(1),
        "asks for a frame in {wait:?}"
    );

    app.toasts = crate::toast::Toasts::default();
    let gone = app.frame(FrameIn::idle().after(0.2).screen(screen));
    let wait = gone.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    assert_eq!(wait, Duration::ZERO, "a frame to lower the notice in");
    app.frame(FrameIn::idle().after(0.2).screen(screen));
    assert_eq!(area(&app, "witty-notice"), low);
}

#[test]
fn go_to_workspace_brings_it() {
    for elsewhere in [false, true] {
        let mut app = with_overview();
        app.deliver(list([entry(TO, elsewhere)]));
        app.deliver(moved_to("docs", elsewhere));
        assert_eq!(raises(go(&mut app)), [raise()], "elsewhere: {elsewhere}");
        assert!(app.overview.is_none(), "the Overview closed");
        assert!(!says(&frames(&mut app, AREA), GO_TO_WORKSPACE));
    }
}

/// The wait for the token is measured on the frames' clock, so a slow machine does not end it early.
#[test]
fn go_to_workspace_goes_without_a_token_once_the_frames_waited() {
    let mut app = with_overview();
    app.deliver(list([entry(TO, false)]));
    app.deliver(moved_to("docs", false));
    let sent = click(&mut app, GO_TO_WORKSPACE);
    assert_eq!(raises(sent), [], "it waits for its token");
    app.frame(FrameIn::idle().after(TOKEN_WAIT.as_secs_f64()));
    let without = ClientMsg::RaiseWorkspace {
        workspace: WorkspaceId::from(TO),
        activation_token: None,
    };
    assert_eq!(raises(app.take_sent()), [without]);
}

/// A window that shows only the Overview: it takes a detached workspace in, and goes with its Overview when another
/// window has the workspace.
#[test]
fn go_to_workspace_from_a_window_with_no_workspace() {
    for elsewhere in [false, true] {
        let mut app = ClientApp::for_test();
        app.empty = EmptyWindow::new(&AttachTo::Overview);
        app.open_overview(OverviewRequest::Show);
        app.settle();
        app.deliver(list([entry(TO, elsewhere)]));
        app.deliver(moved_to("docs", elsewhere));
        assert_eq!(raises(go(&mut app)), [raise()], "elsewhere: {elsewhere}");
        assert!(app.overview.is_some(), "until the workspace comes");
        assert_eq!(app.life.detached(), elsewhere, "the window closes");
    }
}

/// A window with no workspace attaches one at a time: not a second while the server has not answered the first.
#[test]
fn go_to_workspace_waits_for_the_attach_before_it() {
    let mut app = ClientApp::for_test();
    app.empty = EmptyWindow::new(&AttachTo::Overview);
    app.open_overview(OverviewRequest::Show);
    app.settle();
    app.deliver(list([entry(TO, false), entry(8, false)]));
    app.deliver(moved_to("docs", false));
    app.attach_here(AttachTo::Workspace(WorkspaceId::from(8)));
    assert_eq!(raises(go(&mut app)), []);
    assert!(!app.life.detached(), "the window stays for the attach");
}

#[test]
fn the_offers_button_moves_the_terminal() {
    let mut app = app();
    app.deliver(offer("witty"));
    app.deliver(moved_to("docs", false));
    let sent = click(&mut app, "Move to witty workspace");
    let moves = ClientMsg::MoveTerminalToWorkspace {
        term: TerminalId::from(1),
        to: WorkspaceTarget::Repo,
    };
    assert_eq!(sent, [moves]);
    let out = frames(&mut app, AREA);
    assert!(!says(&out, "This terminal is now in witty"));
    assert!(says(&out, "Moved to docs."), "the other one stays");
}

/// The offer's button says where its terminal goes as the list is now.
#[test]
fn the_offer_names_the_workspace_it_goes_to() {
    let mut app = app();
    app.deliver(offer("witty"));
    assert!(says(&frames(&mut app, AREA), "Move to witty workspace"));
    let taken = WorkspaceSummary {
        name: WireName::cut("witty"),
        ..entry(2, true)
    };
    app.deliver(list([taken.clone()]));
    assert!(says(
        &frames(&mut app, AREA),
        "Move to a new witty workspace"
    ));
    let own = |name: &str| WorkspaceSummary {
        name: WireName::cut(name),
        repo: WirePath::new("/src/repo/.git"),
        ..entry(3, false)
    };
    for name in ["witty-2", "release prep"] {
        app.deliver(list([taken.clone(), own(name)]));
        let label = format!("Move to {name} workspace");
        assert!(says(&frames(&mut app, AREA), &label), "{label}");
    }
    // Offered with the list at hand.
    app.deliver(offer("witty"));
    assert!(says(
        &frames(&mut app, AREA),
        "Move to release prep workspace"
    ));
}

/// The texts of the toasts drawn at `now`, after the passes egui needs.
fn drawn(app: &mut ClientApp, now: Instant) -> Vec<&'static str> {
    let mut out = FullOutput::default();
    for _ in 0..2 {
        let time = app.ctx.input(|i| i.time) + 0.2;
        out = app.pass_in(AREA, time, Vec::new(), |app, _| app.draw_toasts(now));
    }
    ["This terminal is now in witty", "Moved to docs."]
        .into_iter()
        .filter(|text| says(&out, text))
        .collect()
}

/// The offer and the message, both shown at `t0`.
fn both(app: &mut ClientApp, t0: Instant) {
    app.toasts
        .offer(term(1), "/src/repo/.git", "witty", &[], t0, true);
    let to = WorkspaceId::from(TO);
    app.toasts
        .placed(to, "docs", PlacedView::Moved, false, &[], t0);
}

/// Puts something over the window, or takes it away.
type Cover = fn(&mut ClientApp);

#[test]
fn a_dialog_hides_the_toasts_and_stops_their_time() {
    let both_texts = ["This terminal is now in witty", "Moved to docs."];
    let covers: [(&str, Cover, Cover); 3] = [
        (
            "a dialog",
            |app| {
                let text = String::new();
                assert!(app.open_dialog(Dialog::NewWorkspace {
                    text,
                    folder: Box::default()
                }));
            },
            ClientApp::close_dialog,
        ),
        (
            "a close's question",
            |app| app.close_asks(witty_protocol::CloseTarget::Terminal(term(1)), true, false),
            ClientApp::close_dialog,
        ),
        (
            "an upgrade's overlay",
            |app| app.deliver(ServerMsg::Upgrading),
            |app| app.leave_silent_upgrade(Instant::now() + UPGRADING_WAIT),
        ),
    ];
    for (what, cover, uncover) in covers {
        let mut app = app();
        let t0 = Instant::now();
        let at = |s: f32| t0 + Duration::from_secs_f32(s);
        both(&mut app, t0);
        assert_eq!(drawn(&mut app, at(6.9)), both_texts, "{what}");
        cover(&mut app);
        assert_eq!(drawn(&mut app, at(7.0)), [""; 0], "{what}: drawn over it");
        assert_eq!(drawn(&mut app, at(67.0)), [""; 0], "{what}: drawn over it");
        uncover(&mut app);
        assert_eq!(drawn(&mut app, at(67.0)), both_texts, "{what}: gone");
        assert_eq!(
            app.toasts.remaining(at(67.0)),
            Some(Duration::from_secs(1)),
            "{what}"
        );
        assert_eq!(drawn(&mut app, at(67.9)), both_texts, "{what}");
        assert_eq!(drawn(&mut app, at(68.0)), [""; 0], "{what}: past its time");
    }
}

#[test]
fn turning_auto_off_takes_the_offer_away() {
    let mut app = app();
    let on = app.settings.get().clone();
    app.on_settings_loaded(on.clone(), &[]);
    let t0 = Instant::now();
    both(&mut app, t0);
    app.on_settings_loaded(on.clone(), &[]);
    assert_eq!(drawn(&mut app, t0).len(), 2, "a reload with it still on");
    let mut off = on;
    off.workspaces.auto_per_repo = false;
    app.on_settings_loaded(off, &[]);
    assert_eq!(drawn(&mut app, t0), ["Moved to docs."]);
}

/// The server's list stops at its cap, so it need not have the workspace a tab went to.
#[test]
fn a_move_is_told_though_the_list_was_cut() {
    let mut app = app();
    let full = || {
        let ids = 100..100 + MAX_WORKSPACES as u64;
        list(ids.map(|id| entry(id, false)))
    };
    app.deliver(full());
    app.deliver(moved_to("docs", false));
    app.deliver(full());
    assert!(says(&frames(&mut app, AREA), "Moved to docs."));
    assert_eq!(raises(go(&mut app)), [raise()]);
}

#[test]
fn the_message_goes_once_its_workspace_is_here() {
    let here = || {
        let mut ws = split(SplitDir::Right, term(1), term(2));
        ws.id = WorkspaceId::from(TO);
        ServerMsg::Workspace(ws)
    };
    let told = |app: &mut ClientApp| says(&frames(app, AREA), "Moved to docs.");

    // The window shows it.
    let mut app = self::app();
    app.deliver(moved_to("docs", false));
    assert!(told(&mut app));
    app.deliver(here());
    assert!(!told(&mut app), "this window shows it");
    // Its view came first: the writer sends the latest view in an earlier one's place.
    app.deliver(moved_to("docs", false));
    assert!(!told(&mut app), "this window shows it already");

    // It ended: a list that had it no longer does. The list that names a new workspace may come after the message.
    for listed_first in [true, false] {
        let mut app = self::app();
        if listed_first {
            app.deliver(list([entry(1, true), entry(TO, false)]));
        } else {
            app.deliver(list([entry(1, true)]));
        }
        app.deliver(moved_to("docs", false));
        if !listed_first {
            app.deliver(list([entry(1, true), entry(TO, false)]));
        }
        assert!(told(&mut app), "listed first: {listed_first}");
        app.deliver(list([entry(1, true)]));
        assert!(!told(&mut app), "listed first: {listed_first}: it is gone");
    }
}

#[test]
fn a_new_connection_forgets_the_toasts() {
    let mut app = app();
    let t0 = Instant::now();
    both(&mut app, t0);
    app.reconnect();
    assert_eq!(drawn(&mut app, t0), [""; 0]);
}
