//! What the router asked the context service about each terminal.

use std::collections::HashMap;

use jetty_core::{ContextFolder, ContextKey, ContextService, TerminalId};

/// The context service, and the folder last asked about for each terminal: one folder is asked about once.
pub(in crate::router) struct ContextLookups {
    /// Resolves contexts off the router's thread; answers come back as
    /// [`RouterMsg::Context`](crate::router::RouterMsg::Context).
    service: Box<dyn ContextService>,
    /// From a terminal's first lookup until it is [forgotten](Self::forget).
    asked: HashMap<TerminalId, ContextFolder>,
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
        if self.asked.get(&t).is_some_and(|a| folder.is_covered_by(a)) {
            return false;
        }
        self.asked.insert(t, folder.clone());
        self.service.locate(ContextKey::Terminal(t), folder);
        true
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
}
