//! Tests of [`super`]: every pair converts, and the enums round-trip.
#![allow(clippy::field_reassign_with_default)]

use witty_core::{
    AdapterId, Attention, Branch, ConsentChoiceCore, EntryState, Launch, Layout, NotifySource,
    Occasion, SessionRecord, Status, TerminalContext, UnixSeconds, Urgency, WorkspaceDest,
};

use super::*;
use crate::{
    AttentionView, BranchView, ConsentChoice, EntryStateView, LaunchSpec, LayoutError, LayoutNode,
    LayoutView, MAX_LAYOUT_DEPTH, NotifySourceView, OccasionView, SplitDir, StatusView, TerminalId,
    TerminalView, UrgencyView, WorkspaceId, WorkspaceTarget, WorkspaceView,
};

#[test]
fn ids_convert_both_ways() {
    let core = witty_core::TerminalId::from(42);
    let wire = TerminalId::from(core);
    assert_eq!(wire, TerminalId(42));
    assert_eq!(witty_core::TerminalId::from(wire), core);
    assert_eq!(
        witty_core::SplitDir::from(SplitDir::from(witty_core::SplitDir::Down)),
        witty_core::SplitDir::Down
    );
}

/// Each enum pair: core to wire to core, and wire to core to wire, over every variant.
#[test]
fn every_core_enum_round_trips() {
    fn both<C, W>(core: &[C], wire: &[W])
    where
        C: Copy + PartialEq + std::fmt::Debug + From<W>,
        W: Copy + PartialEq + std::fmt::Debug + From<C>,
    {
        for &c in core {
            assert_eq!(C::from(W::from(c)), c);
        }
        for &w in wire {
            assert_eq!(W::from(C::from(w)), w);
        }
    }
    both(
        &[
            Status::Idle,
            Status::NewOutput,
            Status::Working,
            Status::GoneQuiet,
            Status::Done,
            Status::Failed,
            Status::NeedsYou,
        ],
        &[
            StatusView::Idle,
            StatusView::NewOutput,
            StatusView::Working,
            StatusView::GoneQuiet,
            StatusView::Done,
            StatusView::Failed,
            StatusView::NeedsYou,
        ],
    );
    both(
        &[Attention::Normal, Attention::Muted, Attention::Watched],
        &[
            AttentionView::Normal,
            AttentionView::Muted,
            AttentionView::Watched,
        ],
    );
    // A variant with a payload: the exit code (and its absence) survives.
    both(
        &[
            EntryState::Running,
            EntryState::Passed,
            EntryState::Failed { exit: Some(-3) },
            EntryState::Failed { exit: None },
            EntryState::Interrupted,
        ],
        &[
            EntryStateView::Running,
            EntryStateView::Passed,
            EntryStateView::Failed { exit: Some(2) },
            EntryStateView::Failed { exit: None },
            EntryStateView::Interrupted,
        ],
    );
    both(
        &[
            NotifySource::Osc9,
            NotifySource::Osc99,
            NotifySource::Osc777,
        ],
        &[
            NotifySourceView::Osc9,
            NotifySourceView::Osc99,
            NotifySourceView::Osc777,
        ],
    );
    both(
        &[Urgency::Low, Urgency::Normal, Urgency::Critical],
        &[UrgencyView::Low, UrgencyView::Normal, UrgencyView::Critical],
    );
    both(
        &[Occasion::Always, Occasion::Unfocused, Occasion::Invisible],
        &[
            OccasionView::Always,
            OccasionView::Unfocused,
            OccasionView::Invisible,
        ],
    );
    both(
        &[
            ConsentChoiceCore::Add,
            ConsentChoiceCore::NotNow,
            ConsentChoiceCore::Never,
        ],
        &[
            ConsentChoice::Add,
            ConsentChoice::NotNow,
            ConsentChoice::Never,
        ],
    );
    both(
        &[witty_core::SplitDir::Right, witty_core::SplitDir::Down],
        &[SplitDir::Right, SplitDir::Down],
    );
}

/// A target that names an id keeps it; the two without a payload map to their own.
#[test]
fn workspace_target_round_trips_with_its_id() {
    let dests = [
        WorkspaceDest::Existing(witty_core::WorkspaceId::from(9)),
        WorkspaceDest::New,
        WorkspaceDest::Repo,
    ];
    for d in dests {
        assert_eq!(WorkspaceDest::from(&WorkspaceTarget::from(d)), d);
    }
    assert_eq!(
        WorkspaceDest::from(&WorkspaceTarget::Existing(WorkspaceId(7))),
        WorkspaceDest::Existing(witty_core::WorkspaceId::from(7))
    );
}

