//! Saving workspace layouts and restoring them as detached workspaces with fresh shells (ADR-0034), or with the
//! terminals a crashed server left, taken over in place (ADR-0037).

use std::collections::BTreeSet;

use super::{Effect, Model, push_unique};
use crate::agent::{AdapterId, AgentSessionId};
use crate::ids::{ID_LIMIT, TabId, TerminalId, WorkspaceId};
use crate::layout::{Layout, MAX_SPLIT_RATIO, MIN_SPLIT_RATIO};
use crate::model::{
    AgentInfo, Launch, MAX_WORKSPACE_NAME, MAX_WORKSPACE_TERMINALS, Origin, Scratch, Tab,
    TabContent, TerminalInfo, cut_chars,
};
use crate::saved::{SavedAgent, SavedLayout, SavedPane, SavedTab, SavedTerminal, SavedWorkspace};
use crate::time::UnixSeconds;

/// Ratio of a restored split whose saved ratio is not a number.
const DEFAULT_RATIO: f32 = 0.5;

/// The name of the workspace that holds the terminals taken over that no saved leaf names. When a workspace already
/// has it (a full "Recovered", or one the user named so), the next is `Recovered-2`, `Recovered-3`, ...
const RECOVERED: &str = "Recovered";

/// How many ids a reserving restore ([`Model::restore_reserving`]) leaves unissued past every id it knows, for the
/// terminals the keeper may still hand over whose ids the crashed server had not saved. A terminal's start is saved in
/// the same turn (#444), so such an id is normally a few past the last one saved, in the layouts or in Recently closed;
/// the rest of the room is for a server whose saves were failing. An id past the room can still be issued twice.
///
/// Each start whose take was not whole moves the ids on by this much. Of the 2^62 ids that is nothing, but the tray
/// menu lists only terminals and workspaces with ids below about 2^29 (`menu::ids` in `witty-tray`; the Overview has
/// the rest): about 8,000 such starts, as long as the saved layouts or Recently closed keep a recent id from each to
/// the next.
pub const LATE_ID_ROOM: u64 = 1 << 16;

/// Whether `name` is a recovered workspace's: `Recovered`, or `Recovered-<n>` for `n` of 2 or more.
fn is_recovered_name(name: &str) -> bool {
    name == RECOVERED
        || name
            .strip_prefix(RECOVERED)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|n| n.parse::<u64>().is_ok_and(|n| n >= 2))
}

/// What a restore carries from leaf to leaf.
struct Restoring<'a> {
    /// The resume command of an agent's session.
    resume: &'a dyn Fn(&AdapterId, &AgentSessionId) -> Option<Vec<String>>,
    /// The terminals taken over that no leaf has taken yet.
    adopting: BTreeSet<TerminalId>,
    /// Whether no fresh shell keeps its saved terminal id, so every saved id stays free for a terminal the keeper
    /// hands over later ([`Model::restore_reserving`]).
    reserving: bool,
    /// The saved terminal ids whose programs ended during the restart ([`Taken::ended`]).
    ended: BTreeSet<TerminalId>,
    /// The ended terminals this restore inserted, to end once the layout stands.
    ended_kept: Vec<TerminalId>,
    /// The tab ids this restore has kept: a saved id repeated is not kept twice. A workspace or terminal kept is live
    /// at once, so the live check finds it; a tab is live only once its workspace's tabs are all restored.
    kept_tabs: BTreeSet<TabId>,
    /// The effects so far.
    fx: Vec<Effect>,
}

/// Whether `raw` is an id core may keep: one it issues.
fn issuable(raw: u64) -> bool {
    (1..ID_LIMIT).contains(&raw)
}

