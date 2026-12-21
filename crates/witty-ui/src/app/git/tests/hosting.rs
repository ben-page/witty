//! Adversarial UI tests for Git hosting: on-demand discovery, 4th top-level nav row,
//! narrow/compact responsiveness, typed `<host>/<owner>/<repo>` delete guard, PR checkout
//! (branch & new worktree), offline/revoked local continuity, and browser URL host pinning.

use super::*;
use crate::app::test_support::{shapes, tabs};
use witty_protocol::hosting::{
    AccountIdView, AccountStateView, AccountView, CapabilitiesView, DeleteReviewView,
    HostedRepoView, HostingAnswer, HostingErrorKind, HostingErrorView, HostingQuery, ItemStateView,
    MatchedRemoteView, ProviderKindView, ProviderSummaryView, PullRequestView, VisibilityView,
};
use witty_protocol::{WireName, WireVec};

fn path(p: &str) -> WirePath {
    WirePath::new(p).expect("fits")
}

fn github_account() -> AccountIdView {
    AccountIdView {
        provider: ProviderKindView::GitHub,
        host: WireText::cut("github.com"),
        login: WireText::cut("alice"),
    }
}

fn open_approved_git_tab() -> ClientApp {
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = tabs(&[(3, 1)], 0);
    let mut git = tab(9);
    git.title = WireName::cut("Git · repo");
    ws.tabs.try_push(git).expect("room");
    ws.active_tab = 1;
    app.show(ws);
    let s = GitSnapshot {
        root: path("/repo"),
        repo: path("/repo/.git"),
        branch: WireText::cut("main"),
        ..GitSnapshot::default()
    };
    app.git.views.get_mut(&TabId(9)).expect("view").receive(
        1,
        &GitQuery::Refresh,
        GitAnswer::Snapshot(Box::new(s)),
    );
    app.git.serial = 1;
    app.frame(FrameIn::idle().after(0.05));
    app
}

fn discovered_github(app: &mut ClientApp, request: u64) {
    let ws = app.git.workspace.expect("ws");
    app.handle(ServerMsg::HostingResult {
        workspace: ws,
        tab: TabId(9),
        request,
        answer: Box::new(HostingAnswer::Discovered {
            providers: WireVec::cut(vec![ProviderSummaryView {
                provider: ProviderKindView::GitHub,
                capabilities: CapabilitiesView {
                    create_repo: true,
                    delete_repo: true,
                    issues: true,
                    pull_requests: true,
                    notifications: true,
                    multi_account_per_host: true,
                },
                cli_available: true,
            }]),
            accounts: WireVec::cut(vec![AccountView {
                id: github_account(),
                state: AccountStateView::Ready,
                active: true,
            }]),
            preferred_accounts: WireVec::cut(Vec::new()),
            remotes: WireVec::cut(vec![MatchedRemoteView {
                remote_name: WireName::cut("origin"),
                provider: ProviderKindView::GitHub,
                host: WireText::cut("github.com"),
                owner_path: WireText::cut("alice"),
                repo_name: WireText::cut("demo"),
            }]),
            preferred_remote: Some(WireName::cut("origin")),
        }),
    });
}

#[test]
fn hosting_is_on_demand_and_collapses_into_more_on_narrow_windows() {
    let mut app = open_approved_git_tab();
    // Opening a local Git tab on Working Copy emits zero hosting messages.
    let initial = app.take_sent();
    assert!(
        !initial
            .iter()
            .any(|m| matches!(m, ClientMsg::Hosting { .. })),
        "local Working Copy must not emit hosting queries"
    );

    // Clicking the 4th top-level nav row ("Hosting") emits Discover on demand.
    click(&mut app, "Hosting");
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| matches!(
        m,
        ClientMsg::Hosting {
            query,
            ..
        } if matches!(**query, HostingQuery::Discover)
    )));

    // On a narrow window (< 875 pt), Hosting collapses into More.
    let narrow = window(760.0, 620.0);
    let _ = app.frame(FrameIn::idle().screen(narrow));
    {
        let view = app.git.views.get_mut(&TabId(9)).expect("view");
        view.pending = None;
        view.refresh_at = 60.0;
    }
    let _ = app.frame(FrameIn::idle().screen(narrow).after(0.02));
    let more_pos = toolbar_center(&app, "More").expect("More icon");
    app.frame(
        FrameIn::new(vec![egui::Event::PointerMoved(more_pos)])
            .screen(narrow)
            .after(0.03),
    );
    for pressed in [true, false] {
        let ev = crate::test_events::button(
            more_pos,
            egui::PointerButton::Primary,
            pressed,
            egui::Modifiers::NONE,
        );
        app.frame(FrameIn::new(vec![ev]).screen(narrow).after(0.03));
    }
    let popup_out = app.frame(FrameIn::idle().screen(narrow).after(0.03));
    let _ = text(&popup_out, "Hosting");
}

