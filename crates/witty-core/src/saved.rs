//! Saved workspace layouts: what the server keeps on disk so a crash, reboot or upgrade can bring the workspaces back
//! as detached workspaces with fresh shells (ADR-0034), or with the programs a server taken over after a crash still
//! runs (ADR-0037). Pure data; the file format lives in `witty-persist`.

use crate::agent::{AdapterId, AgentSessionId};
use crate::command::is_valid_command_text;
use crate::context::RepoId;
use crate::ids::{SessionId, TabId, TerminalId, WorkspaceId};
use crate::layout::{MAX_SPLIT_DEPTH, SplitDir};
use crate::lifecycle::DEFAULT_TITLE;
use crate::model::TabContent;
use crate::session::{AgentSessionRef, SessionRecord};
use crate::time::UnixSeconds;

/// Every workspace to restore, most recently used last (a plain launch reattaches the last one first).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SavedLayout {
    /// The workspaces, most recently used last.
    pub workspaces: Vec<SavedWorkspace>,
}

/// One saved workspace.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedWorkspace {
    /// Its id when it was saved; a restore keeps it, so a window of the saved server can attach by it. `None` in a
    /// layout saved before ids were kept.
    pub id: Option<WorkspaceId>,
    /// Its name.
    pub name: String,
    /// Whether the user named it (a renamed name is never replaced).
    pub renamed: bool,
    /// The repo it belongs to, if any.
    pub repo: Option<RepoId>,
    /// Directory explicitly chosen at creation. Its repository stays fixed across shell directory changes.
    pub directory: Option<String>,
    /// Its tabs in display order.
    pub tabs: Vec<SavedTab>,
    /// Index of the active tab.
    pub active_tab: usize,
    /// Its scratch terminal, if one was running (restored hidden).
    pub scratch: Option<SavedTerminal>,
    /// Whether a window showed it when the layout was saved. `false` in a layout saved before this was recorded.
    pub shown: bool,
}

/// One saved tab.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedTab {
    /// Layer metadata by leaf index. Never reuse a restored terminal id as a position.
    pub layers: Vec<(usize, crate::PaneLayer)>,
    /// Its id when it was saved; a restore keeps it. `None` in a layout saved before ids were kept.
    pub id: Option<TabId>,
    /// Split tree and focused leaf index or a Git target with no terminal state.
    pub content: TabContent<SavedPane, usize>,
    /// A user-chosen title, if any.
    pub custom_title: Option<String>,
}

impl SavedTab {
    /// Whether a restore brings this tab back, room allowing: its tree is at most [`MAX_SPLIT_DEPTH`] splits deep. A
    /// deeper tab is skipped whole (`Model::restore`).
    #[must_use]
    pub fn restorable(&self) -> bool {
        self.tree()
            .is_none_or(|tree| tree.depth() <= MAX_SPLIT_DEPTH)
    }

    /// The saved terminal layout, if any.
    #[must_use]
    pub fn tree(&self) -> Option<&SavedPane> {
        match &self.content {
            TabContent::Terminals { layout, .. } => Some(layout),
            TabContent::Git(_) => None,
        }
    }

    /// The saved terminal layout for an in-place edit, if any.
    pub fn tree_mut(&mut self) -> Option<&mut SavedPane> {
        match &mut self.content {
            TabContent::Terminals { layout, .. } => Some(layout),
            TabContent::Git(_) => None,
        }
    }

    /// Terminals held by this tab in reading order.
    #[must_use]
    pub fn terminals(&self) -> Vec<&SavedTerminal> {
        self.tree().map_or_default(SavedPane::terminals)
    }
}

/// A saved split tree, the shape of [`crate::Layout`] with terminals in its leaves.
#[derive(Clone, Debug, PartialEq)]
pub enum SavedPane {
    /// One terminal.
    Leaf(SavedTerminal),
    /// Two subtrees divided along `dir`; `ratio` is the share of `a`.
    Split {
        /// Split direction.
        dir: SplitDir,
        /// Share of the area given to `a`.
        ratio: f32,
        /// First (left/top) subtree.
        a: Box<SavedPane>,
        /// Second (right/bottom) subtree.
        b: Box<SavedPane>,
    },
}

impl SavedPane {
    /// How many splits the deepest terminal sits in (0 for a lone terminal).
    #[must_use]
    pub fn depth(&self) -> usize {
        match self {
            Self::Leaf(_) => 0,
            Self::Split { a, b, .. } => 1 + a.depth().max(b.depth()),
        }
    }

    /// The terminals in reading order.
    #[must_use]
    pub fn terminals(&self) -> Vec<&SavedTerminal> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect<'a>(&'a self, out: &mut Vec<&'a SavedTerminal>) {
        match self {
            Self::Leaf(t) => out.push(t),
            Self::Split { a, b, .. } => {
                a.collect(out);
                b.collect(out);
            }
        }
    }
}

