//! Saving workspace layouts and restoring them as detached workspaces with fresh shells (ADR-0034), or with the
//! terminals a crashed server left, taken over in place (ADR-0037).

use std::collections::BTreeSet;

use super::{Effect, Model};
use crate::agent::{AdapterId, AgentSessionId};
use crate::ids::{ID_LIMIT, TerminalId, WorkspaceId};
use crate::layout::{Layout, MAX_SPLIT_DEPTH, MAX_SPLIT_RATIO, MIN_SPLIT_RATIO};
use crate::model::{Launch, MAX_WORKSPACE_NAME, Scratch, Tab, TerminalInfo, cut_chars};
use crate::saved::{SavedAgent, SavedLayout, SavedPane, SavedTab, SavedTerminal, SavedWorkspace};
use crate::time::UnixSeconds;

/// Ratio of a restored split whose saved ratio is not a number.
const DEFAULT_RATIO: f32 = 0.5;

/// The name of the workspace that holds the terminals taken over that no saved leaf names.
const RECOVERED: &str = "Recovered";

/// What a restore carries from leaf to leaf.
struct Restoring<'a> {
    /// The resume command of an agent's session.
    resume: &'a dyn Fn(&AdapterId, &AgentSessionId) -> Option<Vec<String>>,
    /// The terminals taken over that no leaf has taken yet.
    adopting: BTreeSet<TerminalId>,
    /// The effects so far.
    fx: Vec<Effect>,
}

impl Model {
    /// Every workspace's layout to save: detached workspaces in the order they were detached, then shown ones, so the
    /// last is the one a plain launch reattaches first after a restore.
    #[must_use]
    pub fn saved_layout(&self) -> SavedLayout {
        let shown = self
            .workspaces
            .values()
            .filter(|wk| wk.shown_in.is_some())
            .map(|wk| wk.id);
        let order: Vec<WorkspaceId> = self.detached.iter().copied().chain(shown).collect();
        SavedLayout {
            workspaces: order
                .into_iter()
                .filter_map(|id| self.saved_workspace(id))
                .collect(),
        }
    }

    fn saved_workspace(&self, id: WorkspaceId) -> Option<SavedWorkspace> {
        let wk = self.workspaces.get(&id)?;
        let tabs: Vec<SavedTab> = wk
            .tabs
            .iter()
            .filter_map(|tab| {
                let tree = self.saved_pane(&tab.layout)?;
                let focused = tab
                    .layout
                    .terminals()
                    .iter()
                    .position(|t| *t == tab.focused)
                    .unwrap_or(0);
                Some(SavedTab {
                    tree,
                    focused,
                    custom_title: tab.custom_title.clone(),
                })
            })
            .collect();
        if tabs.is_empty() {
            return None;
        }
        Some(SavedWorkspace {
            name: wk.name.clone(),
            renamed: wk.renamed,
            repo: wk.repo.clone(),
            active_tab: wk.active_tab.min(tabs.len() - 1),
            tabs,
            scratch: wk
                .scratch
                .and_then(|s| self.terminals.get(&s.terminal))
                .map(saved_terminal),
        })
    }

    /// `layout` with each terminal's saved record; `None` if a terminal is unknown.
    fn saved_pane(&self, layout: &Layout) -> Option<SavedPane> {
        Some(match layout {
            Layout::Leaf(t) => SavedPane::Leaf(saved_terminal(self.terminals.get(t)?)),
            Layout::Split { dir, ratio, a, b } => SavedPane::Split {
                dir: *dir,
                ratio: *ratio,
                a: Box::new(self.saved_pane(a)?),
                b: Box::new(self.saved_pane(b)?),
            },
        })
    }

