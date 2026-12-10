//! Every conversion between a `jetty-core` value and its wire form.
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
//! - `Branch` and `BranchView`, both ways (a name is cut to [`MAX_TITLE`] characters going to the wire)
//! - [`context_view`]: `TerminalContext` to `ContextView`, or `None` (a repo or worktree path over [`MAX_ARG`]
//!   bytes gives no context, since a cut path names another folder)
//! - `AgentInfo` to `AgentView`, `ActivityEntry` to `ActivityEntryView`, `SessionRecord` to `SessionView`
//!   ([`session_views`] for a list), [`notification_view`] (a terminal's `TerminalNotification`)
//! - `LaunchSpec` to `Launch`; its agent id goes through [`adapter_id`], so an id core rejects leaves the launch
//!   with no agent
//! - [`adapter_id`]: the one place a wire agent id becomes an `AdapterId`
//! - [`link_target_view`]: `LinkTarget` to `LinkTargetView`, or `None` (a string over [`MAX_LINK_BYTES`] gives no
//!   target: a cut URL or path names another one)
//!
//! [`wire_name`] and [`wire_path`] are the cuts the views above use; the capped wire types replace them.

use jetty_core::{
    ActivityEntry, AdapterId, AgentInfo, Attention, Branch, ConsentChoiceCore, EntryState, Launch,
    Layout, LinkTarget, MAX_SPLIT_DEPTH, MAX_SPLIT_RATIO, MIN_SPLIT_RATIO, NotifySource, Occasion,
    Refusal, SessionRecord, Status, TerminalContext, TerminalNotification, Urgency, WorkspaceDest,
};

use crate::{
    ActivityEntryView, AgentView, AttentionView, BranchView, ConsentChoice, ContextView,
    EntryStateView, LaunchSpec, LayoutError, LayoutNode, LayoutView, LinkTargetView, MAX_ARG,
    MAX_LAYOUT_DEPTH, MAX_LINK_BYTES, MAX_TITLE, NotificationView, NotifySourceView, OccasionView,
    SessionView, SplitDir, StatusView, TerminalId, UrgencyView, WorkspaceTarget,
};

// A layout the server builds (at most `MAX_SPLIT_DEPTH` deep) always passes the wire's depth check.
const _: () = assert!(MAX_SPLIT_DEPTH <= MAX_LAYOUT_DEPTH);

#[cfg(test)]
mod tests;

macro_rules! wire_id {
    ($($name:ident),+) => {$(
        impl From<jetty_core::$name> for crate::$name {
            fn from(id: jetty_core::$name) -> Self {
                Self(id.get())
            }
        }

        impl From<crate::$name> for jetty_core::$name {
            fn from(id: crate::$name) -> Self {
                Self::from(id.0)
            }
        }
    )+};
}

wire_id!(WindowId, WorkspaceId, TabId, TerminalId, SessionId);

impl From<jetty_core::SplitDir> for SplitDir {
    fn from(d: jetty_core::SplitDir) -> Self {
        match d {
            jetty_core::SplitDir::Right => Self::Right,
            jetty_core::SplitDir::Down => Self::Down,
        }
    }
}

impl From<SplitDir> for jetty_core::SplitDir {
    fn from(d: SplitDir) -> Self {
        match d {
            SplitDir::Right => Self::Right,
            SplitDir::Down => Self::Down,
        }
    }
}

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
        Self { nodes }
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

/// `s` cut to the wire's longest display name, [`MAX_TITLE`] characters (git accepts longer branch names, and
/// folder names can be longer).
#[must_use]
pub fn wire_name(s: &str) -> String {
    s.char_indices()
        .nth(MAX_TITLE)
        .map_or(s, |(i, _)| &s[..i])
        .to_owned()
}

/// A repo id or worktree path for the wire; `None` when it is longer than the wire carries ([`MAX_ARG`] bytes): a
/// cut path would name another folder.
#[must_use]
pub fn wire_path(s: &str) -> Option<String> {
    (s.len() <= MAX_ARG).then(|| s.to_owned())
}

impl From<&Branch> for BranchView {
    fn from(b: &Branch) -> Self {
        match b {
            Branch::Named(b) => Self::Named(wire_name(b)),
            Branch::Detached(id) => Self::Detached(wire_name(id)),
            Branch::Unknown => Self::Unknown,
        }
    }
}

