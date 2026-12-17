//! A context service that records what the router asks and answers nothing: a test sends the answers itself, as
//! [`RouterMsg::Context`](crate::router::RouterMsg::Context).

use std::sync::Arc;

use witty_core::{
    ContextFolder, ContextKey, ContextService, ContextSink, ContextSpawner, TerminalId,
};

use crate::ServerConfig;

/// One call the router made on the recording context service.
#[derive(Clone, Debug, PartialEq, Eq)]
enum ContextCall {
    Locate(ContextKey, ContextFolder),
    Refresh(TerminalId),
    Forget(TerminalId),
}

/// The calls a recording context service received, in order.
#[derive(Clone, Default)]
pub(crate) struct ContextCalls(Arc<parking_lot::Mutex<Vec<ContextCall>>>);

impl ContextCalls {
    fn push(&self, call: ContextCall) {
        self.0.lock().push(call);
    }

    /// The folders asked about for `key`, in order.
    fn folders_of(&self, pick: impl Fn(ContextKey) -> bool) -> Vec<ContextFolder> {
        self.0
            .lock()
            .iter()
            .filter_map(|c| match c {
                ContextCall::Locate(key, folder) if pick(*key) => Some(folder.clone()),
                _ => None,
            })
            .collect()
    }

    /// The folders terminal `t` was located in, in order.
    pub(crate) fn locates(&self, t: TerminalId) -> Vec<ContextFolder> {
        self.folders_of(|key| key == ContextKey::Terminal(t))
    }

    /// The folders probed for new tabs, in order.
    pub(crate) fn probes(&self) -> Vec<ContextFolder> {
        self.folders_of(|key| matches!(key, ContextKey::Probe(_)))
    }

    /// How many times terminal `t` was refreshed.
    pub(crate) fn refreshes(&self, t: TerminalId) -> usize {
        self.count(&ContextCall::Refresh(t))
    }

    /// How many times terminal `t` was forgotten.
    pub(crate) fn forgets(&self, t: TerminalId) -> usize {
        self.count(&ContextCall::Forget(t))
    }

    fn count(&self, call: &ContextCall) -> usize {
        self.0.lock().iter().filter(|c| *c == call).count()
    }
}

/// The service, and its own spawner.
struct Recording(ContextCalls);

impl ContextSpawner for Recording {
    fn start(self: Box<Self>, _sink: Arc<dyn ContextSink>) -> Box<dyn ContextService> {
        self
    }
}

impl ContextService for Recording {
    fn locate(&self, key: ContextKey, folder: ContextFolder) {
        self.0.push(ContextCall::Locate(key, folder));
    }
    fn refresh(&self, terminal: TerminalId) {
        self.0.push(ContextCall::Refresh(terminal));
    }
    fn forget(&self, terminal: TerminalId) {
        self.0.push(ContextCall::Forget(terminal));
    }
}

/// A recording context service, not started by any router, and what it records.
pub(crate) fn recording_service() -> (Box<dyn ContextService>, ContextCalls) {
    let calls = ContextCalls::default();
    (Box::new(Recording(calls.clone())), calls)
}

/// Points `cfg` at a recording context service; returns what it records.
pub(crate) fn recording_context(cfg: &mut ServerConfig) -> ContextCalls {
    let calls = ContextCalls::default();
    cfg.context = Box::new(Recording(calls.clone()));
    calls
}