/// `Branch::Detached` carries its short id both ways.
#[test]
fn branch_round_trips_with_its_payload() {
    for b in [
        Branch::Named("main".into()),
        Branch::Detached("abc1234".into()),
        Branch::Unknown,
    ] {
        assert_eq!(Branch::from(BranchView::from(&b)), b);
    }
    assert_eq!(
        BranchView::from(&Branch::Detached("abc1234".into())),
        BranchView::Detached(crate::WireName::cut("abc1234"))
    );
}

#[test]
fn adapter_id_is_the_one_place_core_judges_a_wire_id() {
    assert_eq!(
        adapter_id("claude-code").as_ref().map(AdapterId::as_str),
        Some("claude-code")
    );
    // An id over 64 bytes cannot arrive: its wire type refuses it while it decodes.
    for bad in ["", "Claude-Code", "claude code"] {
        assert_eq!(adapter_id(bad), None, "{bad:?}");
    }
}

fn t(n: u64) -> TerminalId {
    TerminalId(n)
}

fn sample_core() -> Layout {
    use witty_core::{SplitDir as CoreDir, TerminalId as CoreT};
    Layout::Split {
        dir: CoreDir::Down,
        ratio: 0.4,
        a: Box::new(Layout::Leaf(CoreT::from(1))),
        b: Box::new(Layout::Split {
            dir: CoreDir::Right,
            ratio: 0.5,
            a: Box::new(Layout::Leaf(CoreT::from(2))),
            b: Box::new(Layout::Leaf(CoreT::from(3))),
        }),
    }
}

#[test]
fn layout_view_roundtrips_through_core_layout() {
    let core = sample_core();
    let view = LayoutView::from(&core);
    assert_eq!(view.nodes.len(), 5);
    assert_eq!(view.nodes[1], LayoutNode::Leaf(t(1)));
    assert_eq!(Layout::try_from(&view).unwrap(), core);
}

#[test]
fn layout_view_clamps_and_rejects_bad_ratio() {
    let mut v = LayoutView {
        nodes: [
            LayoutNode::Split {
                dir: SplitDir::Right,
                ratio: 7.0,
            },
            LayoutNode::Leaf(t(1)),
            LayoutNode::Leaf(t(2)),
        ]
        .into(),
    };
    match Layout::try_from(&v).unwrap() {
        Layout::Split { ratio, .. } => assert!((ratio - witty_core::MAX_SPLIT_RATIO).abs() < 1e-6),
        Layout::Leaf(_) => panic!("expected a split"),
    }
    v.nodes[0] = LayoutNode::Split {
        dir: SplitDir::Right,
        ratio: f32::NAN,
    };
    assert_eq!(Layout::try_from(&v), Err(LayoutError::BadRatio));
}

#[test]
fn layout_view_rejects_too_deep() {
    let deep = |splits: usize| {
        let mut nodes = Vec::new();
        for _ in 0..splits {
            nodes.push(LayoutNode::Split {
                dir: SplitDir::Right,
                ratio: 0.5,
            });
        }
        nodes.push(LayoutNode::Leaf(t(1)));
        for _ in 0..splits {
            nodes.push(LayoutNode::Leaf(t(1)));
        }
        LayoutView {
            nodes: WireVec::try_new(nodes).expect("within the node cap"),
        }
    };
    assert!(Layout::try_from(&deep(MAX_LAYOUT_DEPTH)).is_ok());
    assert_eq!(
        Layout::try_from(&deep(MAX_LAYOUT_DEPTH + 1)),
        Err(LayoutError::TooDeep)
    );
    // As deep as the node cap allows.
    assert_eq!(
        Layout::try_from(&deep((crate::MAX_LAYOUT_NODES - 1) / 2)),
        Err(LayoutError::TooDeep)
    );
}

#[test]
fn layout_view_rejects_truncated_and_trailing() {
    let mut nodes = LayoutView::from(&sample_core()).nodes.into_vec();
    let view = |nodes: &[LayoutNode]| LayoutView {
        nodes: WireVec::try_new(nodes.to_vec()).expect("within the node cap"),
    };
    nodes.push(LayoutNode::Leaf(t(9)));
    assert_eq!(Layout::try_from(&view(&nodes)), Err(LayoutError::Trailing));
    nodes.truncate(3);
    assert_eq!(Layout::try_from(&view(&nodes)), Err(LayoutError::Truncated));
    assert_eq!(Layout::try_from(&view(&[])), Err(LayoutError::Empty));
}

