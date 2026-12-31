//! Every conversion between a `witty-core` value and its wire form.
//!
//! This is the one module that turns core values into wire values and back (#200). Matches here name every variant
//! of both enums, so a new variant on either side is a compile error here and nowhere else. The server keeps view
//! assembly (which title a tab shows, how a status rolls up): it reads the `Model` and the status board, then calls
//! this module for each value.
//!
//! The pairs, each as `From`/`TryFrom` impls unless noted:
//!
//! - ids: `WindowId`, `WorkspaceId`, `TabId`, `TerminalId`, `SessionId`, both ways
//! - `SplitDir`, both ways; `Layout` to `LayoutView`; `LayoutView` to `Layout` (`TryFrom`, [`LayoutError`])
//! - `Status`, `Attention`, `EntryState`, `NotifySource`, `Urgency`, `Occasion` and their views, both ways
//! - `ConsentChoice` and `ConsentChoiceCore`; `WorkspaceTarget` and `WorkspaceDest`, both ways
//! - `Branch` and `BranchView`, both ways (a name is cut to [`MAX_TITLE`](crate::MAX_TITLE) characters going to the
//!   wire)
//! - [`context_view`]: `TerminalContext` to `ContextView`, or `None` (a repo or worktree path over
//!   [`MAX_ARG`](crate::MAX_ARG) bytes gives no context, since a cut path names another folder)
//! - [`place_view`]: `Place` to `PlaceView`, or `None` (nothing to show)
//! - `AgentInfo` to `AgentView`, `ActivityEntry` to `ActivityEntryView`, `SessionRecord` to `SessionView`
//!   ([`session_views`] for a list), [`notification_view`] (a terminal's `TerminalNotification`)
//! - [`party_view`] and [`message_view`]: an agent that exchanges messages, and one message; `Delivery` to
//!   `DeliveryView`
//! - [`profile_name`]: a profile name for the wire, or `None` (never cut)
//! - `LaunchSpec` to `Launch`; its agent id goes through [`adapter_id`], so an id core rejects leaves the launch
//!   with no agent
//! - [`adapter_id`]: the one place a wire agent id becomes an `AdapterId`
//! - [`link_target_view`]: `LinkTarget` to `LinkTargetView`, or `None` (a string over
//!   [`MAX_LINK_BYTES`](crate::MAX_LINK_BYTES) gives no target: a cut URL or path names another one)
//!
//! Text and lists go to the wire through the capped types' constructors ([`WireName::cut`], [`WirePath::new`], …),
//! the only place a value is cut or dropped for its cap.

pub(crate) mod git;
pub mod hosting;
mod messages;

use witty_core::{
    ActivityEntry, AdapterId, AgentInfo, Attention, Branch, ConsentChoiceCore, EntryState, Launch,
    Layout, LinkTarget, MAX_SPLIT_DEPTH, MAX_SPLIT_RATIO, MIN_SPLIT_RATIO, NotifySource, Occasion,
    Place, Refusal, SessionRecord, Status, TerminalContext, TerminalNotification, Urgency,
    WorkspaceDest,
};

use crate::{
    ActivityEntryView, AgentView, AttentionView, BranchView, ConsentChoice, ContextView,
    EntryStateView, LaunchSpec, LayoutError, LayoutNode, LayoutView, LinkTargetView, MAX_AGENT_ID,
    MAX_CLOSED_SESSIONS, MAX_COMMAND, MAX_LAYOUT_DEPTH, MAX_NOTIFY_BODY, MAX_NOTIFY_TITLE,
    MessagesView, NotificationView, NotifySourceView, OccasionView, PlaceView, SessionView,
    SplitDir, StatusView, TerminalId, UrgencyView, WireChars, WireName, WirePath, WireText,
    WireVec, WorkspaceTarget,
};

