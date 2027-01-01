//! Plain data types of the server-side model.

use crate::agent::{AdapterId, AgentSessionId};
use crate::command::CommandState;
use crate::context::{RepoId, TerminalContext};
use crate::ids::{TabId, TerminalId, WindowId, WorkspaceId};
use crate::layout::Layout;
use crate::program::Place;
use crate::saved::SavedTerminal;
use crate::session::SessionRecord;
use crate::time::UnixSeconds;

/// A terminal's working folder and how it is known.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Cwd {
    /// Not known.
    #[default]
    Unknown,
    /// Known only from outside the shell: the folder it started in, or the
    /// last folder the OS reported for it. May be stale.
    Observed(String),
    /// Reported by the shell (OSC 7), or by a program in front of it, such as a nested shell; current until the next
    /// report, or until that program is gone ([`Model::shell_is_back`](crate::Model::shell_is_back)).
    Reported(String),
}

impl Cwd {
    /// The folder, however it is known; `None` when [`Cwd::Unknown`].
    #[must_use]
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::Unknown => None,
            Self::Observed(p) | Self::Reported(p) => Some(p),
        }
    }

    /// The folder reported by the shell, else the live folder, else the last one observed.
    /// A shell report takes precedence without calling `live`.
    #[must_use]
    pub fn current(&self, live: impl FnOnce() -> Option<String>) -> Option<String> {
        match self {
            Self::Reported(path) => Some(path.clone()),
            Self::Observed(path) => live().or_else(|| Some(path.clone())),
            Self::Unknown => live(),
        }
    }

    /// Whether the folder was reported (OSC 7).
    #[must_use]
    pub fn is_reported(&self) -> bool {
        matches!(self, Self::Reported(_))
    }
}

/// How much a terminal's activity should draw the user's attention.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Attention {
    /// The default.
    #[default]
    Normal,
    /// The user does not want to be told about this terminal.
    Muted,
    /// The user wants to be told about this terminal.
    Watched,
}

/// What the model knows about one terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalInfo {
    /// The terminal's id.
    pub id: TerminalId,
    /// Last title reported by the program.
    pub title: String,
    /// Where its front program works, when that is not here, or only which database client it is. Never saved.
    pub place: Option<Place>,
    /// Whether [`title`](Self::title) was set from there, not by the local shell.
    pub title_from_place: bool,
    /// Last known working folder and how it is known.
    pub cwd: Cwd,
    /// The folder known before a program in front of the shell reported [`cwd`](Self::cwd), when the shell itself has
    /// reported none: what its folder goes back to once that program is gone. `None` for any other folder.
    pub(crate) cwd_behind: Option<Cwd>,
    /// Witty loads its integration script into the shell. That script takes the nonce out of the environment before
    /// anything else runs, so a mark with the nonce is the shell's own. It reports its folder with each prompt's mark.
    pub(crate) integrated: bool,
    /// The shell's command cycle, from integration marks.
    pub command: CommandState,
    /// The profile the terminal was launched from, if any.
    pub profile: Option<String>,
    /// The adapter the terminal was launched for, if any.
    pub agent: Option<AdapterId>,
    /// The program and arguments it was launched with; empty for the shell.
    pub launched: Vec<String>,
    /// A command restored with its workspace and held behind the re-run prompt (ADR-0034), until the user runs or
    /// dismisses it.
    pub held: Option<String>,
    /// The terminal's context; `None` until the first answer.
    pub context: Option<TerminalContext>,
    /// The agent detected in the terminal, if any.
    pub detected: Option<AgentInfo>,
    /// Which agent still describes this terminal for Recently Closed.
    pub(crate) recent_agent: RecentAgent,
    /// How much the terminal's activity should draw attention.
    pub attention: Attention,
    /// The closed or saved session it was started from, or is taken over with, until its start is known
    /// (`Model::start_known`): a failed start or take-over puts it back. `None` for any other terminal.
    pub(crate) origin: Option<Box<Origin>>,
}

impl TerminalInfo {
    /// Whether the folder was reported by a program in front of a shell that reports none, such as a nested shell. It
    /// says nothing of the shell's own folder.
    #[must_use]
    pub fn cwd_is_programs(&self) -> bool {
        self.cwd_behind.is_some()
    }