#[test]
fn delete_modal_enforces_exact_typed_target_and_cancel_never_confirms() {
    let mut app = open_approved_git_tab();
    click(&mut app, "Hosting");
    let ws = app.git.workspace.expect("ws");
    let req = app.git.serial;
    discovered_github(&mut app, req);
    app.take_sent();

    // Deliver a server-issued DeleteReview modal directly.
    let view = app.git.views.get_mut(&TabId(9)).expect("view");
    view.hosting.pending = Some(99);
    app.handle(ServerMsg::HostingResult {
        workspace: ws,
        tab: TabId(9),
        request: 99,
        answer: Box::new(HostingAnswer::DeleteReview(Box::new(DeleteReviewView {
            token: 77,
            account: github_account(),
            host: WireText::cut("github.com"),
            owner_path: WireText::cut("alice"),
            repo_name: WireText::cut("demo"),
            expected_confirmation: WireText::cut("github.com/alice/demo"),
        }))),
    });

    // Wrong inputs must keep confirm disabled and emit zero ConfirmDeleteRepo messages.
    for wrong in [
        "",
        "alice/demo",
        "GITHUB.COM/alice/demo",
        "github.com/alice/demo ",
        "gitlab.com/alice/demo",
    ] {
        app.git
            .views
            .get_mut(&TabId(9))
            .expect("view")
            .hosting
            .delete_modal
            .as_mut()
            .expect("modal")
            .typed = wrong.into();
        let _ = app.frame(FrameIn::idle());
        click(&mut app, "Delete hosted repository");
        let sent = app.take_sent();
        assert!(
            !sent.iter().any(|m| matches!(
                m,
                ClientMsg::Hosting { query, .. }
                    if matches!(**query, HostingQuery::ConfirmDeleteRepo { .. })
            )),
            "wrong input {wrong:?} must not emit ConfirmDeleteRepo"
        );
    }

    // Cancelling emits CancelDeleteRepo and never ConfirmDeleteRepo.
    click(&mut app, "Cancel");
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| matches!(
        m,
        ClientMsg::Hosting { query, .. }
            if matches!(**query, HostingQuery::CancelDeleteRepo { token: 77 })
    )));
    assert!(!sent.iter().any(|m| matches!(
        m,
        ClientMsg::Hosting { query, .. }
            if matches!(**query, HostingQuery::ConfirmDeleteRepo { .. })
    )));

    // Re-open review and type exact target -> emits ConfirmDeleteRepo.
    let view = app.git.views.get_mut(&TabId(9)).expect("view");
    view.hosting.pending = Some(100);
    app.handle(ServerMsg::HostingResult {
        workspace: ws,
        tab: TabId(9),
        request: 100,
        answer: Box::new(HostingAnswer::DeleteReview(Box::new(DeleteReviewView {
            token: 78,
            account: github_account(),
            host: WireText::cut("github.com"),
            owner_path: WireText::cut("alice"),
            repo_name: WireText::cut("demo"),
            expected_confirmation: WireText::cut("github.com/alice/demo"),
        }))),
    });
    app.git
        .views
        .get_mut(&TabId(9))
        .expect("view")
        .hosting
        .delete_modal
        .as_mut()
        .expect("modal")
        .typed = "github.com/alice/demo".into();
    let _ = app.frame(FrameIn::idle());
    click(&mut app, "Delete hosted repository");
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| matches!(
        m,
        ClientMsg::Hosting { query, .. }
            if matches!(**query, HostingQuery::ConfirmDeleteRepo { token: 78, .. })
    )));
}

