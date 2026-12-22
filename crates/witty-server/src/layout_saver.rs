//! When the workspace layouts are saved (ADR-0034): at most once per [`SAVE_DELAY`] after a change, only when
//! something besides titles changed, never again after a restart froze them, at once when Quit and End Everything
//! clears them, and in the same turn when a terminal is started or taken over or a held command is taken (so a crash
//! right after finds it in its place), or a terminal could not start (so a crash right after does not restore it
//! again). That save is written by the persist thread after the turn: a panic waits for it (bounded), but a `SIGKILL`
//! before the write still loses it. Time comes in as an argument, so the rules are tested without a clock.

use std::time::{Duration, Instant};

use witty_core::{SavedLayout, SavedPane, SavedTerminal};

/// How long after a change the layouts are saved. Changes inside it share one save, so a burst writes once, and a
/// crash loses at most this much.
pub(crate) const SAVE_DELAY: Duration = Duration::from_secs(1);

/// Decides when the router sends the layouts to the persist thread.
#[derive(Debug)]
pub(crate) struct LayoutSaver {
    delay: Duration,
    /// When the pending change is saved.
    due: Option<Instant>,
    /// The last layouts sent, titles blanked, or the empty ones loaded at the start; `None` before the first.
    last: Option<SavedLayout>,
    /// A terminal ended on its own since the last save.
    ended_since_save: bool,
    /// A restart is under way: the saved layouts are what the next server restores.
    frozen: bool,
}

impl LayoutSaver {
    pub(crate) fn new(delay: Duration) -> Self {
        Self {
            delay,
            due: None,
            last: None,
            ended_since_save: false,
            frozen: false,
        }
    }

    /// The saver of a server that `loaded` these layouts at its start, or could not load any (`None`). When there was
    /// nothing to restore, an empty layout is already what the next server would find, so it is not sent.
    pub(crate) fn after_loading(delay: Duration, loaded: Option<&SavedLayout>) -> Self {
        Self {
            last: loaded.filter(|l| l.workspaces.is_empty()).cloned(),
            ..Self::new(delay)
        }
    }

    /// Something that may change the layouts happened at `now`. The first change after a save sets the deadline;
    /// later ones do not move it.
    pub(crate) fn changed(&mut self, now: Instant) {
        if !self.frozen && self.due.is_none() {
            self.due = Some(now + self.delay);
        }
    }

    /// A terminal was started or taken over, or could not be, or a held command was taken, at `now`: the save is due at
    /// once, even if a later deadline was pending, so the turn's save writes it. Nothing while frozen.
    pub(crate) fn changed_now(&mut self, now: Instant) {
        if !self.frozen {
            self.due = Some(self.due.map_or(now, |d| d.min(now)));
        }
    }

    /// A terminal ended on its own (its program exited, or a signal ended it).
    pub(crate) fn ended_on_its_own(&mut self) {
        self.ended_since_save = true;
    }

    /// When the router must wake to save, if a change is pending.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        self.due
    }

    /// The layouts to send at `now`, from `current`: `None` when no save is due, or when only titles changed since
    /// the last save (a title that changes many times a second must not write the file as often).
    pub(crate) fn due(
        &mut self,
        now: Instant,
        current: impl FnOnce() -> SavedLayout,
    ) -> Option<SavedLayout> {
        if self.due.is_none_or(|d| now < d) {
            return None;
        }
        self.due = None;
        self.offer(current())
    }

    /// Quit and End Everything: the empty layouts to send now; nothing is restored.
    pub(crate) fn clear(&mut self) -> SavedLayout {
        self.due = None;
        self.ended_since_save = false;
        self.last = Some(SavedLayout::default());
        SavedLayout::default()
    }

    /// A restart (`SIGTERM`): the layouts to send before the terminals end, then nothing more is saved. A pending
    /// change is saved from `current` only when no terminal ended on its own since the last save: the shells of a
    /// shutting-down session can end before the server's own signal arrives, and the layouts from before that are
    /// the ones to restore.
    pub(crate) fn freeze(&mut self, current: impl FnOnce() -> SavedLayout) -> Option<SavedLayout> {
        let pending = self.due.take().is_some() || self.last.is_none();
        let save = (pending && !self.ended_since_save)
            .then(current)
            .and_then(|l| self.offer(l));
        self.frozen = true;
        save
    }

    /// An upgrade begins (ADR-0037): `layout`, the layouts as it begins, is saved now, whatever was saved before
    /// (a new server that cannot read the state part reads them from disk), and nothing more while it runs.
    pub(crate) fn hold(&mut self, layout: &SavedLayout) {
        self.due = None;
        self.frozen = true;
        self.ended_since_save = false;
        self.last = Some(without_titles(layout));
    }

    /// The upgrade did not happen: saves go on, the first one due a delay after `now`, since the layouts may have
    /// changed while they were held.
    pub(crate) fn unhold(&mut self, now: Instant) {
        self.frozen = false;
        self.changed(now);
    }

    /// The model can no longer be trusted (a panic ends everything): nothing more is saved, so the layouts last
    /// saved are the ones the next server restores, as after a crash.
    pub(crate) fn abandon(&mut self) {
        self.due = None;
        self.frozen = true;
    }

    /// The server is exiting: the final layouts from `current`, unless a restart froze them.
    pub(crate) fn finish(&mut self, current: impl FnOnce() -> SavedLayout) -> Option<SavedLayout> {
        if self.frozen {
            return None;
        }
        self.due = None;
        self.offer(current())
    }

    fn offer(&mut self, layout: SavedLayout) -> Option<SavedLayout> {
        self.ended_since_save = false;
        let shape = without_titles(&layout);
        if self.last.as_ref() == Some(&shape) {
            return None;
        }
        self.last = Some(shape);
        Some(layout)
    }
}