    /// The shell's own folder: [`cwd`](Self::cwd), unless a program in front reported that one.
    #[must_use]
    pub fn shell_cwd(&self) -> &Cwd {
        self.cwd_behind.as_ref().unwrap_or(&self.cwd)
    }
}

/// The agent host and shell report independently. A new command can arrive before the old agent's end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RecentAgent {
    /// Use the live detection, if any.
    Current,
    /// The agent returned to the prompt.
    Ended(Box<AgentInfo>),
    /// The shell started another command since the last detection.
    Superseded,
}

/// The session a terminal was started from, or is taken over with, which goes back to Recently closed if that fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    /// A record taken from Recently closed.
    Closed(SessionRecord),
    /// A terminal of a saved workspace.
    Saved(SavedTerminal),
}

/// An agent detected in a terminal, and what it has said about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentInfo {
    /// The adapter that claimed the terminal.
    pub adapter: AdapterId,
    /// The adapter's name for the user.
    pub name: String,
    /// The adapter's optional icon.
    pub icon: Option<crate::AgentIcon>,
    /// The agent's own title for its work (its session name), once reported.
    pub title: Option<String>,
    /// The agent's session id, once known.
    pub session: Option<AgentSessionId>,
}

/// What to start in a new terminal. The default is the server's shell.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Launch {
    /// Program and arguments; empty means the server's shell.
    pub command: Vec<String>,
    /// Extra environment, applied before the server's own variables.
    pub env: Vec<(String, String)>,
    /// Shell integration on or off; `None` means the server's default.
    pub shell_integration: Option<bool>,
    /// Name of the profile the launch came from.
    pub profile: Option<String>,
    /// The adapter the launch names, if any.
    pub agent: Option<AdapterId>,
}

/// What a Git tab shows. A new tab chooses a page from the first status snapshot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GitPage {
    /// Changes for a dirty worktree, history otherwise.
    #[default]
    Auto,
    /// The index and working tree.
    Changes,
    /// The revision graph.
    History,
    /// A full-tab file tree at the current commit.
    Browser,
}

/// A pinned local folder or an unbound repository picker. A path is never a grant of trust.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitTab {
    /// Candidate worktree root or bare repository. None opens the picker.
    pub folder: Option<String>,
    /// Preferred return terminal, only while it still belongs to this worktree.
    pub source: Option<TerminalId>,
    /// Last page chosen by the user.
    pub page: GitPage,
}

impl GitTab {
    /// Opens at the default page for the repository.
    #[must_use]
    pub fn new(folder: Option<String>, source: Option<TerminalId>) -> Self {
        Self {
            folder,
            source,
            page: GitPage::Auto,
        }
    }
}

/// A tab has either a focused split tree or a Git view. A saved tab uses a saved tree and a leaf index.
#[derive(Clone, Debug, PartialEq)]
pub enum TabContent<L = Layout, F = TerminalId> {
    /// Terminal panes.
    Terminals {
        /// Nonempty split tree.
        layout: L,
        /// Focused leaf.
        focused: F,
    },
    /// A Git client with no terminal.
    Git(GitTab),
}

/// A tab in a workspace.
#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    /// Alternative presentation for members of the canonical split tree.
    pub layers: Vec<(TerminalId, crate::PaneLayer)>,
    /// The tab's id.
    pub id: TabId,
    /// The tab's contents.
    pub content: TabContent,
    /// A user-chosen title overriding the default title.
    pub custom_title: Option<String>,
}

impl Tab {
    pub(crate) fn single(id: TabId, focused: TerminalId) -> Self {
        Self {
            layers: Vec::new(),
            id,
            content: TabContent::Terminals {
                layout: Layout::leaf(focused),
                focused,
            },
            custom_title: None,
        }
    }

    /// Terminal panes, in reading order. A Git tab holds none.
    #[must_use]
    pub fn terminals(&self) -> Vec<TerminalId> {
        self.layout().map_or_default(Layout::terminals)
    }

    /// The terminal tree when this is a terminal tab.
    #[must_use]
    pub fn layout(&self) -> Option<&Layout> {
        match &self.content {
            TabContent::Terminals { layout, .. } => Some(layout),
            TabContent::Git(_) => None,
        }
    }