#[test]
fn pr_checkout_offers_branch_and_worktree_and_auth_error_keeps_local_working_copy_usable() {
    let mut app = open_approved_git_tab();
    click(&mut app, "Hosting");
    let ws = app.git.workspace.expect("ws");
    let discover_req = app.git.serial;
    discovered_github(&mut app, discover_req);
    let pr_req = app.git.serial;
    app.take_sent();

    app.handle(ServerMsg::HostingResult {
        workspace: ws,
        tab: TabId(9),
        request: pr_req,
        answer: Box::new(HostingAnswer::PullRequests {
            page: 1,
            has_next: false,
            has_prev: false,
            rate_limit: None,
            items: WireVec::cut(vec![PullRequestView {
                number: 42,
                title: WireText::cut("Implement hosting"),
                state: ItemStateView::Open,
                draft: false,
                author: WireText::cut("alice"),
                source_branch: WireName::cut("feat/hosting"),
                target_branch: WireName::cut("main"),
                labels: WireVec::cut(Vec::new()),
                body: WireText::cut("PR details"),
                web_url: WireText::cut("https://github.com/alice/demo/pull/42"),
                updated_at: WireText::cut("2026-12-20T12:00:00Z"),
            }]),
        }),
    });

    let _ = app.frame(FrameIn::idle());
    click(&mut app, "Check out ▾");
    let menu_out = app.frame(FrameIn::idle());
    let _ = text(&menu_out, "Check out branch…");
    let _ = text(&menu_out, "Check out in new worktree…");

    // Open "Check out branch…" modal and submit -> emits CheckoutPullRequest and arms write::State.
    click(&mut app, "Check out branch…");
    let _ = app.frame(FrameIn::idle());
    click(&mut app, "Review checkout…");
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| matches!(
        m,
        ClientMsg::Hosting { query, .. }
            if matches!(
                **query,
                HostingQuery::CheckoutPullRequest {
                    number: 42,
                    worktree_path: None,
                    ..
                }
            )
    )));

    // Server accepts checkout -> modal closes, Git write event finishes.
    let checkout_req = app.git.serial;
    app.handle(ServerMsg::HostingResult {
        workspace: ws,
        tab: TabId(9),
        request: checkout_req,
        answer: Box::new(HostingAnswer::CheckoutStarted),
    });
    app.handle(ServerMsg::GitEvent {
        workspace: ws,
        tab: TabId(9),
        request: checkout_req,
        operation: 1,
        event: Box::new(witty_protocol::write::Event::Idle),
    });

    // Auth-revoked error renders actionable sign-in controls while Working Copy stays usable.
    app.git
        .views
        .get_mut(&TabId(9))
        .expect("view")
        .hosting
        .pending = Some(checkout_req + 1);
    app.handle(ServerMsg::HostingResult {
        workspace: ws,
        tab: TabId(9),
        request: checkout_req + 1,
        answer: Box::new(HostingAnswer::Failed(Box::new(HostingErrorView {
            kind: HostingErrorKind::AuthRequired,
            message: WireText::cut("token expired"),
            rate_limit: None,
        }))),
    });
    let err_out = app.frame(FrameIn::idle());
    let _ = text(&err_out, "token expired");
    let _ = text(&err_out, "Sign in in terminal…");

    // Switching back to Working Copy still renders local Git normally.
    click(&mut app, "Working Copy");
    let wc_out = app.frame(FrameIn::idle());
    let _ = text(&wc_out, "Working tree clean");
}

#[test]
fn browser_open_refuses_mismatched_host_and_non_http_urls() {
    use super::super::hosting::checked_open_action;

    assert!(checked_open_action("https://github.com/alice/demo/pull/42", "github.com").is_some());
    assert!(checked_open_action("https://evil.example/alice/demo", "github.com").is_none());
    assert!(checked_open_action("https://github.com.evil.example/a/b", "github.com").is_none());
    assert!(checked_open_action("file:///etc/passwd", "github.com").is_none());
}

