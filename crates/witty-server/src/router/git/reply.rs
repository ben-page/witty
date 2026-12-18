//! Only a live result for the selected worktree may install selectable rows.
//! The router checks the request and folder before calling this module.
use super::{
    Failure, GitAnswer, Tag, Window,
    worker::{Reply, Update},
};

impl Window {
    pub(super) fn complete(
        &mut self,
        tag: Tag,
        folder: &str,
        result: Result<Reply, Failure>,
    ) -> Option<GitAnswer> {
        match result {
            Ok(reply) => {
                if let Some(update) = reply.update {
                    self.install(tag, folder, update)?;
                }
                Some(reply.answer)
            }
            Err(e) => {
                if matches!(
                    e,
                    Failure::Replaced | Failure::Repository | Failure::Unavailable
                ) {
                    if let Some(pins) = self.pins.get_mut(&tag.tab) {
                        pins.forget(folder);
                    }
                    for links in self.linked.values_mut() {
                        links.retain(|link| link.root.path != folder);
                    }
                    self.subscriptions.remove(&tag.tab);
                    self.rows = None;
                }
                Some(e.into())
            }
        }
    }

    fn install(&mut self, tag: Tag, folder: &str, update: Update) -> Option<()> {
        match update {
            Update::Patch(patch) => {
                self.rows.as_mut()?.basis.patch = Some((tag.request, patch));
            }
            Update::Picker(forgot) => {
                self.rows = None;
                if forgot.is_some() {
                    self.subscriptions.remove(&tag.tab);
                    self.pins.remove(&tag.tab);
                    self.linked.remove(&tag.tab);
                }
            }
            Update::Board(id, mut rows) => {
                // Save refreshes status before the user marks the result. Only
                // the same active tab on the exact checkout may reload its ticket.
                if self.pins.get(&tag.tab).and_then(|p| p.get(folder)) == Some(&id)
                    && let Some(previous) = self.rows.as_mut().filter(|r| r.tab == tag.tab)
                {
                    rows.basis.ticket = previous.basis.ticket.take();
                    if rows.listener.is_none() {
                        rows.listener = previous.listener.take();
                    }
                }
                self.linked
                    .insert(tag.tab, std::mem::take(&mut rows.linked));
                self.pins.entry(tag.tab).or_default().remember(folder, id);
                self.rows = Some(rows);
            }
            Update::Published(publication, walk) => {
                let rows = self.rows.as_mut()?;
                rows.remember(publication);
                if let Some(walk) = walk {
                    rows.walk = walk;
                }
            }
        }
        Some(())
    }
}

impl super::Router {
    /// A second window may still have a live branch review or fetch subscription.
    /// Release it too. Future approval cannot restart contact with that remote.
    pub(super) fn revoke_repository(&mut self, tag: Tag, common: &witty_core::git::Location) {
        self.git.actions.revoke(common);
        for (&window, w) in &mut self.git.windows {
            w.subscriptions
                .retain(|_, watch| &watch.pin.common != common);
            let Some(rows) = w.rows.take_if(|r| r.basis.board.repo == common.path) else {
                continue;
            };
            if window != tag.window
                && let Some(workspace) = w.workspace
            {
                self.connections.send(
                    window,
                    witty_protocol::ServerMsg::GitChanged {
                        workspace: workspace.into(),
                        tab: rows.tab.into(),
                        generation: rows.generation,
                    },
                );
            }
        }
    }
}