    /// The focused pane of a terminal tab.
    #[must_use]
    pub fn focused(&self) -> Option<TerminalId> {
        match self.content {
            TabContent::Terminals { focused, .. } => Some(focused),
            TabContent::Git(_) => None,
        }
    }

    /// The Git view when this is a Git tab.
    #[must_use]
    pub fn git(&self) -> Option<&GitTab> {
        match &self.content {
            TabContent::Git(git) => Some(git),
            TabContent::Terminals { .. } => None,
        }
    }
}

/// Maximum Git tabs per workspace, independent of the number of terminals.
pub const MAX_GIT_TABS: usize = 128;

/// The longest display name (a tab title, a profile name, a repo or branch name), in characters. The wire
/// refuses a longer one, so every producer cuts to it.
pub const MAX_DISPLAY_NAME: usize = 256;

/// The most terminals one workspace holds, its scratch terminal included: invariant 7 of [`Model`](crate::Model).
/// Every operation that would add a terminal past it is refused
/// ([`Effect::WorkspaceFull`](crate::Effect::WorkspaceFull)), and a restore splits at it, so a workspace's view always
/// fits the wire.
pub const MAX_WORKSPACE_TERMINALS: usize = 1024;

/// The longest workspace name, in characters. Names are cut to it, so a
/// workspace's name always fits on the wire.
pub const MAX_WORKSPACE_NAME: usize = 256;

/// `s` cut to at most `max` characters (on a character boundary).
pub(crate) fn cut_chars(s: &str, max: usize) -> &str {
    s.char_indices().nth(max).map_or(s, |(i, _)| &s[..i])
}

/// A workspace: tabs shown in at most one window.
#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    /// The workspace's id.
    pub id: WorkspaceId,
    /// Display name: a generated two-word name (`brave-otter`) until renamed or adopted by a repo; at
    /// most [`MAX_WORKSPACE_NAME`] characters.
    pub name: String,
    /// The repo this workspace belongs to, if any (see `Model::adopt_repo`).
    pub repo: Option<RepoId>,
    /// Directory explicitly chosen at creation. Its repository stays fixed across shell directory changes.
    pub directory: Option<String>,
    /// Whether the user named the workspace; a renamed name is never replaced.
    pub renamed: bool,
    /// Tabs in display order.
    pub tabs: Vec<Tab>,
    /// Index of the active tab into `tabs`.
    pub active_tab: usize,
    /// The window showing this workspace, if attached.
    pub shown_in: Option<WindowId>,
    /// While inactive, the window whose switcher still holds this workspace.
    pub parked_in: Option<WindowId>,
    /// Unix time of the last detach, if detached.
    pub detached_at: Option<UnixSeconds>,
    /// The window's drop-down terminal, if one is running.
    pub scratch: Option<Scratch>,
}

/// A window's drop-down terminal. It belongs to the workspace, so it detaches with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scratch {
    /// The scratch terminal.
    pub terminal: TerminalId,
    /// Whether it is dropped down over the active tab.
    pub shown: bool,
}

impl Workspace {
    pub(crate) fn git_count(&self) -> usize {
        self.tabs.iter().filter(|tab| tab.git().is_some()).count()
    }

    /// Every terminal in the workspace: tabs in order (layout reading order), then the scratch terminal.
    #[must_use]
    pub fn terminals(&self) -> Vec<TerminalId> {
        let mut out: Vec<TerminalId> = self.tabs.iter().flat_map(Tab::terminals).collect();
        out.extend(self.scratch.map(|s| s.terminal));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::Cwd;

    #[test]
    fn the_current_folder_is_the_reported_one_then_the_live_one_then_the_last() {
        let reported = Cwd::Reported("/shell".into());
        assert_eq!(
            reported.current(|| panic!("read despite OSC 7")).as_deref(),
            Some("/shell")
        );
        let last = Cwd::Observed("/last".into());
        let live = || Some("/live".to_owned());
        assert_eq!(last.current(live).as_deref(), Some("/live"));
        assert_eq!(last.current(|| None).as_deref(), Some("/last"));
        assert_eq!(Cwd::Unknown.current(live).as_deref(), Some("/live"));
        assert_eq!(Cwd::Unknown.current(|| None), None);
    }
}