    /// Restores `saved` as detached workspaces, most recently used last in the detached list. Every terminal starts
    /// as the shell in its saved folder, with its profile's name and its saved title; nothing it ran runs again: the
    /// command [`SavedTerminal::held_command`] picks (with `resume` for agents) is held on the terminal until the
    /// user runs or dismisses it. A workspace without a tab, and a tab deeper than [`MAX_SPLIT_DEPTH`], are skipped;
    /// a scratch terminal comes back hidden. A name already taken gets a generated one.
    ///
    /// `adopted` are the terminals a crashed server left running, which this server takes over (ADR-0037): a leaf whose
    /// saved id is one of them is that terminal, under its id (its shell's `JETTY_TERMINAL_ID`, and so its agent hooks,
    /// name it), holding no command ([`Effect::AdoptTerminal`]). Those no restored leaf names come back first in the
    /// detached list, so after the saved ones, in a new workspace named "Recovered" with one tab each (or a generated
    /// name, if that one is taken). An id already live, 0, or at or past the id limit is not taken over. Every id
    /// issued from now on is past the largest adopted one and the largest saved one. A saved leaf whose id is not
    /// adopted is a fresh shell under a new id, never one a leaf of `saved` names: until this server saves its own
    /// layout, a crash makes `saved` the layout the next server places the terminals it takes over by.
    pub fn restore(
        &mut self,
        saved: SavedLayout,
        adopted: &[TerminalId],
        resume: &dyn Fn(&AdapterId, &AgentSessionId) -> Option<Vec<String>>,
        now_unix: UnixSeconds,
    ) -> Vec<Effect> {
        checked!(self, {
            let adopting: BTreeSet<TerminalId> = adopted
                .iter()
                .copied()
                .filter(|t| (1..ID_LIMIT).contains(&t.get()) && !self.terminals.contains_key(t))
                .collect();
            // Before any id is issued, so none collides with a terminal taken over, nor with any saved leaf's id:
            // until this server saves its own layout, a crash leaves `saved` the layout the next server places
            // the terminals by, and a fresh shell under another leaf's saved id would land in that leaf.
            let last_saved = saved
                .workspaces
                .iter()
                .flat_map(|w| {
                    w.tabs
                        .iter()
                        .flat_map(|t| t.tree.terminals())
                        .chain(w.scratch.as_ref())
                })
                .filter_map(|t| t.id)
                // A damaged id, as a loaded record's, is not one to skip past.
                .filter(|t| t.get() < ID_LIMIT)
                .max();
            if let Some(last) = adopting.last().copied().max(last_saved) {
                self.ids.skip_past(last.get());
            }
            let mut r = Restoring {
                resume,
                adopting,
                fx: Vec::new(),
            };
            let first = self.detached.len();
            for sw in saved.workspaces {
                self.restore_workspace(sw, now_unix, &mut r);
            }
            self.recover(now_unix, first, &mut r);
            r.fx
        })
    }

    fn restore_workspace(
        &mut self,
        sw: SavedWorkspace,
        now_unix: UnixSeconds,
        r: &mut Restoring<'_>,
    ) {
        let tabs: Vec<SavedTab> = sw
            .tabs
            .into_iter()
            .filter(|t| t.tree.depth() <= MAX_SPLIT_DEPTH)
            .collect();
        if tabs.is_empty() {
            return;
        }
        let ws = self.create_workspace(None, Some(now_unix));
        let name = cut_chars(sw.name.trim(), MAX_WORKSPACE_NAME).to_owned();
        let taken = self.name_taken(ws, &name);
        let restored: Vec<Tab> = tabs
            .into_iter()
            .map(|st| {
                let layout = self.restore_pane(st.tree, r);
                let order = layout.terminals();
                Tab {
                    id: self.ids.next(),
                    focused: order[st.focused.min(order.len() - 1)],
                    layout,
                    custom_title: st.custom_title,
                }
            })
            .collect();
        let scratch = sw.scratch.map(|t| Scratch {
            terminal: self.restore_terminal(t, r),
            shown: false,
        });
        if let Some(wk) = self.workspaces.get_mut(&ws) {
            if !name.is_empty() && !taken {
                wk.name = name;
            }
            wk.renamed = sw.renamed;
            wk.repo = sw.repo;
            wk.active_tab = sw.active_tab.min(restored.len() - 1);
            wk.tabs = restored;
            wk.scratch = scratch;
        }
    }

    /// Whether a workspace other than `ws` is named `name`.
    fn name_taken(&self, ws: WorkspaceId, name: &str) -> bool {
        self.workspaces
            .values()
            .any(|w| w.id != ws && w.name == name)
    }

