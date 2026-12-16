//! A terminal's context answers, at a fake `now`: an answer is asked for by the terminal's output (a folder change,
//! OSC 7, a prompt), so a run of changed answers costs one view and one Overview now and one each at the interval's
//! end, like the output's own views; an answer that changes nothing sends nothing.

use jetty_core::{
    Branch, ContextAnswer, ContextFolder, ContextKey, GitContext, RepoId, TerminalContext,
    TerminalId, WindowId,
};
use jetty_protocol::{AttachTo, BranchView, ClientMsg, ServerMsg};

use super::{PACE, W, at, two_tabs};
use crate::ServerConfig;
use crate::router::RouterMsg;
use crate::router::test_support::RouterHarness;

/// The tray helper's connection, in the test that has one.
const TRAY: u64 = 2;

/// A context in one repo, on `branch`.
fn on_branch(branch: &str) -> TerminalContext {
    TerminalContext {
        git: Some(GitContext {
            repo: RepoId::new("/src/repo/.git".to_owned()),
            repo_name: "repo".to_owned(),
            worktree: Some("/src/repo".to_owned()),
            branch: Branch::Named(branch.to_owned()),
        }),
    }
}

/// Terminal `t` is asked about in the repo, if it was not yet, and the context service answers with `ctx`; the router's
/// turn runs at `at(ms)`.
fn answer(h: &mut RouterHarness, t: TerminalId, ctx: TerminalContext, ms: u64) {
    let folder = ContextFolder::as_given("/src/repo".to_owned());
    h.r.context.locate(t, folder.clone());
    let answer = ContextAnswer {
        key: ContextKey::Terminal(t),
        folder,
        ctx,
    };
    h.msg(RouterMsg::Context(answer), at(ms));
}

/// Terminal `t`'s branch on the wire, as a view shows it.
fn branch_of(terminals: &[jetty_protocol::TerminalView], t: TerminalId) -> Option<String> {
    let t = jetty_protocol::TerminalId::from(t.get());
    let ctx = terminals.iter().find(|v| v.id == t)?.context.as_ref()?;
    match &ctx.branch {
        BranchView::Named(name) => Some(name.as_str().to_owned()),
        BranchView::Detached(_) | BranchView::Unknown => None,
    }
}

/// For each workspace view among `sent`, in order, terminal `t`'s branch in it.
fn view_branches(sent: &[ServerMsg], t: TerminalId) -> Vec<Option<String>> {
    sent.iter()
        .filter_map(|m| match m {
            ServerMsg::Workspace(v) => Some(branch_of(&v.terminals, t)),
            _ => None,
        })
        .collect()
}

/// For each Overview among `sent`, in order, terminal `t`'s branch in it.
fn overview_branches(sent: &[ServerMsg], t: TerminalId) -> Vec<Option<String>> {
    sent.iter()
        .filter_map(|m| match m {
            ServerMsg::Overview(v) => {
                let views: Vec<jetty_protocol::TerminalView> = v
                    .workspaces
                    .iter()
                    .flat_map(|w| w.tabs.iter().flat_map(|tab| tab.terminals.iter()))
                    .map(|o| o.view.clone())
                    .collect();
                Some(branch_of(&views, t))
            }
            _ => None,
        })
        .collect()
}

/// How many messages among `sent` match `pick`.
fn count(sent: &[ServerMsg], pick: fn(&ServerMsg) -> bool) -> usize {
    sent.iter().filter(|m| pick(m)).count()
}

fn is_view(m: &ServerMsg) -> bool {
    matches!(m, ServerMsg::Workspace(_))
}

fn is_overview(m: &ServerMsg) -> bool {
    matches!(m, ServerMsg::Overview(_))
}

/// Two changed answers for the shown, focused terminal inside one interval: the first goes at once, in a view and an
/// Overview; the second waits for the interval's end, which sends one of each with the latest context.
#[test]
fn a_run_of_context_answers_sends_one_view_now_and_the_last_at_the_interval_end() {
    let (mut h, t, _) = two_tabs();
    h.from(W, ClientMsg::SubscribeOverview { on: true }, at(0));
    let _ = h.sent(W);

    answer(&mut h, t, on_branch("a"), 1);
    let sent = h.sent(W);
    assert_eq!(
        view_branches(&sent, t),
        [Some("a".to_owned())],
        "the first answer's view"
    );
    assert_eq!(
        overview_branches(&sent, t),
        [Some("a".to_owned())],
        "the first answer's Overview"
    );

    answer(&mut h, t, on_branch("b"), 2);
    let sent = h.sent(W);
    assert_eq!(count(&sent, is_view), 0, "views inside the interval");
    assert_eq!(
        count(&sent, is_overview),
        0,
        "Overviews inside the interval"
    );
    assert_eq!(
        h.r.next_wake(h.next_poll),
        at(1 + PACE).at,
        "the router does not wake for the last answer"
    );

    h.tick(at(1 + PACE));
    let sent = h.sent(W);
    assert_eq!(
        view_branches(&sent, t),
        [Some("b".to_owned())],
        "the interval's end: views"
    );
    assert_eq!(
        overview_branches(&sent, t),
        [Some("b".to_owned())],
        "the interval's end: Overviews"
    );
    h.tick(at(1 + 2 * PACE));
    assert!(h.sent(W).is_empty(), "a duplicate after the flush");
}

/// No window shows the terminal's workspace, so its answers send no view, but they still reach the Overview: the
/// first at once, the second at the interval's end.
#[test]
fn a_context_answer_for_an_unshown_workspace_still_publishes_the_overview() {
    let mut h = RouterHarness::new(ServerConfig::for_tests());
    h.attach(W, AttachTo::Default);
    let t = h.r.connections.terms_of(WindowId::from(W))[0];
    h.attach(TRAY, AttachTo::Tray { launch_token: None });
    h.from(W, ClientMsg::Detach, at(0));
    let _ = h.sent(TRAY);

    answer(&mut h, t, on_branch("a"), 1);
    assert_eq!(
        overview_branches(&h.sent(TRAY), t),
        [Some("a".to_owned())],
        "the first answer"
    );

    answer(&mut h, t, on_branch("b"), 2);
    assert_eq!(
        count(&h.sent(TRAY), is_overview),
        0,
        "the second answer waits"
    );

    h.tick(at(1 + PACE));
    assert_eq!(
        overview_branches(&h.sent(TRAY), t),
        [Some("b".to_owned())],
        "the interval's end"
    );
}

/// An answer equal to the terminal's stored context changes nothing and sends nothing, then or at the interval's end.
#[test]
fn a_context_answer_that_changes_nothing_sends_nothing() {
    let (mut h, t, _) = two_tabs();
    h.from(W, ClientMsg::SubscribeOverview { on: true }, at(0));
    answer(&mut h, t, on_branch("a"), 1);
    let _ = h.sent(W);

    answer(&mut h, t, on_branch("a"), 1 + PACE + 1);
    h.tick(at(1 + 2 * PACE + 2));
    let sent = h.sent(W);
    assert_eq!(count(&sent, is_view), 0, "views for an unchanged answer");
    assert_eq!(
        count(&sent, is_overview),
        0,
        "Overviews for an unchanged answer"
    );
}