impl From<BranchView> for Branch {
    fn from(b: BranchView) -> Self {
        match b {
            BranchView::Named(b) => Self::Named(b),
            BranchView::Detached(id) => Self::Detached(id),
            BranchView::Unknown => Self::Unknown,
        }
    }
}

/// A terminal's context as clients see it: its git context, or `None` outside a repository. Names are cut to the
/// wire's caps ([`wire_name`]); a repo id or worktree path longer than the wire carries gives no context at all
/// ([`wire_path`]).
#[must_use]
pub fn context_view(ctx: &TerminalContext) -> Option<ContextView> {
    let git = ctx.git.as_ref()?;
    Some(ContextView {
        repo: wire_path(git.repo.as_str())?,
        repo_name: wire_name(&git.repo_name),
        worktree: match &git.worktree {
            Some(w) => Some(wire_path(w)?),
            None => None,
        },
        branch: BranchView::from(&git.branch),
    })
}

impl From<&AgentInfo> for AgentView {
    /// A detected agent on the wire.
    fn from(a: &AgentInfo) -> Self {
        Self {
            adapter: a.adapter.as_str().to_owned(),
            name: a.name.clone(),
            title: a.title.clone(),
            session_id: a.session.as_ref().map(|s| s.as_str().to_owned()),
        }
    }
}

impl From<&ActivityEntry> for ActivityEntryView {
    /// An activity entry on the wire (its output goes separately, on request).
    fn from(e: &ActivityEntry) -> Self {
        Self {
            id: e.id.get(),
            command: e.command.clone(),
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
pub fn notification_view(t: jetty_core::TerminalId, n: &TerminalNotification) -> NotificationView {
    NotificationView {
        term: TerminalId::from(t),
        source: n.source.into(),
        title: n.title.clone(),
        body: n.body.clone(),
        urgency: n.urgency.map(Into::into),
        occasion: n.occasion.map(Into::into),
    }
}

impl From<&SessionRecord> for SessionView {
    fn from(r: &SessionRecord) -> Self {
        Self {
            id: r.id.into(),
            title: r.title.clone(),
            cwd: r.cwd.clone(),
            last_command: r.last_command.clone(),
            profile: r.profile.clone(),
        }
    }
}

/// The Recently closed list, newest first.
#[must_use]
pub fn session_views(records: &[SessionRecord]) -> Vec<SessionView> {
    records.iter().map(SessionView::from).collect()
}

/// The core adapter id of a wire agent id; `None` when core rejects it. The caller says why it matters (the
/// server logs it).
#[must_use]
pub fn adapter_id(s: &str) -> Option<AdapterId> {
    AdapterId::new(s).ok()
}

/// `target` for the wire; `None` when a string in it is over [`MAX_LINK_BYTES`], which a client refuses. A URL or
/// path is never cut: a cut one names another.
#[must_use]
pub fn link_target_view(target: LinkTarget) -> Option<LinkTargetView> {
    let (LinkTarget::Url(text)
    | LinkTarget::File { path: text, .. }
    | LinkTarget::Refused(Refusal::Scheme(text) | Refusal::RemoteHost(text))) = &target;
    if text.len() > MAX_LINK_BYTES {
        return None;
    }
    Some(match target {
        LinkTarget::Url(url) => LinkTargetView::Url(url),
        LinkTarget::File { path, line, col } => LinkTargetView::File { path, line, col },
        LinkTarget::Refused(Refusal::Scheme(scheme)) => LinkTargetView::RefusedScheme(scheme),
        LinkTarget::Refused(Refusal::RemoteHost(host)) => LinkTargetView::RefusedHost(host),
    })
}

impl From<&LaunchSpec> for Launch {
    /// The model's launch for a client's resolved profile. An agent id core rejects leaves the launch with no
    /// agent ([`adapter_id`]). The folder is chosen separately.
    fn from(spec: &LaunchSpec) -> Self {
        Self {
            command: spec.command.clone(),
            env: spec.env.clone(),
            shell_integration: Some(spec.shell_integration),
            profile: Some(spec.profile.clone()).filter(|p| !p.is_empty()),
            agent: spec.agent.as_deref().and_then(adapter_id),
        }
    }
}