// A layout the server builds (at most `MAX_SPLIT_DEPTH` deep) always passes the wire's depth check.
const _: () = assert!(MAX_SPLIT_DEPTH <= MAX_LAYOUT_DEPTH);
// An adapter id core accepts always fits the wire's, so `AgentView.adapter` is never cut.
const _: () = assert!(witty_core::MAX_ADAPTER_ID <= MAX_AGENT_ID);
// An activity command core keeps (at most `MAX_COMMAND_CHARS` characters of at most 4 bytes) always fits the wire's.
const _: () = assert!(witty_core::MAX_COMMAND_CHARS * 4 <= MAX_COMMAND);
// Core's notification caps are the wire's (aliases), so a notification is never cut going to the wire.
const _: () = assert!(
    witty_core::MAX_NOTIFY_TITLE == MAX_NOTIFY_TITLE
        && witty_core::MAX_NOTIFY_BODY == MAX_NOTIFY_BODY
);
// The Recently closed list is never longer than the wire's list.
const _: () = assert!(witty_core::RECENTLY_CLOSED_CAP <= MAX_CLOSED_SESSIONS);

pub use messages::{message_view, party_view};

#[cfg(test)]
mod tests;

macro_rules! wire_id {
    ($($name:ident),+) => {$(
        impl From<witty_core::$name> for crate::$name {
            fn from(id: witty_core::$name) -> Self {
                Self(id.get())
            }
        }

        impl From<crate::$name> for witty_core::$name {
            fn from(id: crate::$name) -> Self {
                Self::from(id.0)
            }
        }
    )+};
}

wire_id!(WindowId, WorkspaceId, TabId, TerminalId, SessionId);

impl From<witty_core::SplitDir> for SplitDir {
    fn from(d: witty_core::SplitDir) -> Self {
        match d {
            witty_core::SplitDir::Right => Self::Right,
            witty_core::SplitDir::Down => Self::Down,
        }
    }
}

impl From<SplitDir> for witty_core::SplitDir {
    fn from(d: SplitDir) -> Self {
        match d {
            SplitDir::Right => Self::Right,
            SplitDir::Down => Self::Down,
        }
    }
}

const _: () = assert!(crate::MAX_LAYOUT_NODES >= 2 * crate::MAX_WORKSPACE_TERMINALS - 1);

impl From<&Layout> for LayoutView {
    fn from(layout: &Layout) -> Self {
        fn push(layout: &Layout, nodes: &mut Vec<LayoutNode>) {
            match layout {
                Layout::Leaf(t) => nodes.push(LayoutNode::Leaf((*t).into())),
                Layout::Split { dir, ratio, a, b } => {
                    nodes.push(LayoutNode::Split {
                        dir: (*dir).into(),
                        ratio: *ratio,
                    });
                    push(a, nodes);
                    push(b, nodes);
                }
            }
        }
        let mut nodes = Vec::new();
        push(layout, &mut nodes);
        // The cut never happens: a tab holds at most a workspace's cap of terminals (core invariant 7), and a layout
        // of that many leaves has at most 2 * MAX_WORKSPACE_TERMINALS - 1 nodes (asserted above this impl).
        Self {
            nodes: WireVec::cut(nodes),
        }
    }
}

/// The core layout of a view, ratios clamped to the core split limits.
impl TryFrom<&LayoutView> for Layout {
    type Error = LayoutError;

    fn try_from(view: &LayoutView) -> Result<Self, LayoutError> {
        fn build(
            nodes: &[LayoutNode],
            at: &mut usize,
            depth: usize,
        ) -> Result<Layout, LayoutError> {
            if depth > MAX_LAYOUT_DEPTH {
                return Err(LayoutError::TooDeep);
            }
            let node = *nodes.get(*at).ok_or(LayoutError::Truncated)?;
            *at += 1;
            match node {
                LayoutNode::Leaf(t) => Ok(Layout::Leaf(t.into())),
                LayoutNode::Split { dir, ratio } => {
                    if !ratio.is_finite() {
                        return Err(LayoutError::BadRatio);
                    }
                    let a = build(nodes, at, depth + 1)?;
                    let b = build(nodes, at, depth + 1)?;
                    Ok(Layout::Split {
                        dir: dir.into(),
                        ratio: ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO),
                        a: Box::new(a),
                        b: Box::new(b),
                    })
                }
            }
        }
        if view.nodes.is_empty() {
            return Err(LayoutError::Empty);
        }
        let mut at = 0;
        let layout = build(&view.nodes, &mut at, 0)?;
        if at != view.nodes.len() {
            return Err(LayoutError::Trailing);
        }
        Ok(layout)
    }
}