// The conversions the server's view tests used to cover.
#[test]
fn context_view_maps_every_branch() {
    use crate::BranchView;
    use witty_core::{Branch, GitContext, RepoId, TerminalContext};

    assert_eq!(context_view(&TerminalContext::default()), None);
    let with = |branch| TerminalContext {
        git: Some(GitContext {
            repo: RepoId::new("/x.git".into()),
            repo_name: "x".into(),
            worktree: None,
            branch,
        }),
    };
    let branch = |b| context_view(&with(b)).expect("view").branch;
    assert_eq!(branch(Branch::Unknown), BranchView::Unknown);
    assert_eq!(
        branch(Branch::Named("dev".into())),
        BranchView::Named(crate::WireName::cut("dev"))
    );
    assert_eq!(
        branch(Branch::Detached("abc1234".into())),
        BranchView::Detached(crate::WireName::cut("abc1234"))
    );
    assert_eq!(
        context_view(&with(Branch::Unknown)).expect("view").worktree,
        None
    );
}

fn long_git(repo: String, repo_name: String, worktree: String, branch: Branch) -> TerminalContext {
    use witty_core::{GitContext, RepoId};
    TerminalContext {
        git: Some(GitContext {
            repo: RepoId::new(repo),
            repo_name,
            worktree: Some(worktree),
            branch,
        }),
    }
}

/// `ctx` as the only terminal context of a workspace message.
fn in_workspace_msg(ctx: Option<ContextView>) -> crate::ServerMsg {
    let mut term = TerminalView::default();
    term.context = ctx;
    let mut v = WorkspaceView::default();
    v.terminals = [term].into();
    crate::ServerMsg::Workspace(v)
}

#[test]
fn context_view_cuts_long_names_to_the_wire_cap() {
    use crate::{MAX_TITLE, validate_server_msg};
    let long = "\u{e9}".repeat(300);
    for branch in [Branch::Named(long.clone()), Branch::Detached(long.clone())] {
        let ctx = long_git("/x/.git".into(), long.clone(), "/x".into(), branch);
        let v = context_view(&ctx).expect("view");
        assert_eq!(v.repo_name, "\u{e9}".repeat(MAX_TITLE));
        let (BranchView::Named(b) | BranchView::Detached(b)) = &v.branch else {
            panic!("branch kind kept: {:?}", v.branch);
        };
        assert_eq!(*b, "\u{e9}".repeat(MAX_TITLE));
        let msg = in_workspace_msg(Some(v));
        assert_eq!(validate_server_msg(&msg), Ok(()));
    }
}

#[test]
fn context_view_drops_an_over_long_repo_or_worktree() {
    use crate::MAX_ARG;
    let at = "r".repeat(MAX_ARG);
    let over = "r".repeat(MAX_ARG + 1);
    let named = || Branch::Named("main".into());
    let ok = long_git(at.clone(), "x".into(), at.clone(), named());
    assert!(context_view(&ok).is_some(), "at the cap");
    let repo = long_git(over.clone(), "x".into(), "/x".into(), named());
    assert_eq!(context_view(&repo), None, "repo over the cap");
    let worktree = long_git("/x/.git".into(), "x".into(), over, named());
    assert_eq!(context_view(&worktree), None, "worktree over the cap");
}

#[test]
fn session_views_keep_order_and_fields() {
    let recs = vec![SessionRecord {
        id: witty_core::SessionId::from(7),
        cwd: Some("/w".into()),
        title: "t".into(),
        closed_at_unix: UnixSeconds(1),
        last_command: None,
        agent: None,
        profile: None,
    }];
    let v = session_views(&recs);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].id.0, 7);
    assert_eq!(v[0].cwd.as_deref(), Some("/w"));
}

#[test]
fn session_views_carry_the_last_command() {
    let rec = |id, last_command: Option<&str>| SessionRecord {
        id: witty_core::SessionId::from(id),
        cwd: None,
        title: "t".into(),
        closed_at_unix: UnixSeconds(1),
        last_command: last_command.map(str::to_owned),
        agent: None,
        profile: None,
    };
    let v = session_views(&[rec(1, Some("make test")), rec(2, None)]);
    assert_eq!(v[0].last_command.as_deref(), Some("make test"));
    assert_eq!(v[1].last_command, None);
}

