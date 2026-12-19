//! Git messages share the frame limits with other replies, including on a fully loaded workspace.

use super::{framed_len, longest_path, widest_name, widest_terminal_view};
use crate::{
    ClientMsg, GitAnswer, GitCommit, GitFile, GitOpen, GitPageView, GitQuery, GitSnapshot,
    GitWorktree, MAX_SERVER_FRAME, MAX_WORKSPACE_TERMINALS, ServerMsg, TabContentView, TabId,
    TabView, TerminalId, WirePath, WireText, WireVec, WorkspaceId, WorkspaceView,
    validate_client_msg,
};
use witty_core::{
    MAX_GIT_TABS,
    git::{MAX_COMMITS, MAX_FILES, MAX_REFS, MAX_SUBMODULES, MAX_WORKTREES},
};

#[test]
fn only_unambiguous_local_git_paths_pass_validation() {
    let workspace = WorkspaceId(1);
    for invalid in ["relative", "/x\ny", "/hello\u{202e}world", "/some/../other"] {
        let path = WirePath::new(invalid).expect("within cap");
        let open = ClientMsg::OpenGit {
            workspace,
            target: GitOpen::Folder(path.clone()),
            another: false,
        };
        let switch = ClientMsg::OpenGit {
            workspace,
            target: GitOpen::Worktree {
                tab: TabId(1),
                path: path.clone(),
            },
            another: false,
        };
        let approve = ClientMsg::GitRead {
            workspace,
            tab: TabId(1),
            request: 1,
            generation: 0,
            query: GitQuery::Approve(path),
        };
        assert!(validate_client_msg(&open).is_err());
        assert!(validate_client_msg(&switch).is_err());
        assert!(validate_client_msg(&approve).is_err());
    }
}

#[test]
fn largest_mixed_workspace_round_trips() {
    let git = TabView {
        id: TabId(u64::MAX),
        title: widest_name(),
        content: TabContentView::Git {
            folder: Some(longest_path()),
            source: Some(TerminalId(u64::MAX)),
            page: GitPageView::History,
        },
        ..TabView::default()
    };
    let mut tabs = vec![
        TabView {
            cwd: Some(longest_path()),
            title: widest_name(),
            ..TabView::default()
        };
        MAX_WORKSPACE_TERMINALS
    ];
    tabs.extend(vec![git; MAX_GIT_TABS]);
    let msg = ServerMsg::Workspace(WorkspaceView {
        tabs: WireVec::try_new(tabs).expect("room for both limits"),
        terminals: WireVec::try_new(vec![widest_terminal_view(); MAX_WORKSPACE_TERMINALS])
            .expect("room"),
        resize_after_return: WireVec::try_new(vec![TerminalId(u64::MAX); MAX_WORKSPACE_TERMINALS])
            .expect("room for every returning terminal"),
        ..WorkspaceView::default()
    });
    assert!(framed_len(&msg) <= MAX_SERVER_FRAME);
}

#[test]
fn largest_git_snapshot_round_trips() {
    let file = GitFile {
        xy: *b"RM",
        path: WireText::cut("x".repeat(16384)),
        original: Some(WireText::cut("x".repeat(16384))),
        conflict: false,
    };
    let worktree = GitWorktree {
        path: longest_path(),
        branch: WireText::cut("x".repeat(1024)),
        prunable: true,
        locked: true,
    };
    let oid = WireText::cut("f".repeat(64));
    let commit = GitCommit {
        oid: oid.clone(),
        parents: WireVec::try_new(vec![oid.clone(); 32]).expect("parents"),
        author: WireText::cut("x".repeat(512)),
        date: WireText::cut("x".repeat(64)),
        subject: WireText::cut("x".repeat(1024)),
        refs: WireText::cut("x".repeat(2048)),
    };
    let snapshot = GitSnapshot {
        root: longest_path(),
        repo: longest_path(),
        bare: false,
        operation: Some(crate::GitOperationView::Rebase),
        ongoing: Some(crate::write::integration::Ongoing::default()),
        branch: WireText::cut("x".repeat(1024)),
        head: Some(oid.clone()),
        references: WireVec::try_new(vec![
            crate::GitReference {
                name: WireText::cut("x".repeat(1024)),
                kind: crate::GitRefKind::Stash,
                oid: Some(oid),
            };
            MAX_REFS
        ])
        .expect("refs"),
        submodules: WireVec::try_new(vec![longest_path(); MAX_SUBMODULES]).expect("submodules"),
        upstream: Some((WireText::cut("x".repeat(1024)), u64::MAX, u64::MAX)),
        files: WireVec::try_new(vec![file; MAX_FILES]).expect("files"),
        worktrees: WireVec::try_new(vec![worktree; MAX_WORKTREES]).expect("worktrees"),
        commits: WireVec::try_new(vec![commit; MAX_COMMITS]).expect("commits"),
        graph: crate::review::history::Graph {
            width: 32,
            overflow: true,
            shallow: true,
            lanes: WireVec::cut(vec![
                crate::review::history::Lane {
                    column: 31,
                    color: 255,
                    incoming: WireVec::cut(vec![255; 32]),
                    outgoing: WireVec::cut(vec![(255, 255, 255); 64]),
                };
                MAX_COMMITS
            ]),
        },
        incomplete: true,
        more_commits: true,
    };
    let msg = ServerMsg::GitResult {
        workspace: WorkspaceId(u64::MAX),
        tab: TabId(u64::MAX),
        request: u64::MAX,
        answer: GitAnswer::Snapshot(Box::new(snapshot)),
    };
    assert!(framed_len(&msg) <= MAX_SERVER_FRAME);
}
