//! One server clock per common directory and remote. Only installed boards
//! register a peer. A timer owns no snapshot, terminal or authentication state.
use super::{
    Basis, Coordinator, Duration, Identity, Input, Instant, Mode, Operation, Request, Router, Tag,
};
use witty_core::git::{
    Location, Snapshot,
    remote::{Fetch, Preferences, Request as Remote},
};
use witty_protocol::{GitSnapshot, ServerMsg};

pub(super) struct Poll {
    pub(super) common: Location,
    name: String,
    endpoint: String,
    policy: Preferences,
    due: Option<Instant>,
    last: Option<Instant>,
    failures: u32,
    owners: Vec<(Tag, String, Identity)>,
}

fn interval(p: Fetch) -> Duration {
    Duration::from_mins(u64::from(p.minutes))
}

impl Poll {
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.policy
            .effective()
            .enabled
            .then_some(self.due)
            .flatten()
    }

    fn configure(&mut self, policy: Preferences, now: Instant) {
        let old = self.policy.effective();
        self.policy = policy;
        let new = policy.effective();
        if old != new && self.due.is_some() {
            self.due = Some(if new.enabled && !old.enabled {
                now
            } else {
                now + interval(new)
            });
        }
    }

    fn finished(&mut self, ok: bool, now: Instant) {
        let delay = if ok {
            self.failures = 0;
            self.last = Some(now);
            interval(self.policy.effective())
        } else {
            self.failures = self.failures.saturating_add(1);
            Duration::from_secs(30 << (self.failures - 1).min(5))
        };
        self.due = Some(now + delay);
    }
}

impl Coordinator {
    // The router consults this on every wakeup, including PTY traffic.
    pub(super) fn reset_deadline(&mut self) {
        self.next_poll = self.polls.iter().filter_map(Poll::deadline).min();
    }

    pub(in crate::router::git) fn register(
        &mut self,
        tag: Tag,
        folder: &str,
        pin: &Identity,
        board: &Snapshot,
        view: &mut GitSnapshot,
        now: Instant,
    ) {
        for poll in &mut self.polls {
            poll.owners.retain(|(owner, _, _)| owner.tab != tag.tab);
        }
        let Some(policy) = board.fetch else {
            self.polls.retain(|p| !p.owners.is_empty());
            self.reset_deadline();
            return;
        };
        for peer in &board.peers {
            let poll = if let Some(existing) = self
                .polls
                .iter_mut()
                .find(|p| p.common == pin.common && p.name == peer.name)
            {
                existing.configure(policy, now);
                existing
            } else {
                let options = policy.effective();
                self.polls.push(Poll {
                    common: pin.common.clone(),
                    name: peer.name.clone(),
                    endpoint: peer.url.clone(),
                    policy,
                    due: Some(if options.on_open {
                        now
                    } else {
                        now + interval(options)
                    }),
                    last: None,
                    failures: 0,
                    owners: Vec::new(),
                });
                let Some(poll) = self.polls.last_mut() else {
                    continue;
                };
                poll
            };
            // An edited address needs a foreground fetch or a fresh opening.
            if poll.endpoint != peer.url {
                view.fetch_failed = true;
            }
            poll.owners.push((tag, folder.to_owned(), pin.clone()));
            view.fetch_failed |= poll.failures > 0;
            if let Some(last) = poll.last {
                let age = now.saturating_duration_since(last).as_secs();
                view.fetch_age = Some(view.fetch_age.map_or(age, |old| old.min(age)));
            }
        }
        self.polls.retain(|p| !p.owners.is_empty());
        self.reset_deadline();
    }
}

impl Router {
    fn poll_owner(&self, tag: Tag, folder: &str, pin: &Identity) -> bool {
        if self.ending
            || self.takeover.is_active()
            || self.connections.workspace_of(tag.window) != Some(tag.workspace)
        {
            return false;
        }
        let Some(window) = self.git.windows.get(&tag.window) else {
            return false;
        };
        if window.pins.get(&tag.tab).and_then(|pins| pins.get(folder)) != Some(pin) {
            return false;
        }
        let Some(current) = self
            .model
            .workspace(tag.workspace)
            .and_then(|ws| ws.tabs.iter().find(|t| t.id == tag.tab))
            .and_then(|t| t.git())
            .and_then(|g| g.folder.as_deref())
        else {
            return false;
        };
        // A click changes the tab before the sibling's snapshot arrives.
        // Keep this clock only across a verified link to the same common directory.
        current == folder
            || window.linked.get(&tag.tab).is_some_and(|links| {
                links
                    .iter()
                    .any(|id| id.common == pin.common && id.root.path == current)
            })
    }

    pub(super) fn poll_authorized(&self, op: &Operation) -> bool {
        op.input
            .pin
            .as_ref()
            .is_some_and(|pin| self.poll_owner(op.owner, &op.input.folder, pin))
    }