    fn restore_pane(&mut self, pane: SavedPane, r: &mut Restoring<'_>) -> Layout {
        match pane {
            SavedPane::Leaf(t) => Layout::Leaf(self.restore_terminal(t, r)),
            SavedPane::Split { dir, ratio, a, b } => Layout::Split {
                dir,
                ratio: if ratio.is_nan() {
                    DEFAULT_RATIO
                } else {
                    ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO)
                },
                a: Box::new(self.restore_pane(*a, r)),
                b: Box::new(self.restore_pane(*b, r)),
            },
        }
    }

    /// Saved terminal `t`: the terminal taken over under its id, if it is adopted and no leaf took it yet; else a
    /// fresh shell, its command held.
    fn restore_terminal(&mut self, t: SavedTerminal, r: &mut Restoring<'_>) -> TerminalId {
        if let Some(id) = t.id.filter(|id| r.adopting.remove(id)) {
            self.adopt_terminal(id, t, &mut r.fx);
            return id;
        }
        let held = t.held_command(r.resume);
        let launch = Launch {
            profile: t.profile,
            ..Launch::default()
        };
        let id = self.spawn_info(t.cwd.clone(), &launch);
        if let Some(info) = self.terminals.get_mut(&id) {
            if !t.title.is_empty() {
                info.title = t.title;
            }
            info.held = held;
        }
        r.fx.push(Effect::SpawnTerminal {
            id,
            cwd: t.cwd,
            launch,
        });
        id
    }

    /// Terminal `id`, taken over: what `t` saved about it, but no held command, since its program still runs.
    fn adopt_terminal(&mut self, id: TerminalId, t: SavedTerminal, fx: &mut Vec<Effect>) {
        let launch = Launch {
            command: t.command,
            profile: t.profile,
            agent: t.agent.map(|a| a.adapter),
            ..Launch::default()
        };
        self.insert_info(id, t.cwd, &launch);
        if let Some(info) = self.terminals.get_mut(&id)
            && !t.title.is_empty()
        {
            info.title = t.title;
        }
        fx.push(Effect::AdoptTerminal { id });
    }

    /// The adopted terminals no leaf took (no program may run unseen, ADR-0037): a new detached workspace, "Recovered",
    /// with one tab each, put at `front` of the detached list so the workspaces restored with it are reattached first.
    fn recover(&mut self, now_unix: UnixSeconds, front: usize, r: &mut Restoring<'_>) {
        if r.adopting.is_empty() {
            return;
        }
        let ws = self.create_workspace(None, Some(now_unix));
        let tabs: Vec<Tab> = std::mem::take(&mut r.adopting)
            .into_iter()
            .map(|id| {
                self.adopt_terminal(id, SavedTerminal::default(), &mut r.fx);
                Tab {
                    id: self.ids.next(),
                    layout: Layout::Leaf(id),
                    focused: id,
                    custom_title: None,
                }
            })
            .collect();
        let taken = self.name_taken(ws, RECOVERED);
        if let Some(wk) = self.workspaces.get_mut(&ws) {
            if !taken {
                RECOVERED.clone_into(&mut wk.name);
            }
            wk.tabs = tabs;
        }
        self.detached.retain(|d| *d != ws);
        self.detached.insert(front.min(self.detached.len()), ws);
    }

    /// Takes terminal `t`'s held command, if any: it is run or dismissed once.
    pub fn take_held(&mut self, t: TerminalId) -> Option<String> {
        checked!(self, { self.terminals.get_mut(&t)?.held.take() })
    }

    /// Ends every terminal and closes every shown window without recording sessions in Recently closed: the
    /// workspaces were saved, and the next server restores them (`SIGTERM`, ADR-0034).
    pub fn end_for_restart(&mut self) -> Vec<Effect> {
        checked!(self, {
            let mut fx: Vec<Effect> = self
                .terminals
                .keys()
                .map(|t| Effect::KillTerminal(*t))
                .collect();
            self.terminals.clear();
            fx.extend(
                self.workspaces
                    .values()
                    .filter_map(|wk| wk.shown_in)
                    .map(Effect::CloseWindow),
            );
            self.workspaces.clear();
            self.detached.clear();
            fx.push(Effect::ServerMayExit);
            fx
        })
    }
}

/// What is saved about `info`.
fn saved_terminal(info: &TerminalInfo) -> SavedTerminal {
    let agent = match &info.detected {
        Some(a) => Some(SavedAgent {
            adapter: a.adapter.clone(),
            session: a.session.clone(),
        }),
        None => info.agent.clone().map(|adapter| SavedAgent {
            adapter,
            session: None,
        }),
    };
    SavedTerminal {
        id: Some(info.id),
        cwd: info.cwd.path().map(str::to_owned),
        title: info.title.clone(),
        profile: info.profile.clone(),
        command: info.launched.clone(),
        agent,
        running: info.command.rerunnable().map(str::to_owned),
        held: info.held.clone(),
    }
}

#[cfg(test)]
mod tests;
