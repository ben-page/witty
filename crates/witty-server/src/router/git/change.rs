//! One wake-up per burst. A listener belongs to the approved checkout and
//! survives snapshot replacement. A new read rearms the listener before it starts,
//! so an edit during Git's scan still requests another check.
use super::{Reader, Router, RouterMsg, Tag};
use crossbeam_channel::Sender;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use witty_core::git::Identity;
use witty_protocol::ServerMsg;

pub(crate) struct Change(Tag);

pub(super) struct Listener {
    started: Tag,
    pending: Arc<AtomicBool>,
    _guard: Box<dyn Send>,
}

impl Listener {
    pub fn new(
        reader: &dyn Reader,
        pin: &Identity,
        tag: Tag,
        tx: &Sender<RouterMsg>,
    ) -> Option<Self> {
        let pending = Arc::new(AtomicBool::new(false));
        let sent = pending.clone();
        let sender = tx.clone();
        let guard = reader.observe(
            pin,
            Box::new(move || {
                if !sent.swap(true, Ordering::Relaxed) {
                    let _ = sender.try_send(RouterMsg::GitChanged(Change(tag)));
                }
            }),
        )?;
        Some(Self {
            started: tag,
            pending,
            _guard: guard,
        })
    }

    pub fn rearm(&self) {
        self.pending.store(false, Ordering::Relaxed);
    }
}

impl Router {
    pub(in crate::router) fn git_changed(&mut self, Change(tag): Change) {
        let Some(w) = self.git.windows.get(&tag.window) else {
            return;
        };
        // A parked listener still coalesces edits. The window checks them on return.
        let Some(rows) = w
            .rows
            .iter()
            .chain(w.parked.iter().map(|(_, rows)| rows))
            .find(|r| r.tab == tag.tab)
        else {
            return;
        };
        if self.connections.workspace_of(tag.window) != Some(tag.workspace)
            || w.workspace != Some(tag.workspace)
            || !rows
                .listener
                .as_ref()
                .is_some_and(|l| l.started == tag && l.pending.load(Ordering::Relaxed))
        {
            return;
        }
        self.connections.send(
            tag.window,
            ServerMsg::GitChanged {
                workspace: tag.workspace.into(),
                tab: tag.tab.into(),
                generation: rows.generation,
            },
        );
    }
}