#[test]
fn picker_hosted_repositories_prefills_clone_on_demand() {
    let mut app = ClientApp::keyboard_on_1();
    let mut ws = tabs(&[(3, 1)], 0);
    let mut git = tab(9);
    git.content = TabContentView::Git {
        folder: None,
        source: None,
        page: GitPageView::Changes,
    };
    ws.tabs.try_push(git).expect("room");
    ws.active_tab = 1;
    app.show(ws);
    app.git.views.get_mut(&TabId(9)).expect("view").checked = true;
    app.frame(FrameIn::idle());
    // Opening the picker must not send any hosting queries until clicked.
    assert!(
        !app.take_sent()
            .iter()
            .any(|m| matches!(m, ClientMsg::Hosting { .. }))
    );

    click(&mut app, "Browse GitHub / GitLab…");
    let sent = app.take_sent();
    assert!(sent.iter().any(|m| matches!(
        m,
        ClientMsg::Hosting { query, .. } if matches!(**query, HostingQuery::Discover)
    )));
    let ws_id = app.git.workspace.expect("ws");
    let req = app.git.serial;
    discovered_github(&mut app, req);
    let repos_req = app.git.serial;
    app.take_sent();

    app.handle(ServerMsg::HostingResult {
        workspace: ws_id,
        tab: TabId(9),
        request: repos_req,
        answer: Box::new(HostingAnswer::Repos {
            page: 1,
            has_next: false,
            has_prev: false,
            rate_limit: None,
            items: WireVec::cut(vec![HostedRepoView {
                handle: 1,
                owner_path: WireText::cut("alice"),
                name: WireText::cut("demo"),
                full_name: WireText::cut("alice/demo"),
                description: WireText::cut("Sample repo"),
                visibility: VisibilityView::Private,
                default_branch: WireName::cut("main"),
                https_url: Some(WireText::cut("https://github.com/alice/demo.git")),
                ssh_url: Some(WireText::cut("git@github.com:alice/demo.git")),
                web_url: WireText::cut("https://github.com/alice/demo"),
                updated_at: WireText::cut("2026-12-20T12:00:00Z"),
                archived: false,
            }]),
        }),
    });

    let out = app.frame(FrameIn::idle());
    let _ = text(&out, "alice/demo");
    assert!(
        !has_text(&out, "Sign in in terminal…"),
        "already signed-in picker should not show a standalone Sign in button"
    );
    assert!(
        !has_text(&out, "Delete repository…"),
        "rare destructive delete action should be tucked behind the overflow menu"
    );
    click(&mut app, "Clone HTTPS");
    let _ = app.frame(FrameIn::idle());
    let clone_out = app.frame(FrameIn::idle());
    let _ = text(&clone_out, "Clone repository");
    let _ = text(&clone_out, "https://github.com/alice/demo.git");
}

fn has_text(out: &egui::FullOutput, needle: &str) -> bool {
    shapes(out)
        .into_iter()
        .any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text() == needle))
}

#[test]
fn signed_in_hides_sign_in_and_uses_two_panel_list_and_preview_layout() {
    let mut app = open_approved_git_tab();
    click(&mut app, "Hosting");
    let ws = app.git.workspace.expect("ws");
    let discover_req = app.git.serial;
    discovered_github(&mut app, discover_req);
    let pr_req = app.git.serial;
    app.take_sent();

    app.handle(ServerMsg::HostingResult {
        workspace: ws,
        tab: TabId(9),
        request: pr_req,
        answer: Box::new(HostingAnswer::PullRequests {
            page: 1,
            has_next: false,
            has_prev: false,
            rate_limit: None,
            items: WireVec::cut(vec![
                PullRequestView {
                    number: 42,
                    title: WireText::cut("First pull request"),
                    state: ItemStateView::Open,
                    draft: false,
                    author: WireText::cut("alice"),
                    source_branch: WireName::cut("feat/one"),
                    target_branch: WireName::cut("main"),
                    labels: WireVec::cut(Vec::new()),
                    body: WireText::cut("Body for forty-two"),
                    web_url: WireText::cut("https://github.com/alice/demo/pull/42"),
                    updated_at: WireText::cut("2026-12-20T12:00:00Z"),
                },
                PullRequestView {
                    number: 43,
                    title: WireText::cut("Second pull request"),
                    state: ItemStateView::Open,
                    draft: true,
                    author: WireText::cut("bob"),
                    source_branch: WireName::cut("feat/two"),
                    target_branch: WireName::cut("main"),
                    labels: WireVec::cut(Vec::new()),
                    body: WireText::cut("Body for forty-three"),
                    web_url: WireText::cut("https://github.com/alice/demo/pull/43"),
                    updated_at: WireText::cut("2026-12-20T13:00:00Z"),
                },
            ]),
        }),
    });

    let wide = window(1280.0, 760.0);
    let out = app.frame(FrameIn::idle().screen(wide));
    // Already signed in: no standalone "Sign in…" button cluttering the top header bar.
    assert!(
        !has_text(&out, "Sign in…"),
        "already signed-in Hosting header must not show a standalone Sign in button"
    );
    // Forefront primary action is present.
    let _ = text(&out, "New PR…");
    // Two-panel layout: list item on the left, preview body + actions strictly to the right.
    let (_, list_rect) = text(&out, "Second pull request");
    let (_, preview_rect) = text(&out, "Body for forty-two");
    let (_, checkout_rect) = text(&out, "Check out ▾");
    assert!(
        preview_rect.left() > list_rect.left(),
        "preview panel should sit to the right of the PR list"
    );
    assert!(
        checkout_rect.left() > list_rect.left(),
        "PR actions should live in the right preview panel"
    );
}