impl From<Status> for StatusView {
    fn from(s: Status) -> Self {
        match s {
            Status::Idle => Self::Idle,
            Status::NewOutput => Self::NewOutput,
            Status::Working => Self::Working,
            Status::GoneQuiet => Self::GoneQuiet,
            Status::Done => Self::Done,
            Status::Failed => Self::Failed,
            Status::NeedsYou => Self::NeedsYou,
        }
    }
}

impl From<StatusView> for Status {
    fn from(s: StatusView) -> Self {
        match s {
            StatusView::Idle => Self::Idle,
            StatusView::NewOutput => Self::NewOutput,
            StatusView::Working => Self::Working,
            StatusView::GoneQuiet => Self::GoneQuiet,
            StatusView::Done => Self::Done,
            StatusView::Failed => Self::Failed,
            StatusView::NeedsYou => Self::NeedsYou,
        }
    }
}

impl From<Attention> for AttentionView {
    fn from(a: Attention) -> Self {
        match a {
            Attention::Normal => Self::Normal,
            Attention::Muted => Self::Muted,
            Attention::Watched => Self::Watched,
        }
    }
}

impl From<AttentionView> for Attention {
    fn from(a: AttentionView) -> Self {
        match a {
            AttentionView::Normal => Self::Normal,
            AttentionView::Muted => Self::Muted,
            AttentionView::Watched => Self::Watched,
        }
    }
}

impl From<EntryState> for EntryStateView {
    fn from(s: EntryState) -> Self {
        match s {
            EntryState::Running => Self::Running,
            EntryState::Passed => Self::Passed,
            EntryState::Failed { exit } => Self::Failed { exit },
            EntryState::Interrupted => Self::Interrupted,
        }
    }
}

impl From<EntryStateView> for EntryState {
    fn from(s: EntryStateView) -> Self {
        match s {
            EntryStateView::Running => Self::Running,
            EntryStateView::Passed => Self::Passed,
            EntryStateView::Failed { exit } => Self::Failed { exit },
            EntryStateView::Interrupted => Self::Interrupted,
        }
    }
}

impl From<NotifySource> for NotifySourceView {
    fn from(s: NotifySource) -> Self {
        match s {
            NotifySource::Osc9 => Self::Osc9,
            NotifySource::Osc99 => Self::Osc99,
            NotifySource::Osc777 => Self::Osc777,
        }
    }
}

impl From<NotifySourceView> for NotifySource {
    fn from(s: NotifySourceView) -> Self {
        match s {
            NotifySourceView::Osc9 => Self::Osc9,
            NotifySourceView::Osc99 => Self::Osc99,
            NotifySourceView::Osc777 => Self::Osc777,
        }
    }
}

impl From<Urgency> for UrgencyView {
    fn from(u: Urgency) -> Self {
        match u {
            Urgency::Low => Self::Low,
            Urgency::Normal => Self::Normal,
            Urgency::Critical => Self::Critical,
        }
    }
}

impl From<UrgencyView> for Urgency {
    fn from(u: UrgencyView) -> Self {
        match u {
            UrgencyView::Low => Self::Low,
            UrgencyView::Normal => Self::Normal,
            UrgencyView::Critical => Self::Critical,
        }
    }
}

impl From<Occasion> for OccasionView {
    fn from(o: Occasion) -> Self {
        match o {
            Occasion::Always => Self::Always,
            Occasion::Unfocused => Self::Unfocused,
            Occasion::Invisible => Self::Invisible,
        }
    }
}

impl From<OccasionView> for Occasion {
    fn from(o: OccasionView) -> Self {
        match o {
            OccasionView::Always => Self::Always,
            OccasionView::Unfocused => Self::Unfocused,
            OccasionView::Invisible => Self::Invisible,
        }
    }
}

impl From<ConsentChoice> for ConsentChoiceCore {
    fn from(c: ConsentChoice) -> Self {
        match c {
            ConsentChoice::Add => Self::Add,
            ConsentChoice::NotNow => Self::NotNow,
            ConsentChoice::Never => Self::Never,
        }
    }
}

impl From<ConsentChoiceCore> for ConsentChoice {
    fn from(c: ConsentChoiceCore) -> Self {
        match c {
            ConsentChoiceCore::Add => Self::Add,
            ConsentChoiceCore::NotNow => Self::NotNow,
            ConsentChoiceCore::Never => Self::Never,
        }
    }
}