/// `layout` with every terminal title blanked.
fn without_titles(layout: &SavedLayout) -> SavedLayout {
    fn blank(t: &mut SavedTerminal) {
        t.title.clear();
    }
    fn walk(p: &mut SavedPane) {
        match p {
            SavedPane::Leaf(t) => blank(t),
            SavedPane::Split { a, b, .. } => {
                walk(a);
                walk(b);
            }
        }
    }
    let mut out = layout.clone();
    for w in &mut out.workspaces {
        for t in &mut w.tabs {
            if let Some(tree) = t.tree_mut() {
                walk(tree);
            }
        }
        if let Some(s) = &mut w.scratch {
            blank(s);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use witty_core::{SavedTab, SavedWorkspace};

    use super::*;

    fn layout(cwd: &str, title: &str) -> SavedLayout {
        SavedLayout {
            workspaces: vec![SavedWorkspace {
                id: None,
                name: "w".into(),
                renamed: false,
                directory: None,
                repo: None,
                tabs: vec![SavedTab {
                    layers: Vec::new(),
                    id: None,
                    content: witty_core::TabContent::Terminals {
                        layout: SavedPane::Leaf(SavedTerminal {
                            cwd: Some(cwd.into()),
                            title: title.into(),
                            ..SavedTerminal::default()
                        }),
                        focused: 0,
                    },
                    custom_title: None,
                }],
                active_tab: 0,
                scratch: None,
                shown: false,
            }],
        }
    }

    const D: Duration = SAVE_DELAY;

    #[test]
    fn a_burst_of_changes_saves_once_after_the_delay() {
        let t0 = Instant::now();
        let mut s = LayoutSaver::new(D);
        assert_eq!(s.deadline(), None);
        s.changed(t0);
        s.changed(t0 + D / 2);
        assert_eq!(
            s.deadline(),
            Some(t0 + D),
            "later changes do not push it out"
        );
        assert_eq!(s.due(t0 + D / 2, || layout("/a", "x")), None);
        assert_eq!(s.due(t0 + D, || layout("/a", "x")), Some(layout("/a", "x")));
        assert_eq!(s.deadline(), None);
        assert_eq!(
            s.due(t0 + D * 3, || layout("/b", "x")),
            None,
            "nothing pending"
        );
    }

    /// An upgrade saves the layouts once as it begins, whatever was saved before, and nothing while it runs; once it
    /// is abandoned, saves go on, the first due a delay later.
    #[test]
    fn an_upgrade_holds_the_saves_and_an_abort_lets_them_go_on() {
        let t0 = Instant::now();
        let mut s = LayoutSaver::new(D);
        s.changed(t0);
        assert!(s.due(t0 + D, || layout("/a", "x")).is_some());
        s.changed(t0 + D);
        s.hold(&layout("/a", "x"));
        assert_eq!(s.deadline(), None, "the pending save was dropped");
        s.changed(t0 + D * 2);
        assert_eq!(s.deadline(), None, "a change while held saves nothing");
        assert_eq!(s.due(t0 + D * 9, || layout("/b", "x")), None);
        s.unhold(t0 + D * 10);
        assert_eq!(s.deadline(), Some(t0 + D * 11));
        assert_eq!(
            s.due(t0 + D * 11, || layout("/b", "x")),
            Some(layout("/b", "x"))
        );
    }

    #[test]
    fn only_a_change_besides_titles_is_written() {
        let t0 = Instant::now();
        let mut s = LayoutSaver::new(D);
        s.changed(t0);
        assert!(s.due(t0 + D, || layout("/a", "one")).is_some());
        s.changed(t0 + D);
        assert_eq!(s.due(t0 + D * 2, || layout("/a", "two")), None);
        s.changed(t0 + D * 2);
        assert_eq!(
            s.due(t0 + D * 3, || layout("/b", "two")),
            Some(layout("/b", "two")),
            "a folder change carries the title with it"
        );
    }

    /// A terminal started or taken over is saved in the turn that made it, even with a later deadline pending; a
    /// restart, an upgrade or a panic still stops every save, and a change of titles alone still writes nothing.
    #[test]
    fn a_terminal_created_is_saved_at_once() {
        type Stop = fn(&mut LayoutSaver);
        let t0 = Instant::now();
        let mut s = LayoutSaver::new(D);
        s.changed(t0);
        s.changed_now(t0);
        assert_eq!(s.deadline(), Some(t0), "the pending delay does not hold it");
        assert_eq!(s.due(t0, || layout("/a", "x")), Some(layout("/a", "x")));

        s.changed_now(t0 + D / 2);
        s.changed_now(t0 + D / 2);
        assert_eq!(
            s.due(t0 + D / 2, || layout("/b", "x")),
            Some(layout("/b", "x"))
        );
        assert_eq!(
            s.due(t0 + D / 2, || layout("/c", "x")),
            None,
            "two in one turn save once"
        );

        s.changed_now(t0 + D);
        assert_eq!(
            s.due(t0 + D, || layout("/b", "y")),
            None,
            "only the title changed"
        );

        let stops: [(&str, Stop); 3] = [
            ("freeze", |s| {
                let _ = s.freeze(|| layout("/a", "x"));
            }),
            ("hold", |s| s.hold(&layout("/a", "x"))),
            ("abandon", LayoutSaver::abandon),
        ];
        for (what, stop) in stops {
            let mut s = LayoutSaver::new(D);
            stop(&mut s);
            s.changed_now(t0);
            assert_eq!(s.deadline(), None, "after {what}");
            assert_eq!(s.due(t0, || layout("/z", "x")), None, "after {what}");
        }
    }

    #[test]
    fn clear_saves_empty_at_once_and_drops_a_pending_change() {
        let t0 = Instant::now();
        let mut s = LayoutSaver::new(D);
        s.changed(t0);
        assert_eq!(s.clear(), SavedLayout::default());
        assert_eq!(s.deadline(), None);
        assert_eq!(s.finish(SavedLayout::default), None, "already empty");
    }

    #[test]
    fn a_restart_saves_a_pending_change_then_nothing_more() {
        let t0 = Instant::now();
        let mut s = LayoutSaver::new(D);
        s.changed(t0);
        assert!(s.due(t0 + D, || layout("/a", "x")).is_some());
        s.changed(t0 + D);
        assert_eq!(s.freeze(|| layout("/b", "x")), Some(layout("/b", "x")));
        s.changed(t0 + D * 2);
        assert_eq!(s.deadline(), None, "frozen");
        assert_eq!(s.finish(SavedLayout::default), None, "the exit keeps them");
    }

    #[test]
    fn a_restart_after_a_terminal_ended_on_its_own_keeps_the_last_save() {
        let t0 = Instant::now();
        let mut s = LayoutSaver::new(D);
        s.changed(t0);
        assert!(s.due(t0 + D, || layout("/a", "x")).is_some());
        s.ended_on_its_own();
        s.changed(t0 + D);
        assert_eq!(s.freeze(|| layout("/gone", "x")), None);
        assert_eq!(s.finish(SavedLayout::default), None);
    }

    #[test]
    fn a_restart_with_nothing_saved_yet_saves_now() {
        let mut s = LayoutSaver::new(D);
        assert_eq!(s.freeze(|| layout("/a", "x")), Some(layout("/a", "x")));
    }

    /// A server with nothing to restore, stopped unused, writes nothing: over a newer build's file, an empty layout
    /// saved later would win. Its first real layout, and the clearing of Quit and End Everything, are still sent.
    #[test]
    fn after_a_load_of_nothing_an_empty_layout_is_not_sent_again() {
        let t0 = Instant::now();
        let empty = SavedLayout::default;
        let started = || LayoutSaver::after_loading(D, Some(&empty()));
        assert_eq!(started().freeze(empty), None);
        assert_eq!(started().finish(empty), None);
        assert_eq!(started().clear(), empty());
        let mut s = started();
        s.changed(t0);
        assert_eq!(s.freeze(|| layout("/a", "x")), Some(layout("/a", "x")));

        // Layouts to restore, or a load that failed: what is on disk is not known to be empty.
        for loaded in [Some(layout("/a", "x")), None] {
            let started = || LayoutSaver::after_loading(D, loaded.as_ref());
            assert_eq!(started().freeze(empty), Some(empty()));
            assert_eq!(started().finish(empty), Some(empty()));
        }
    }

    #[test]
    fn after_a_panic_nothing_more_is_saved() {
        let t0 = Instant::now();
        let mut s = LayoutSaver::new(D);
        s.changed(t0);
        s.abandon();
        assert_eq!(s.deadline(), None);
        s.changed(t0 + D);
        assert_eq!(s.due(t0 + D * 3, || layout("/a", "x")), None);
        assert_eq!(s.finish(SavedLayout::default), None);
    }

    #[test]
    fn an_ordinary_exit_saves_the_final_layouts() {
        let t0 = Instant::now();
        let mut s = LayoutSaver::new(D);
        s.changed(t0);
        assert!(s.due(t0 + D, || layout("/a", "x")).is_some());
        s.changed(t0 + D);
        assert_eq!(s.finish(SavedLayout::default), Some(SavedLayout::default()));
    }
}
