//! What the router asked the context service about each terminal, and whether the answer came.

use std::collections::HashMap;

use witty_core::{ContextFolder, ContextKey, ContextService, TerminalId};

/// The context service, and for each terminal the folder last asked about: one folder is asked about once, an answer for
/// a folder asked about before it is late, and a stored context is current only for that folder.
///
/// The service owes an answer for the folder last asked about ([`ContextService::locate`]), so waiting for it is safe.
pub(in crate::router) struct ContextLookups {
    /// Resolves contexts off the router's thread; answers come back as
    /// [`RouterMsg::Context`](crate::router::RouterMsg::Context).
    service: Box<dyn ContextService>,
    /// From a terminal's first lookup until it is [forgotten](Self::forget).
    asked: HashMap<TerminalId, Asked>,
}

/// The folder last asked about for a terminal.
struct Asked {
    folder: ContextFolder,
    /// Whether its answer came: the context stored for the terminal is this folder's.
    answered: bool,
}

impl ContextLookups {
    /// Nothing asked of `service` yet.
    pub(in crate::router) fn new(service: Box<dyn ContextService>) -> Self {
        Self {
            service,
            asked: HashMap::new(),
        }
    }

    /// Asks for the context of terminal `t` in `folder`, unless the answer for the folder last asked about holds for
    /// it too ([`ContextFolder::is_covered_by`]). Returns whether it asked.
    pub(in crate::router) fn locate(&mut self, t: TerminalId, folder: ContextFolder) -> bool {
        let known = self.asked.get(&t);
        if known.is_some_and(|a| folder.is_covered_by(&a.folder)) {
            return false;
        }
        let asked = Asked {
            folder: folder.clone(),
            answered: false,
        };
        self.asked.insert(t, asked);
        self.service.locate(ContextKey::Terminal(t), folder);
        true
    }

    /// An answer for terminal `t` in `folder` came. False when that is not the folder last asked about (the terminal has
    /// left it, or ended): the caller drops the answer, as the one for the new folder is on its way.
    pub(in crate::router) fn answered(&mut self, t: TerminalId, folder: &ContextFolder) -> bool {
        match self.asked.get_mut(&t) {
            Some(a) if a.folder == *folder => {
                a.answered = true;
                true
            }
            _ => false,
        }
    }

    /// Whether the context stored for terminal `t` answers `folder`.
    pub(in crate::router) fn is_current(&self, t: TerminalId, folder: &ContextFolder) -> bool {
        self.asked
            .get(&t)
            .is_some_and(|a| a.answered && folder.is_covered_by(&a.folder))
    }

    /// Asks for the context of `folder`, where a new tab is to start; the answer names probe `id`.
    pub(in crate::router) fn probe(&self, id: u64, folder: ContextFolder) {
        self.service.locate(ContextKey::Probe(id), folder);
    }

    /// Looks terminal `t`'s folder up again: its context may have changed.
    pub(in crate::router) fn refresh(&self, t: TerminalId) {
        self.service.refresh(t);
    }

    /// Terminal `t` ended: nothing about it is kept.
    pub(in crate::router) fn forget(&mut self, t: TerminalId) {
        self.asked.remove(&t);
        self.service.forget(t);
    }

    /// The terminals asked about and not forgotten, in id order.
    #[cfg(test)]
    pub(in crate::router) fn asked_about(&self) -> Vec<TerminalId> {
        let mut ids: Vec<TerminalId> = self.asked.keys().copied().collect();
        ids.sort_unstable();
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::router::test_support::recording_service;

    fn t(n: u64) -> TerminalId {
        TerminalId::from(n)
    }

    fn folder(path: &str) -> ContextFolder {
        ContextFolder::canonical(path.to_owned())
    }

    #[test]
    fn a_closed_terminal_is_forgotten() {
        let (service, calls) = recording_service();
        let mut lookups = ContextLookups::new(service);
        assert!(lookups.locate(t(1), folder("/p")));
        assert!(!lookups.locate(t(1), folder("/p")), "asked already");

        lookups.forget(t(1));
        assert_eq!(calls.forgets(t(1)), 1);
        assert_eq!(lookups.asked_about().len(), 0);
        assert!(lookups.locate(t(1), folder("/p")), "the same id asks again");
        assert_eq!(calls.locates(t(1)).len(), 2);
    }

    #[test]
    fn a_new_question_is_not_current_until_answered() {
        let mut lookups = ContextLookups::new(recording_service().0);
        let (p, q) = (folder("/p"), folder("/q"));
        assert!(!lookups.is_current(t(1), &p), "nothing asked");
        lookups.locate(t(1), p.clone());
        assert!(!lookups.is_current(t(1), &p), "asked");
        assert!(lookups.answered(t(1), &p));
        assert!(lookups.is_current(t(1), &p));
        let named = ContextFolder::as_given("/p".to_owned());
        assert!(lookups.is_current(t(1), &named), "the same place");
        assert!(!lookups.is_current(t(1), &q), "another folder");

        lookups.locate(t(1), q.clone());
        assert!(!lookups.answered(t(1), &p), "a late answer");
        assert!(!lookups.is_current(t(1), &p) && !lookups.is_current(t(1), &q));
        assert!(lookups.answered(t(1), &q));
        assert!(lookups.is_current(t(1), &q));

        lookups.forget(t(1));
        assert!(!lookups.answered(t(1), &q), "an answer after the end");
        assert!(!lookups.is_current(t(1), &q));
    }
}