impl From<&WorkspaceTarget> for WorkspaceDest {
    fn from(t: &WorkspaceTarget) -> Self {
        match t {
            WorkspaceTarget::Existing(id) => Self::Existing((*id).into()),
            WorkspaceTarget::New => Self::New,
            WorkspaceTarget::Repo => Self::Repo,
        }
    }
}

impl From<WorkspaceDest> for WorkspaceTarget {
    fn from(d: WorkspaceDest) -> Self {
        match d {
            WorkspaceDest::Existing(id) => Self::Existing(id.into()),
            WorkspaceDest::New => Self::New,
            WorkspaceDest::Repo => Self::Repo,
        }
    }
}

impl From<&Branch> for BranchView {
    fn from(b: &Branch) -> Self {
        match b {
            Branch::Named(b) => Self::Named(WireName::cut(b)),
            Branch::Detached(id) => Self::Detached(WireName::cut(id)),
            Branch::Unknown => Self::Unknown,
        }
    }
}

impl From<BranchView> for Branch {
    fn from(b: BranchView) -> Self {
        match b {
            BranchView::Named(b) => Self::Named(b.into_string()),
            BranchView::Detached(id) => Self::Detached(id.into_string()),
            BranchView::Unknown => Self::Unknown,
        }
    }
}

/// A terminal's context as clients see it: its git context, or `None` outside a repository. Names are cut to the
/// wire's caps ([`WireName::cut`]); a repo id or worktree path longer than the wire carries gives no context at all
/// ([`WirePath::new`]).
#[must_use]
pub fn context_view(ctx: &TerminalContext) -> Option<ContextView> {
    let git = ctx.git.as_ref()?;
    Some(ContextView {
        repo: WirePath::new(git.repo.as_str())?,
        repo_name: WireName::cut(git.repo_name.as_str()),
        worktree: match &git.worktree {
            Some(w) => Some(WirePath::new(w.as_str())?),
            None => None,
        },
        branch: BranchView::from(&git.branch),
    })
}

/// Where a terminal's front program works, on the wire; `None` for a place with an empty label.
#[must_use]
pub fn place_view(place: &Place) -> Option<PlaceView> {
    let label = place.label();
    (!label.is_empty()).then(|| PlaceView {
        label: WireName::cut(label),
        heading: WireName::cut(place.heading()),
    })
}

impl From<&AgentInfo> for AgentView {
    /// A detected agent on the wire. What it has to do with messages is not in `a`: the server fills it in.
    fn from(a: &AgentInfo) -> Self {
        Self {
            adapter: WireText::cut(a.adapter.as_str()),
            name: WireName::cut(a.name.as_str()),
            icon: a.icon,
            title: a.title.as_deref().map(WireName::cut),
            // Core bounds a session id to the wire's cap; an id is never cut.
            session_id: a
                .session
                .as_ref()
                .and_then(|s| WireText::try_new(s.as_str()).ok()),
            messages: MessagesView::default(),
        }
    }
}

impl From<&ActivityEntry> for ActivityEntryView {
    /// An activity entry on the wire (its output goes separately, on request).
    fn from(e: &ActivityEntry) -> Self {
        Self {
            id: e.id.get(),
            command: WireText::cut(e.command.as_str()),
            state: e.state.into(),
            started_unix_ms: e.started_unix_ms,
            duration_ms: e.duration_ms,
            output_bytes: u32::try_from(e.output.len()).unwrap_or(u32::MAX),
            output_truncated: e.output_truncated,
        }
    }
}

/// Terminal `t`'s notification on the wire.
#[must_use]
pub fn notification_view(t: witty_core::TerminalId, n: &TerminalNotification) -> NotificationView {
    NotificationView {
        term: TerminalId::from(t),
        source: n.source().into(),
        title: n.title().map(WireChars::cut),
        body: WireChars::cut(n.body()),
        urgency: n.urgency().map(Into::into),
        occasion: n.occasion().map(Into::into),
    }
}