/// What is saved about one terminal. Never its screen or scrollback.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedTerminal {
    /// Its id when it was saved, so a server that takes over its program after a crash puts it back in this place
    /// (ADR-0037). `None` in a layout saved before ids were kept.
    pub id: Option<TerminalId>,
    /// Its working folder.
    pub cwd: Option<String>,
    /// Its last title.
    pub title: String,
    /// The profile it was launched from.
    pub profile: Option<String>,
    /// The program and arguments it was launched with; empty for the shell.
    pub command: Vec<String>,
    /// The agent in it, if one was detected or launched.
    pub agent: Option<SavedAgent>,
    /// The trusted command its shell was running (shell integration).
    pub running: Option<String>,
    /// A command restored before and still held, not yet run or dismissed.
    pub held: Option<String>,
}

/// The agent a saved terminal ran.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedAgent {
    /// The adapter that knows it.
    pub adapter: AdapterId,
    /// Its own session, once known.
    pub session: Option<AgentSessionId>,
}

impl SavedTerminal {
    /// The command still held for this terminal from before: `held` when it is valid command text, else `None`. A
    /// terminal whose program still runs holds only this: nothing else is re-run behind it.
    #[must_use]
    pub fn still_held(&self) -> Option<String> {
        self.held.clone().filter(|c| usable(c))
    }

    /// The command a restored terminal holds behind the re-run prompt: a command still held from before; else the
    /// agent's resume command (from `resume`); else the command its shell was running; else the command it was
    /// launched with. `None` for a plain shell. A command that is not valid command text is skipped.
    #[must_use]
    pub fn held_command(
        &self,
        resume: &dyn Fn(&AdapterId, &AgentSessionId) -> Option<Vec<String>>,
    ) -> Option<String> {
        let resumed = || {
            let a = self.agent.as_ref()?;
            let argv = resume(&a.adapter, a.session.as_ref()?)?;
            resume_line(&argv)
        };
        self.still_held()
            .or_else(resumed)
            .or_else(|| self.was_running())
            .or_else(|| self.launch_line())
    }

    /// The command its shell was running, when usable.
    fn was_running(&self) -> Option<String> {
        self.running.clone().filter(|c| usable(c))
    }

    /// The command it was launched with as a shell line, when usable; `None` for the shell.
    fn launch_line(&self) -> Option<String> {
        (!self.command.is_empty())
            .then(|| shell_line(&self.command))
            .filter(|c| usable(c))
    }

    /// The Recently closed record, under `id` and closed at `now`, of this terminal when a restore could not start it
    /// or take it over. Its command is the one [`held_command`](Self::held_command) picks, with two exceptions: never
    /// an agent's resume command (the record keeps the agent's session itself), and no launch command with a profile
    /// (the profile starts it again).
    pub(crate) fn closed_record(self, id: SessionId, now: UnixSeconds) -> SessionRecord {
        let last_command = self
            .still_held()
            .or_else(|| self.was_running())
            .or_else(|| self.launch_line().filter(|_| self.profile.is_none()));
        let agent = self.agent.and_then(|a| {
            a.session.map(|session| AgentSessionRef {
                adapter: a.adapter,
                session,
            })
        });
        SessionRecord {
            id,
            cwd: self.cwd,
            title: if self.title.is_empty() {
                DEFAULT_TITLE.to_owned()
            } else {
                self.title
            },
            closed_at_unix: now,
            last_command,
            agent,
            profile: self.profile,
        }
    }
}

/// The adapter's proposed resume command, subject to the same limits on either restore path.
pub(crate) fn resume_line(argv: &[String]) -> Option<String> {
    let line = shell_line(argv);
    usable(&line).then_some(line)
}

fn usable(c: &str) -> bool {
    !c.trim().is_empty() && is_valid_command_text(c)
}