    pub(in crate::router::git) fn prune_polls(&mut self) {
        if self.git.actions.polls.is_empty() {
            return;
        }
        let mut polls = std::mem::take(&mut self.git.actions.polls);
        polls.retain_mut(|p| {
            p.owners
                .retain(|(tag, folder, pin)| self.poll_owner(*tag, folder, pin));
            !p.owners.is_empty()
        });
        self.git.actions.polls = polls;
        self.git.actions.reset_deadline();
    }

    pub(in crate::router::git) fn poll_repositories(&mut self) {
        if self
            .git
            .actions
            .next_poll
            .is_none_or(|due| due > self.now.at)
        {
            return;
        }
        let now = self.now.at;
        self.prune_polls();
        let mut polls = std::mem::take(&mut self.git.actions.polls);
        for poll in &mut polls {
            if poll.deadline().is_none_or(|due| due > now) {
                continue;
            }
            let actions = &mut self.git.actions;
            if actions.active.len() >= super::SLOTS / 2
                || actions.active.values().any(|op| {
                    op.input
                        .pin
                        .as_ref()
                        .is_some_and(|pin| pin.common == poll.common)
                })
            {
                poll.due = Some(now + Duration::from_secs(2));
                continue;
            }
            let (tag, folder, pin) = &poll.owners[0];
            let input = Input {
                folder: folder.clone(),
                pin: Some(pin.clone()),
                basis: Basis::default(),
                mode: Mode::Background(poll.endpoint.clone()),
                request: Request::Remote(Box::new(Remote::Fetch {
                    name: poll.name.clone(),
                    prune: poll.policy.effective().prune,
                })),
            };
            if actions.start(*tag, input).is_ok() {
                poll.due = None;
            } else {
                poll.finished(false, now);
            }
        }
        self.git.actions.polls = polls;
        self.git.actions.reset_deadline();
    }

    pub(super) fn poll_finished(&mut self, op: &Operation, success: bool) {
        let Some(pin) = &op.input.pin else { return };
        let Request::Remote(request) = &op.input.request else {
            return;
        };
        for poll in &mut self.git.actions.polls {
            match request.as_ref() {
                Remote::Preferences(p) if success => {
                    let policy = if poll.common == pin.common {
                        *p
                    } else {
                        Preferences {
                            global: p.global,
                            ..poll.policy
                        }
                    };
                    poll.configure(policy, self.now.at);
                }
                Remote::Fetch { name, .. } if poll.common == pin.common && *name == poll.name => {
                    if matches!(op.input.mode, Mode::Once) {
                        if !success {
                            continue;
                        }
                        if let Some(peer) =
                            op.input.basis.board.peers.iter().find(|p| p.name == *name)
                        {
                            poll.endpoint.clone_from(&peer.url);
                        }
                    }
                    poll.finished(success, self.now.at);
                }
                _ => continue,
            }
            for (tag, _, _) in &poll.owners {
                // History normally checks only refs. A failed fetch or a policy
                // change must reach the toolbar even if every tip stayed put.
                if let Some(w) = self.git.windows.get_mut(&tag.window) {
                    for rows in w.rows.iter_mut().chain(w.parked.iter_mut().map(|(_, r)| r)) {
                        if rows.tab == tag.tab && rows.generation == tag.request {
                            rows.fetch_changed = true;
                        }
                    }
                }
                self.connections.send(
                    tag.window,
                    ServerMsg::GitChanged {
                        workspace: tag.workspace.into(),
                        tab: tag.tab.into(),
                        generation: tag.request,
                    },
                );
            }
        }
        self.git.actions.reset_deadline();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_does_not_reset_the_clock_or_override_retry_and_disable() {
        let now = Instant::now();
        let mut p = Poll {
            common: Location {
                path: "/repo".into(),
                key: (1, 2),
            },
            name: "origin".into(),
            endpoint: "/remote".into(),
            policy: Preferences::default(),
            due: Some(now),
            last: None,
            failures: 0,
            owners: Vec::new(),
        };
        p.finished(true, now);
        p.configure(p.policy, now + Duration::from_secs(10));
        assert_eq!(p.deadline(), Some(now + Duration::from_mins(5)));
        let later = now + Duration::from_mins(5);
        p.finished(false, later);
        assert_eq!(p.deadline(), Some(later + Duration::from_secs(30)));
        p.finished(false, later);
        assert_eq!(p.deadline(), Some(later + Duration::from_secs(60)));
        assert_eq!(p.last, Some(now));
        let mut prefs = p.policy;
        prefs.global.enabled = false;
        p.configure(prefs, later);
        assert_eq!(p.deadline(), None);
        prefs.custom = true;
        prefs.local.minutes = 15;
        p.configure(prefs, later);
        assert_eq!(p.deadline(), Some(later));
        p.finished(true, later);
        assert_eq!(p.deadline(), Some(later + Duration::from_mins(15)));
    }
}