impl From<&SessionRecord> for SessionView {
    /// A closed session on the wire. A folder, command or profile name the wire cannot carry is left out, never cut
    /// (a record loaded from an old file may hold one); the title is cut.
    fn from(r: &SessionRecord) -> Self {
        Self {
            id: r.id.into(),
            title: WireName::cut(r.title.as_str()),
            cwd: r.cwd.as_deref().and_then(WirePath::new),
            last_command: r
                .last_command
                .as_deref()
                .and_then(|c| WireText::try_new(c).ok()),
            profile: r.profile.as_deref().and_then(profile_name),
        }
    }
}

/// The Recently closed list, newest first (core keeps no more than the wire carries).
#[must_use]
pub fn session_views(records: &[SessionRecord]) -> WireVec<SessionView, MAX_CLOSED_SESSIONS> {
    WireVec::cut(records.iter().map(SessionView::from).collect())
}

/// A profile name for the wire; `None` when it is over [`MAX_TITLE`](crate::MAX_TITLE) characters or holds a NUL. Never cut: a cut
/// name names another profile (or none), and a split would launch it.
#[must_use]
pub fn profile_name(name: &str) -> Option<WireName> {
    if name.contains('\0') {
        return None;
    }
    WireName::try_new(name).ok()
}

/// The core adapter id of a wire agent id; `None` when core rejects it. The caller says why it matters (the
/// server logs it).
#[must_use]
pub fn adapter_id(s: &str) -> Option<AdapterId> {
    AdapterId::new(s).ok()
}

/// `target` for the wire; `None` when a string in it is over [`MAX_LINK_BYTES`](crate::MAX_LINK_BYTES), which a
/// client refuses. A URL, path, scheme or host is never cut: a cut one names another.
#[must_use]
pub fn link_target_view(target: LinkTarget) -> Option<LinkTargetView> {
    Some(match target {
        LinkTarget::Url(url) => LinkTargetView::Url(WireText::try_new(url).ok()?),
        LinkTarget::File { path, line, col } => LinkTargetView::File {
            path: WireText::try_new(path).ok()?,
            line,
            col,
        },
        LinkTarget::Refused(Refusal::Scheme(scheme)) => {
            LinkTargetView::RefusedScheme(WireText::try_new(scheme).ok()?)
        }
        LinkTarget::Refused(Refusal::RemoteHost(host)) => {
            LinkTargetView::RefusedHost(WireText::try_new(host).ok()?)
        }
    })
}

impl From<&LaunchSpec> for Launch {
    /// The model's launch for a client's resolved profile. An agent id core rejects leaves the launch with no
    /// agent ([`adapter_id`]). The folder is chosen separately.
    fn from(spec: &LaunchSpec) -> Self {
        Self {
            command: spec
                .command
                .iter()
                .map(|arg| arg.as_str().to_owned())
                .collect(),
            env: spec
                .env
                .iter()
                .map(|(key, value)| (key.as_str().to_owned(), value.as_str().to_owned()))
                .collect(),
            shell_integration: Some(spec.shell_integration),
            profile: Some(spec.profile.as_str().to_owned()).filter(|p| !p.is_empty()),
            agent: spec.agent.as_deref().and_then(adapter_id),
        }
    }
}

impl From<witty_core::GitPage> for crate::GitPageView {
    fn from(page: witty_core::GitPage) -> Self {
        match page {
            witty_core::GitPage::Auto => Self::Auto,
            witty_core::GitPage::Changes => Self::Changes,
            witty_core::GitPage::History => Self::History,
            witty_core::GitPage::Browser => Self::Browser,
        }
    }
}

impl From<crate::GitPageView> for witty_core::GitPage {
    fn from(page: crate::GitPageView) -> Self {
        match page {
            crate::GitPageView::Auto => Self::Auto,
            crate::GitPageView::Changes => Self::Changes,
            crate::GitPageView::History => Self::History,
            crate::GitPageView::Browser => Self::Browser,
        }
    }
}

impl From<&witty_core::TabContent> for crate::TabContentView {
    fn from(content: &witty_core::TabContent) -> Self {
        match content {
            witty_core::TabContent::Terminals { layout, focused } => Self::Terminals {
                layout: layout.into(),
                focused: (*focused).into(),
            },
            witty_core::TabContent::Git(git) => Self::Git {
                folder: git.folder.as_deref().and_then(WirePath::new),
                source: git.source.map(Into::into),
                page: git.page.into(),
            },
        }
    }
}