/// `argv` as one shell command line: words of plain characters as they are, any other word in single quotes (a
/// quote inside written `'\''`, which POSIX shells and fish both read as a quote).
#[must_use]
pub fn shell_line(argv: &[String]) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c);
    argv.iter()
        .map(|w| {
            if !w.is_empty() && w.chars().all(plain) {
                w.clone()
            } else {
                format!("'{}'", w.replace('\'', r"'\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &AdapterId, _: &AgentSessionId) -> Option<Vec<String>> {
        None
    }

    #[allow(clippy::unnecessary_wraps)] // the shape `held_command` takes
    fn resume(a: &AdapterId, s: &AgentSessionId) -> Option<Vec<String>> {
        Some(vec![a.as_str().to_owned(), format!("--resume={s}")])
    }

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn a_plain_shell_holds_nothing() {
        assert_eq!(SavedTerminal::default().held_command(&resume), None);
    }

    #[test]
    fn the_held_command_prefers_held_then_resume_then_running_then_launch() {
        let agent = SavedAgent {
            adapter: AdapterId::new("claude-code").expect("id"),
            session: Some(AgentSessionId::new("s-1").expect("id")),
        };
        let mut t = SavedTerminal {
            command: v(&["claude"]),
            running: Some("npm run dev".into()),
            agent: Some(agent),
            held: Some("make watch".into()),
            ..SavedTerminal::default()
        };
        assert_eq!(t.held_command(&resume).as_deref(), Some("make watch"));
        t.held = None;
        assert_eq!(
            t.held_command(&resume).as_deref(),
            Some("claude-code --resume=s-1")
        );
        assert_eq!(t.held_command(&none).as_deref(), Some("npm run dev"));
        t.running = None;
        assert_eq!(t.held_command(&none).as_deref(), Some("claude"));
    }

    #[test]
    fn an_agent_without_a_session_falls_back_to_its_launch_command() {
        let t = SavedTerminal {
            command: v(&["claude"]),
            agent: Some(SavedAgent {
                adapter: AdapterId::new("claude-code").expect("id"),
                session: None,
            }),
            ..SavedTerminal::default()
        };
        assert_eq!(t.held_command(&resume).as_deref(), Some("claude"));
    }

    #[test]
    fn invalid_commands_are_skipped() {
        let t = SavedTerminal {
            held: Some("rm\u{1b}[2J".into()),
            running: Some("  ".into()),
            command: v(&["htop"]),
            ..SavedTerminal::default()
        };
        assert_eq!(t.held_command(&none).as_deref(), Some("htop"));
    }

    #[test]
    fn a_closed_record_of_a_bare_terminal_has_the_default_title() {
        let r = SavedTerminal::default().closed_record(SessionId::from(4), UnixSeconds(7));
        assert_eq!(
            r,
            SessionRecord {
                id: SessionId::from(4),
                cwd: None,
                title: DEFAULT_TITLE.to_owned(),
                closed_at_unix: UnixSeconds(7),
                last_command: None,
                agent: None,
                profile: None,
            }
        );
    }

    #[test]
    fn a_closed_record_skips_commands_that_are_not_usable() {
        let record = |t: SavedTerminal| t.closed_record(SessionId::from(1), UnixSeconds(1));
        let mut t = SavedTerminal {
            held: Some("rm\u{1b}[2J".into()),
            running: Some("  ".into()),
            command: v(&["sh", "-c", "echo hi"]),
            ..SavedTerminal::default()
        };
        assert_eq!(
            record(t.clone()).last_command.as_deref(),
            Some("sh -c 'echo hi'")
        );
        t.command = v(&["printf", "\u{1b}[2J"]);
        assert_eq!(record(t).last_command, None);
    }

    #[test]
    fn shell_line_quotes_only_what_needs_it() {
        assert_eq!(shell_line(&v(&["ssh", "host"])), "ssh host");
        assert_eq!(
            shell_line(&v(&["sh", "-c", "echo hi; exec sh"])),
            "sh -c 'echo hi; exec sh'"
        );
        assert_eq!(shell_line(&v(&["echo", "it's"])), r"echo 'it'\''s'");
        assert_eq!(shell_line(&v(&["printf", ""])), "printf ''");
        assert_eq!(shell_line(&v(&["a=b", "x/y.z:1"])), "a=b x/y.z:1");
    }

    #[test]
    fn depth_and_reading_order() {
        let leaf = |n: &str| {
            SavedPane::Leaf(SavedTerminal {
                title: n.into(),
                ..SavedTerminal::default()
            })
        };
        let tree = SavedPane::Split {
            dir: SplitDir::Right,
            ratio: 0.5,
            a: Box::new(leaf("a")),
            b: Box::new(SavedPane::Split {
                dir: SplitDir::Down,
                ratio: 0.3,
                a: Box::new(leaf("b")),
                b: Box::new(leaf("c")),
            }),
        };
        assert_eq!(tree.depth(), 2);
        let titles: Vec<&str> = tree.terminals().iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["a", "b", "c"]);
        assert_eq!(leaf("x").depth(), 0);
    }

    #[test]
    fn a_tab_deeper_than_the_split_limit_is_not_restorable() {
        let tab = |depth: usize| {
            let mut tree = SavedPane::Leaf(SavedTerminal::default());
            for _ in 0..depth {
                tree = SavedPane::Split {
                    dir: SplitDir::Right,
                    ratio: 0.5,
                    a: Box::new(SavedPane::Leaf(SavedTerminal::default())),
                    b: Box::new(tree),
                };
            }
            SavedTab {
                layers: Vec::new(),
                id: None,
                content: crate::TabContent::Terminals {
                    layout: tree,
                    focused: 0,
                },
                custom_title: None,
            }
        };
        assert!(tab(0).restorable());
        assert!(tab(MAX_SPLIT_DEPTH).restorable());
        assert!(!tab(MAX_SPLIT_DEPTH + 1).restorable());
    }
}