#[test]
fn signed_out_shows_sign_in_button_prominently() {
    let mut app = open_approved_git_tab();
    click(&mut app, "Hosting");
    let ws = app.git.workspace.expect("ws");
    let discover_req = app.git.serial;
    app.handle(ServerMsg::HostingResult {
        workspace: ws,
        tab: TabId(9),
        request: discover_req,
        answer: Box::new(HostingAnswer::Discovered {
            providers: WireVec::cut(vec![ProviderSummaryView {
                provider: ProviderKindView::GitHub,
                capabilities: CapabilitiesView {
                    create_repo: true,
                    delete_repo: true,
                    issues: true,
                    pull_requests: true,
                    notifications: true,
                    multi_account_per_host: true,
                },
                cli_available: true,
            }]),
            accounts: WireVec::cut(Vec::new()),
            preferred_accounts: WireVec::cut(Vec::new()),
            remotes: WireVec::cut(vec![MatchedRemoteView {
                remote_name: WireName::cut("origin"),
                provider: ProviderKindView::GitHub,
                host: WireText::cut("github.com"),
                owner_path: WireText::cut("alice"),
                repo_name: WireText::cut("demo"),
            }]),
            preferred_remote: Some(WireName::cut("origin")),
        }),
    });

    let out = app.frame(FrameIn::idle().screen(window(1280.0, 760.0)));
    let _ = text(&out, "Sign in…");
}

#[test]
fn history_uses_the_selected_hosts_default_and_ignores_other_hosts() {
    let mut app = open_approved_git_tab();
    let ws = app.git.workspace.unwrap();
    let tab = TabId(9);
    app.git.hosting_result(
        ws,
        tab,
        1,
        HostingAnswer::RepoCreated(Box::new(HostedRepoView {
            handle: 42,
            owner_path: WireText::cut("alice"),
            name: WireText::cut("demo"),
            full_name: WireText::cut("alice/demo"),
            description: WireText::cut(""),
            visibility: VisibilityView::Private,
            default_branch: WireName::cut("release/next"),
            https_url: None,
            ssh_url: None,
            web_url: WireText::cut("https://github.com/alice/demo"),
            updated_at: WireText::cut(""),
            archived: false,
        })),
    );
    discovered_github(&mut app, 2);
    let view = app.git.views.get_mut(&tab).unwrap();
    let data = &mut view.board.as_mut().unwrap().data;
    data.remote_heads = [(WireText::cut("origin"), WireText::cut("old"))].into();
    let branch = view.hosting.default_branch(data).unwrap();
    assert!(branch.matches("release/next") && branch.matches("origin/release/next"));
    assert!(!branch.matches("fork/release/next") && !branch.matches("tag: release/next"));
    view.hosting.remotes[0].host = WireText::cut("other.example");
    assert!(view.hosting.default_branch(data).unwrap().matches("old"));
}