/// What the keeper reported a crashed server left, for [`Model::restore_taken`].
#[derive(Debug, Clone, Copy)]
pub struct Taken<'a> {
    /// The terminals still running, which the restore takes over in place (ADR-0037).
    pub adopted: &'a [TerminalId],
    /// The terminals whose programs ended during the restart. A leaf that saved one (and is not adopted) comes back
    /// as closed, not as a shell offering its command again: it goes into Recently closed and out of the layout.
    pub ended: &'a [TerminalId],
    /// Whether `adopted` may not be every terminal left: no fresh shell keeps its saved id, and the ids just past
    /// the saved ones are left unissued ([`Model::restore_reserving`]).
    pub reserving: bool,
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
                let content = match &tab.content {
                    TabContent::Terminals { layout, focused } => TabContent::Terminals {
                        layout: self.saved_pane(layout)?,
                        focused: layout
                            .terminals()
                            .iter()
                            .position(|t| t == focused)
                            .unwrap_or(0),
                    },
                    TabContent::Git(git) => TabContent::Git(crate::GitTab {
                        source: None,
                        ..git.clone()
                    }),
                };
                let order = tab.terminals();
                Some(SavedTab {
                    layers: tab
                        .layers
                        .iter()
                        .filter_map(|(term, layer)| {
                            order
                                .iter()
                                .position(|id| id == term)
                                .map(|index| (index, *layer))
                        })
                        .collect(),
                    id: Some(tab.id),
                    content,
                    custom_title: tab.custom_title.clone(),
                })
            })
            .collect();
        if tabs.is_empty() {
            return None;
        }
        Some(SavedWorkspace {
            id: Some(wk.id),
            name: wk.name.clone(),
            renamed: wk.renamed,
            repo: wk.repo.clone(),
            directory: wk.directory.clone(),
            active_tab: wk.active_tab.min(tabs.len() - 1),
            tabs,
            scratch: wk
                .scratch
                .and_then(|s| self.terminals.get(&s.terminal))
                .map(saved_terminal),
            shown: wk.shown_in.is_some(),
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

    /// Restores `saved` as detached workspaces, most recently used last in the detached list. Every workspace, tab and
    /// terminal keeps its saved id, unless that id is 0, at or past the id limit, live, or already kept by this restore
    /// (it then gets a new one); so a window of the server that saved can attach by the id it knew. Every terminal starts
    /// as the shell in its saved folder, with its profile's name and its saved title; nothing it ran runs again: the
    /// command [`SavedTerminal::held_command`] picks (with `resume` for agents) is held on the terminal until the
    /// user runs or dismisses it. A workspace without a tab, and a tab deeper than [`MAX_SPLIT_DEPTH`], are skipped;
    /// a scratch terminal comes back hidden. A name already taken gets a generated one. A workspace holds at most
    /// [`MAX_WORKSPACE_TERMINALS`] terminals (invariant 7): its tabs come back in order while they fit (a tab that
    /// does not is skipped whole, a later one that fits still comes back), then its scratch terminal if room remains.
    /// A skipped terminal's fresh shell is not started; one taken over goes to "Recovered", as below.
    ///
    /// `adopted` are the terminals a crashed server left running, which this server takes over (ADR-0037): a leaf whose
    /// saved id is one of them is that terminal, under its id (its shell's `WITTY_TERMINAL_ID`, and so its agent hooks,
    /// name it), holding only a command still held ([`SavedTerminal::still_held`]; [`Effect::AdoptTerminal`]). Those no
    /// restored leaf names come back first in the detached list, so after the saved ones, in a new workspace named
    /// "Recovered" with one tab each (`Recovered-2`, ... if that one is taken), and in as many more as the cap
    /// needs, each filled before the next. An id already live, 0, or at or past
    /// the id limit is not taken over. Every id issued from now on is past the largest adopted one and the largest
    /// saved one, of any kind, so a new id never collides with a kept one, nor, until this server saves its own layout,
    /// with one a crash leaves `saved` naming for the next server's takeover.
    ///
    /// [`MAX_SPLIT_DEPTH`]: crate::MAX_SPLIT_DEPTH
    pub fn restore(
        &mut self,
        saved: SavedLayout,
        adopted: &[TerminalId],
        resume: &dyn Fn(&AdapterId, &AgentSessionId) -> Option<Vec<String>>,
        now_unix: UnixSeconds,
    ) -> Vec<Effect> {
        checked!(self, {
            self.restore_with(saved, adopted, &[], resume, now_unix, false)
        })
    }

    /// [`restore`](Self::restore) when `adopted` may not be every terminal a crashed server left: no fresh shell keeps
    /// its saved terminal id, and the [`LATE_ID_ROOM`] ids past every saved and adopted one are never issued, with
    /// nothing saved or adopted too. So a terminal the keeper hands over later can still take its own id, saved or not
    /// ([`recover_late`](Self::recover_late)). Workspaces and tabs keep their ids as in `restore`.
    pub fn restore_reserving(
        &mut self,
        saved: SavedLayout,
        adopted: &[TerminalId],
        resume: &dyn Fn(&AdapterId, &AgentSessionId) -> Option<Vec<String>>,
        now_unix: UnixSeconds,
    ) -> Vec<Effect> {
        checked!(self, {
            self.restore_with(saved, adopted, &[], resume, now_unix, true)
        })
    }

    /// [`restore`](Self::restore) (or [`restore_reserving`](Self::restore_reserving), per [`Taken::reserving`]) that
    /// also knows the terminals whose programs ended during the restart ([`Taken::ended`], #439). A leaf that saved
    /// one, and is not adopted, is laid out under its saved id like any leaf (it counts for [`MAX_WORKSPACE_TERMINALS`]
    /// room), then ended as a live exit ends it ([`terminal_exited`](Self::terminal_exited)): it goes into Recently
    /// closed with its folder and launch, out of its tab (an emptied tab, workspace or scratch goes as a live exit
    /// leaves it), and no program is spawned, adopted or offered again. The effects are a live exit's, including
    /// [`Effect::PersistRecentlyClosed`] and [`Effect::ServerMayExit`] when no terminal remains. An ended id that
    /// no restored leaf names, or that is also adopted, changes nothing beyond what `restore` does.
    pub fn restore_taken(
        &mut self,
        saved: SavedLayout,
        taken: &Taken<'_>,
        resume: &dyn Fn(&AdapterId, &AgentSessionId) -> Option<Vec<String>>,
        now_unix: UnixSeconds,
    ) -> Vec<Effect> {
        checked!(self, {
            self.restore_with(
                saved,
                taken.adopted,
                taken.ended,
                resume,
                now_unix,
                taken.reserving,
            )
        })
    }

    /// The body of the restores.
    fn restore_with(
        &mut self,
        saved: SavedLayout,
        adopted: &[TerminalId],
        ended: &[TerminalId],
        resume: &dyn Fn(&AdapterId, &AgentSessionId) -> Option<Vec<String>>,
        now_unix: UnixSeconds,
        reserving: bool,
    ) -> Vec<Effect> {
        let adopting: BTreeSet<TerminalId> = adopted
            .iter()
            .copied()
            .filter(|t| (1..ID_LIMIT).contains(&t.get()) && !self.terminals.contains_key(t))
            .collect();
        // Before any id is issued, so none collides with a terminal taken over, nor with any saved id.
        let last = adopting
            .last()
            .map(|t| t.get())
            .into_iter()
            .chain(saved_ids(&saved))
            // A damaged id, as a loaded record's, is not one to skip past.
            .filter(|id| *id < ID_LIMIT)
            .max();
        if let Some(last) = last {
            self.ids.skip_past(last);
        }
        if reserving {
            self.ids.leave_room(LATE_ID_ROOM);
        }
        let mut r = Restoring {
            resume,
            adopting,
            reserving,
            ended: ended.iter().copied().collect(),
            ended_kept: Vec::new(),
            kept_tabs: BTreeSet::new(),
            fx: Vec::new(),
        };
        let first = self.detached.len();
        for sw in saved.workspaces {
            self.restore_workspace(sw, now_unix, &mut r);
        }
        self.recover(now_unix, first, &mut r);
        // A scratch first: a workspace retired by its last tab leaf's ending would otherwise kill the scratch and
        // record it a second time.
        let mut ended = std::mem::take(&mut r.ended_kept);
        let scratches: BTreeSet<TerminalId> = self
            .workspaces
            .values()
            .filter_map(|w| w.scratch.map(|s| s.terminal))
            .collect();
        ended.sort_by_key(|t| !scratches.contains(t));
        let ending = self.end_terminals(&ended, now_unix, false);
        for e in ending {
            push_unique(&mut r.fx, e);
        }
        r.fx
    }

    fn restore_workspace(
        &mut self,
        sw: SavedWorkspace,
        now_unix: UnixSeconds,
        r: &mut Restoring<'_>,
    ) {
        // Invariant 7: tabs in order while they fit, then the scratch if room remains. A skipped leaf taken over
        // stays in `adopting`, so `recover` takes it.
        let mut room = MAX_WORKSPACE_TERMINALS;
        let mut git_room = crate::MAX_GIT_TABS;
        let tabs: Vec<SavedTab> = sw
            .tabs
            .into_iter()
            .filter(SavedTab::restorable)
            .filter(|t| {
                if matches!(t.content, TabContent::Git(_)) {
                    if git_room == 0 {
                        return false;
                    }
                    git_room -= 1;
                    return true;
                }
                let n = t.terminals().len();
                let fits = n <= room;
                if fits {
                    room -= n;
                }
                fits
            })
            .collect();
        if tabs.is_empty() {
            return;
        }
        let saved_scratch = sw.scratch.filter(|_| room > 0);
        let ws = match sw.id.filter(|id| self.workspace_id_free(*id)) {
            Some(id) => self.create_workspace_as(id, None, Some(now_unix)),
            None => self.create_workspace(None, Some(now_unix)),
        };
        let name = cut_chars(sw.name.trim(), MAX_WORKSPACE_NAME).to_owned();
        let taken = self.name_taken(ws, &name);
        let restored: Vec<Tab> = tabs
            .into_iter()
            .map(|st| {
                let content = match st.content {
                    TabContent::Git(git) => TabContent::Git(git),
                    TabContent::Terminals { layout, focused } => {
                        let layout = self.restore_pane(layout, r);
                        let order = layout.terminals();
                        TabContent::Terminals {
                            focused: order[focused.min(order.len() - 1)],
                            layout,
                        }
                    }
                };
                let mut tab = Tab {
                    layers: Vec::new(),
                    id: self.restored_tab_id(st.id, r),
                    content,
                    custom_title: st.custom_title,
                };
                let order = tab.terminals();
                tab.layers = st
                    .layers
                    .into_iter()
                    .filter_map(|(index, layer)| order.get(index).map(|id| (*id, layer)))
                    .collect();
                tab.normalize_layers();
                tab
            })
            .collect();
        let scratch = saved_scratch.map(|t| Scratch {
            terminal: self.restore_terminal(t, r),
            shown: false,
        });
        if let Some(wk) = self.workspaces.get_mut(&ws) {
            if !name.is_empty() && !taken {
                wk.name = name;
            }
            wk.renamed = sw.renamed;
            wk.repo = sw.repo;
            wk.directory = sw.directory;
            wk.active_tab = sw.active_tab.min(restored.len() - 1);
            wk.tabs = restored;
            wk.scratch = scratch;
        }
    }

    /// Whether a saved workspace id may be kept: issuable and not live (one this restore kept is live already).
    fn workspace_id_free(&self, id: WorkspaceId) -> bool {
        issuable(id.get()) && !self.workspaces.contains_key(&id)
    }

    /// `saved` if no tab holds it and this restore has not kept it, else a new id.
    fn restored_tab_id(&mut self, saved: Option<TabId>, r: &mut Restoring<'_>) -> TabId {
        let free = |id: &TabId| {
            issuable(id.get())
                && !r.kept_tabs.contains(id)
                && !self
                    .workspaces
                    .values()
                    .any(|w| w.tabs.iter().any(|t| t.id == *id))
        };
        let id = saved.filter(free).unwrap_or_else(|| self.ids.next());
        r.kept_tabs.insert(id);
        id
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
    /// fresh shell, its command held. Either goes to Recently closed as saved if its take-over or start fails
    /// ([`Model::failed_at_start`], [`Model::drop_unstarted`]).
    fn restore_terminal(&mut self, t: SavedTerminal, r: &mut Restoring<'_>) -> TerminalId {
        if let Some(id) = t.id.filter(|id| r.adopting.remove(id)) {
            self.adopt_terminal(id, Some(t), &mut r.fx);
            return id;
        }
        // An ended terminal keeps its saved id if issuable and not live (else it is a fresh shell as below: ending
        // a terminal under another's id would close the wrong one).
        if let Some(id) = t.id.filter(|id| {
            r.ended.contains(id) && issuable(id.get()) && !self.terminals.contains_key(id)
        }) {
            self.ended_terminal(id, t);
            r.ended_kept.push(id);
            return id;
        }
        let held = t.held_command(r.resume);
        let origin = Origin::Saved(t.clone());
        let launch = Launch {
            profile: t.profile,
            ..Launch::default()
        };
        // A terminal this restore kept is live already: the live check finds it.
        let id =
            t.id.filter(|id| {
                !r.reserving
                    && issuable(id.get())
                    && !self.terminals.contains_key(id)
                    && !r.adopting.contains(id)
            })
            .unwrap_or_else(|| self.ids.next());
        self.insert_info(id, t.cwd.clone(), &launch);
        if let Some(info) = self.terminals.get_mut(&id) {
            if !t.title.is_empty() {
                info.title = t.title;
            }
            info.held = held;
            info.origin = Some(Box::new(origin));
        }
        r.fx.push(Effect::SpawnTerminal {
            id,
            cwd: t.cwd,
            launch,
        });
        id
    }

    /// Inserts terminal `id` as `t` saved it: its folder, launch (command, profile, agent) and title. Nothing starts.
    /// Returns the saved agent, for a caller that keeps its session.
    fn insert_saved(
        &mut self,
        id: TerminalId,
        t: SavedTerminal,
    ) -> (Option<SavedAgent>, Option<String>) {
        let held = t.still_held();
        let launch = Launch {
            command: t.command,
            profile: t.profile,
            agent: t.agent.as_ref().map(|a| a.adapter.clone()),
            ..Launch::default()
        };
        self.insert_info(id, t.cwd, &launch);
        if let Some(info) = self.terminals.get_mut(&id)
            && !t.title.is_empty()
        {
            info.title = t.title;
        }
        (t.agent, held)
    }

    /// Terminal `id`, ended during the restart: what `t` saved about it, for the record of its closing; nothing
    /// starts. An agent with a saved session is detected again, so the record keeps the session as a live exit's does.
    fn ended_terminal(&mut self, id: TerminalId, t: SavedTerminal) {
        let (agent, _) = self.insert_saved(id, t);
        if let (Some(a), Some(info)) = (agent, self.terminals.get_mut(&id))
            && a.session.is_some()
        {
            info.detected = Some(AgentInfo {
                icon: None,
                name: a.adapter.to_string(),
                adapter: a.adapter,
                title: None,
                session: a.session,
            });
        }
    }

    /// Terminal `id`, to take over: what `saved` says about it, if a leaf names it. Its program still runs, so it holds
    /// only a command still held from before ([`SavedTerminal::still_held`]): never a resume, running or launch
    /// command. It keeps `saved` whole until the take-over is known, as a fresh shell does until its start is.
    fn adopt_terminal(
        &mut self,
        id: TerminalId,
        saved: Option<SavedTerminal>,
        fx: &mut Vec<Effect>,
    ) {
        let origin = saved.clone().map(|t| Box::new(Origin::Saved(t)));
        let (_, held) = self.insert_saved(id, saved.unwrap_or_default());
        if let Some(info) = self.terminals.get_mut(&id) {
            info.held = held;
            info.origin = origin;
        }
        fx.push(Effect::AdoptTerminal { id });
    }

    /// The adopted terminals no leaf took (no program may run unseen, ADR-0037): a new detached workspace, "Recovered",
    /// with one tab each, put at `front` of the detached list so the workspaces restored with it are reattached first.
    /// One that fills (invariant 7) is followed by another, put after it.
    fn recover(&mut self, now_unix: UnixSeconds, front: usize, r: &mut Restoring<'_>) {
        let mut at = front;
        let mut into: Option<WorkspaceId> = None;
        for id in std::mem::take(&mut r.adopting) {
            let ws = into.filter(|ws| self.room(*ws) > 0).unwrap_or_else(|| {
                at += 1;
                self.create_recovered(now_unix, at - 1)
            });
            into = Some(ws);
            self.recover_into(ws, id, &mut r.fx);
        }
    }

    /// Makes every id issued from now on past every id `other` issued or skipped, the room it left for late orphans
    /// ([`LATE_ID_ROOM`]) included: for a model that replaces `other`.
    pub fn issue_after(&mut self, other: &Model) {
        checked!(self, { self.ids.skip_past(other.ids.passed()) });
    }

    /// Takes over terminal `id`, which the keeper handed over after the restore (ADR-0037): a new tab of a workspace
    /// with a recovered name ("Recovered", `Recovered-2`, ...) that the user has not renamed, that belongs to no repo
    /// (a repo's generated name may be one) and that has room (invariant 7), or, with none, of a new one put first in
    /// the detached list, which the next late orphan then finds. Of several, the one with the highest id: a restore
    /// issues ids past every saved one, so that is one made since this server started, if there is one, not one
    /// restored from an earlier crash.
    /// Returns [`Effect::AdoptTerminal`] and that workspace's [`Effect::WorkspaceChanged`]. Every id issued from now on
    /// is past `id`. Nothing, and no change, when `id` is live, 0, or at or past the id limit.
    pub fn recover_late(&mut self, id: TerminalId, now_unix: UnixSeconds) -> Vec<Effect> {
        checked!(self, {
            if !issuable(id.get()) || self.terminals.contains_key(&id) {
                return Vec::new();
            }
            self.ids.skip_past(id.get());
            let found = self
                .workspaces
                .values()
                .filter(|w| is_recovered_name(&w.name) && !w.renamed && w.repo.is_none())
                .map(|w| w.id)
                .filter(|ws| self.room(*ws) > 0)
                .max();
            let ws = found.unwrap_or_else(|| self.create_recovered(now_unix, 0));
            let mut fx = Vec::new();
            self.recover_into(ws, id, &mut fx);
            fx.push(Effect::WorkspaceChanged(ws));
            fx
        })
    }

    /// A new detached workspace without tabs, named "Recovered" (`Recovered-2`, `Recovered-3`, ... when a workspace
    /// has that name), put at `front` of the detached list.
    fn create_recovered(&mut self, now_unix: UnixSeconds, front: usize) -> WorkspaceId {
        let ws = self.create_workspace(None, Some(now_unix));
        // The new workspace's generated name is never a recovered one, so it takes no name from this pick.
        let name = self.repo_workspace_name(RECOVERED, None);
        if let Some(wk) = self.workspaces.get_mut(&ws)
            && !name.is_empty()
        {
            wk.name = name;
        }
        self.detached.retain(|d| *d != ws);
        self.detached.insert(front.min(self.detached.len()), ws);
        ws
    }

    /// Terminal `id`, taken over with nothing saved about it, in a new last tab of `ws`.
    fn recover_into(&mut self, ws: WorkspaceId, id: TerminalId, fx: &mut Vec<Effect>) {
        self.adopt_terminal(id, None, fx);
        let tab = Tab::single(self.ids.next(), id);
        if let Some(wk) = self.workspaces.get_mut(&ws) {
            wk.tabs.push(tab);
        }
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

/// Every id `saved` names, of workspaces, tabs and terminals.
fn saved_ids(saved: &SavedLayout) -> impl Iterator<Item = u64> + '_ {
    saved.workspaces.iter().flat_map(|w| {
        let terminals = w
            .tabs
            .iter()
            .flat_map(SavedTab::terminals)
            .chain(w.scratch.as_ref())
            .filter_map(|t| t.id.map(TerminalId::get));
        let tabs = w.tabs.iter().filter_map(|t| t.id.map(TabId::get));
        w.id.map(WorkspaceId::get)
            .into_iter()
            .chain(tabs)
            .chain(terminals)
    })
}

#[cfg(test)]
mod tests;
