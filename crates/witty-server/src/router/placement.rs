//! New tabs waiting for their folder's repo to choose their workspace.
//!
//! A state machine: it holds each [`PendingTab`] under the id of its context
//! probe and says which are answered or due. It reads no clock and asks no
//! one; the router passes the turn's `now`, asks the context service and
//! creates the tabs.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use witty_core::{Launch, SessionId, WindowId, WorkspaceId};

/// A tab that waits for its folder's repo to choose its workspace.
pub(super) struct PendingTab {
    /// The window that asked for it.
    pub(super) window: WindowId,
    /// The workspace that window showed: the fallback destination.
    pub(super) workspace: WorkspaceId,
    /// The folder it starts in.
    pub(super) cwd: Option<String>,
    /// What it runs.
    pub(super) what: PendingWhat,
}

/// What a pending tab runs once placed.
pub(super) enum PendingWhat {
    /// A launch (`ClientMsg::Launch` with `NewTab`).
    Launch(Launch),
    /// A reopened session from Recently closed.
    Reopen {
        /// The session.
        session: SessionId,
        /// Whether its last command runs again.
        rerun: bool,
        /// The profile to start instead of a shell, if any.
        launch: Option<Launch>,
    },
}

/// The tabs waiting for a repo, by probe id.
pub(super) struct Placement {
    /// How long a tab waits before it is placed without a repo.
    wait: Duration,
    /// The id of the next probe.
    next_probe: u64,
    /// Independent of the shell. A cd before discovery finishes must not change the binding.
    pub(super) directories: HashMap<u64, WorkspaceId>,
    /// Each waiting tab with its deadline, by probe id.
    pending: HashMap<u64, (PendingTab, Instant)>,
}

impl Placement {
    /// Tabs that wait `wait` for their repo.
    pub(super) fn new(wait: Duration) -> Self {
        Self {
            wait,
            next_probe: 0,
            directories: HashMap::new(),
            pending: HashMap::new(),
        }
    }

    pub(super) fn directory_probe(&mut self, ws: WorkspaceId) -> u64 {
        let id = self.next_probe;
        self.next_probe += 1;
        self.directories.insert(id, ws);
        id
    }

    /// Holds `tab` from `now` until it is answered or due; returns the id
    /// of the probe whose answer places it.
    pub(super) fn wait(&mut self, tab: PendingTab, now: Instant) -> u64 {
        let id = self.next_probe;
        self.next_probe += 1;
        self.pending.insert(id, (tab, now + self.wait));
        id
    }

    /// The tab probe `probe` answers, if it still waits.
    pub(super) fn answered(&mut self, probe: u64) -> Option<PendingTab> {
        self.pending.remove(&probe).map(|(tab, _)| tab)
    }

    /// The tabs whose deadline is `now` or earlier, in probe order; they
    /// wait no longer.
    pub(super) fn due(&mut self, now: Instant) -> Vec<PendingTab> {
        let mut ids: Vec<u64> = self
            .pending
            .iter()
            .filter(|(_, (_, deadline))| *deadline <= now)
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        ids.into_iter()
            .filter_map(|id| self.pending.remove(&id).map(|(tab, _)| tab))
            .collect()
    }

    /// A window on the old build closed before its placement answer arrived.
    pub(super) fn forget_window(&mut self, w: WindowId) {
        self.pending.retain(|_, (tab, _)| tab.window != w);
    }

    /// The earliest deadline of a waiting tab.
    pub(super) fn next_deadline(&self) -> Option<Instant> {
        self.pending.values().map(|(_, d)| *d).min()
    }

    /// Whether no tab waits.
    pub(super) fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    /// How many tabs wait.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.pending.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab() -> PendingTab {
        PendingTab {
            window: WindowId::from(1),
            workspace: WorkspaceId::from(1),
            cwd: Some("/somewhere".into()),
            what: PendingWhat::Launch(Launch::default()),
        }
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_tab_is_due_at_its_deadline_not_before() {
        let t0 = Instant::now();
        let mut p = Placement::new(ms(250));
        p.wait(tab(), t0);
        assert_eq!(p.next_deadline(), Some(t0 + ms(250)));
        assert!(p.due(t0 + ms(249)).is_empty(), "due before its deadline");
        assert_eq!(p.due(t0 + ms(250)).len(), 1, "not due at its deadline");
        assert_eq!(p.next_deadline(), None);
        assert!(p.due(t0 + ms(500)).is_empty(), "due twice");
    }

    #[test]
    fn an_answer_after_the_deadline_finds_nothing() {
        let t0 = Instant::now();
        let mut p = Placement::new(ms(250));
        let id = p.wait(tab(), t0);
        assert_eq!(p.due(t0 + ms(250)).len(), 1);
        assert!(p.answered(id).is_none());
    }

    #[test]
    fn an_answer_before_the_deadline_takes_the_tab_once() {
        let t0 = Instant::now();
        let mut p = Placement::new(ms(250));
        let id = p.wait(tab(), t0);
        assert!(p.answered(id).is_some());
        assert!(p.answered(id).is_none());
        assert!(p.due(t0 + ms(250)).is_empty());
    }

    #[test]
    fn due_tabs_come_in_probe_order() {
        let t0 = Instant::now();
        let mut p = Placement::new(ms(250));
        let mut ids = Vec::new();
        for i in 0..5 {
            let mut t = tab();
            t.cwd = Some(format!("/{i}"));
            ids.push(p.wait(t, t0));
        }
        assert!(ids.windows(2).all(|w| w[0] < w[1]), "ids rise");
        let cwds: Vec<_> = p.due(t0 + ms(250)).into_iter().map(|t| t.cwd).collect();
        let want: Vec<_> = (0..5).map(|i| Some(format!("/{i}"))).collect();
        assert_eq!(cwds, want);
    }

    #[test]
    fn an_answer_for_an_unknown_probe_is_ignored() {
        let t0 = Instant::now();
        let mut p = Placement::new(ms(250));
        p.wait(tab(), t0);
        assert!(p.answered(99).is_none());
        assert_eq!(p.next_deadline(), Some(t0 + ms(250)));
    }
}