#[test]
fn launch_of_maps_the_spec() {
    let mut spec = LaunchSpec::default();
    spec.command = [crate::WireText::cut("claude")].into();
    spec.env = [(crate::WireText::cut("A"), crate::WireText::cut("1"))].into();
    spec.agent = Some(crate::WireText::cut("claude-code"));
    spec.shell_integration = false;
    let l = Launch::from(&spec);
    assert_eq!(l.command, ["claude"]);
    assert_eq!(l.env, [("A".to_owned(), "1".to_owned())]);
    assert_eq!(l.agent.as_ref().map(AdapterId::as_str), Some("claude-code"));
    assert_eq!(l.shell_integration, Some(false));
    assert_eq!(l.profile, None, "an empty profile name is none");
    spec.profile = crate::WireName::cut("Shell");
    assert_eq!(Launch::from(&spec).profile.as_deref(), Some("Shell"));
}

#[test]
fn launch_of_drops_an_agent_id_core_rejects() {
    let launch_for = |agent: &str| {
        let mut spec = LaunchSpec::default();
        spec.command = [crate::WireText::cut("claude")].into();
        spec.agent = Some(crate::WireText::try_new(agent).expect("within the cap"));
        Launch::from(&spec)
    };
    // An id over 64 bytes cannot arrive: its wire type refuses it while it decodes.
    for bad in ["", "Claude-Code", "claude code"] {
        let l = launch_for(bad);
        assert_eq!(l.agent, None, "{bad:?} is no agent id");
        assert_eq!(l.command, ["claude"], "the launch itself is kept");
    }
    let kept = launch_for("no-adapter-answers-to-this");
    assert_eq!(
        kept.agent.as_ref().map(AdapterId::as_str),
        Some("no-adapter-answers-to-this")
    );
    assert_eq!(Launch::from(&LaunchSpec::default()).agent, None);
}

#[test]
fn every_link_target_maps_to_its_view() {
    use witty_core::{LinkTarget, Refusal};
    assert_eq!(
        link_target_view(LinkTarget::Url("https://a".into())),
        Some(crate::LinkTargetView::Url(crate::WireText::cut(
            "https://a"
        )))
    );
    assert_eq!(
        link_target_view(LinkTarget::File {
            path: "/a".into(),
            line: Some(3),
            col: Some(4),
        }),
        Some(crate::LinkTargetView::File {
            path: crate::WireText::cut("/a"),
            line: Some(3),
            col: Some(4),
        })
    );
    assert_eq!(
        link_target_view(LinkTarget::Refused(Refusal::Scheme("ssh".into()))),
        Some(crate::LinkTargetView::RefusedScheme(crate::WireText::cut(
            "ssh"
        )))
    );
    assert_eq!(
        link_target_view(LinkTarget::Refused(Refusal::RemoteHost("h".into()))),
        Some(crate::LinkTargetView::RefusedHost(crate::WireText::cut(
            "h"
        )))
    );
}

#[test]
fn a_link_target_over_the_wire_cap_is_dropped() {
    let file = |len| witty_core::LinkTarget::File {
        path: "/".repeat(len),
        line: None,
        col: None,
    };
    assert!(link_target_view(file(crate::MAX_LINK_BYTES)).is_some());
    assert_eq!(link_target_view(file(crate::MAX_LINK_BYTES + 1)), None);
}

/// `Dashboards` in terminal 1 wrote to `Price API` in terminal 2; the text and both names hold what a row must not.
fn mailbox() -> witty_core::messaging::Mailbox {
    use witty_core::messaging::{Mailbox, SeenAgent};
    let mut m = Mailbox::new(6);
    let [a, b] = [(1, "Dash\u{202e}boards"), (2, "Price\nAPI")].map(|(t, name)| {
        let seen = SeenAgent {
            adapter: AdapterId::new("codex").expect("adapter id"),
            agent_name: "Codex".into(),
            name: name.into(),
            tab_name: None,
            session: None,
            process: None,
            terminal: witty_core::TerminalId::from(t),
        };
        m.agent_seen(seen, witty_core::UnixMillis(1))
    });
    m.send(
        a,
        b,
        "rows\u{202e}\r\nfirst?".into(),
        witty_core::UnixMillis(5),
    )
    .expect("sent");
    m
}

#[test]
fn a_message_between_agents_reaches_the_wire_clean() {
    let m = mailbox();
    let view = message_view(&m, &m.messages()[0]);
    let party = |id, name, term| crate::PartyView {
        id,
        name: WireName::cut(name),
        agent: WireName::cut("Codex"),
        term: Some(TerminalId(term)),
    };
    assert_eq!(
        view,
        crate::AgentMessageView {
            id: 1,
            from: party(1, "Dashboards", 1),
            to: party(2, "Price API", 2),
            text: WireText::cut("rows\nfirst?"),
            at_unix_ms: 5,
            state: crate::DeliveryView::Waiting,
        }
    );
}

#[test]
fn a_message_from_witty_has_party_zero() {
    let mut m = mailbox();
    m.terminal_closed(witty_core::TerminalId::from(2), witty_core::UnixMillis(9));
    let notice = m.messages().last().expect("a notice");
    let view = message_view(&m, notice);
    assert_eq!((view.from.id, view.from.name.as_str()), (0, "Witty"));
    assert_eq!((view.from.agent.as_str(), view.from.term), ("", None));
    assert_eq!(view.to.id, 1);
    // The closed one is still named, without a terminal.
    let first = message_view(&m, &m.messages()[0]);
    assert_eq!((first.to.name.as_str(), first.to.term), ("Price API", None));
    assert_eq!(
        first.state,
        crate::DeliveryView::Failed(crate::UndeliveredView::Closed)
    );
}

/// The user's No and a sender that left are one state in core, so the wire names neither.
#[test]
fn every_delivery_state_reaches_the_wire() {
    use crate::{DeliveryView, UndeliveredView};
    use witty_core::messaging::{Delivery, Undelivered};
    for (core, wire) in [
        (Undelivered::Closed, UndeliveredView::Closed),
        (Undelivered::SessionChanged, UndeliveredView::SessionChanged),
        (Undelivered::Discarded, UndeliveredView::Discarded),
        (Undelivered::UserStopped, UndeliveredView::NotAllowed),
        (Undelivered::AgentExited, UndeliveredView::AgentExited),
        (Undelivered::Unanswered, UndeliveredView::Unanswered),
        (
            Undelivered::Wake("no such thread".into()),
            UndeliveredView::NotWoken {
                why: WireName::cut("no such thread"),
            },
        ),
    ] {
        assert_eq!(
            DeliveryView::from(&Delivery::Failed(core)),
            DeliveryView::Failed(wire)
        );
    }
    for (core, wire) in [
        (Delivery::NotSent, DeliveryView::NotSent),
        (Delivery::Waiting, DeliveryView::Waiting),
        (Delivery::Notified, DeliveryView::Notified),
        (Delivery::Read, DeliveryView::Read),
    ] {
        assert_eq!(DeliveryView::from(&core), wire);
    }
}

#[test]
fn a_terminal_that_asks_needs_the_user_whatever_its_status() {
    let mut view = TerminalView::default();
    view.status = StatusView::Working;
    assert!(!view.needs_user());
    view.agent = Some(AgentView::default());
    assert!(!view.needs_user());
    if let Some(a) = &mut view.agent {
        a.messages.asking = Some(WireName::cut("Price API"));
    }
    assert!(view.needs_user());
    assert_eq!(view.asking().map(WireName::as_str), Some("Price API"));
    view.agent = None;
    view.status = StatusView::NeedsYou;
    assert!(view.needs_user());
    assert_eq!(
        crate::asks_line("Price API"),
        "Asks: keep messaging Price API?"
    );
}

#[test]
fn a_place_is_shown_by_its_label_and_heading() {
    use crate::MAX_TITLE;
    use witty_core::Place;

    let ssh = |host: String| place_view(&Place::Ssh { host });
    let view = ssh("build-box".into()).expect("a host");
    assert_eq!(view.label, "build-box");
    assert_eq!(view.heading, "build-box");
    let staging = place_view(&Place::Database {
        program: "psql".into(),
        host: None,
        database: Some("staging".into()),
    })
    .expect("a database");
    assert_eq!(staging.label, "staging");
    assert_eq!(staging.heading, "staging (psql)");
    let long = ssh("\u{e9}".repeat(300)).expect("a long name is cut");
    assert_eq!(long.label, "\u{e9}".repeat(MAX_TITLE));
    assert_eq!(ssh(String::new()), None, "nothing to show");
    let client = Place::Database {
        program: "psql".into(),
        host: None,
        database: None,
    };
    assert_eq!(place_view(&client), None, "a client says not where it is");
}
