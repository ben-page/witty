//! Replies, expiring reviews and reconnecting viewers. Only a running command can
//! outlive its owner. No draft, credentials, proof or prompt goes into the result cache.
use super::{
    INTERVAL, Mode, Operation, Phase, REVIEW_TIME, Record, Router, Watch,
    worker::{Answer, Notice, Signal},
};
use std::sync::atomic::Ordering;
use witty_core::git::{
    Failure,
    write::{Problem, Success},
};
use witty_protocol::write::{Event, Outcome};

impl Router {
    pub(in crate::router) fn git_notice(&mut self, notice: Notice) {
        let Notice { id, signal } = notice;
        let Some(op) = self.git.actions.active.get(&id) else {
            return;
        };
        if !op.running {
            return;
        }
        let tag = op.owner;
        match signal {
            Signal::Progress(text) => {
                if let Some(viewer) = op.viewer
                    && viewer != tag
                    && self.git_folder(viewer) == Some(&op.input.folder)
                {
                    self.connections.send(
                        viewer.window,
                        viewer.event(id, Event::Progress(text.clone())),
                    );
                }
                self.connections
                    .send(tag.window, tag.event(id, Event::Progress(text)));
            }
            Signal::Question {
                challenge,
                kind,
                text,
                reply,
            } => {
                if self.git_folder(tag) == Some(&op.input.folder)
                    && !op.stop.load(Ordering::Acquire)
                    && !self.ending
                    && op.prompt.is_none()
                    && op.viewer.is_none()
                    && let Some(op) = self.git.actions.active.get_mut(&id)
                {
                    op.prompt = Some((challenge, reply));
                    self.connections.send(
                        tag.window,
                        tag.event(
                            id,
                            Event::Prompt {
                                challenge,
                                kind,
                                text,
                            },
                        ),
                    );
                }
            }
            Signal::Complete(result) => {
                self.deliver_git(id, result);
                self.start_ready();
            }
        }
    }

    fn deliver_git(&mut self, id: u64, result: Result<Answer, Problem>) {
        let Some(op) = self.git.actions.active.get(&id) else {
            return;
        };
        let tag = op.owner;
        let answer = match result {
            Ok(Answer::Applied(s)) => return self.finish_action(id, Ok(s)),
            Err(e) => return self.finish_action(id, Err(e)),
            Ok(answer) => answer,
        };
        if op.stop.load(Ordering::Acquire) {
            return self.finish_action(id, Err(Failure::Cancelled.into()));
        }
        if let Err(e) = self.authorize(op) {
            return self.finish_action(id, Err(e));
        }
        match answer {
            Answer::Review(plan, review) => {
                if let Err(e) = self.check_occupancy(&plan.exclusive) {
                    return self.finish_action(id, Err(e));
                }
                if let Some(op) = self.git.actions.active.get_mut(&id) {
                    op.running = false;
                    op.prompt = None;
                    op.phase = Phase::Reviewing(plan, self.now.at + REVIEW_TIME);
                }
                self.connections
                    .send(tag.window, tag.event(id, Event::Review(review)));
            }
            Answer::Details(details, wire) => {
                self.git.actions.active.remove(&id);
                if let Some(rows) = self
                    .git
                    .windows
                    .get_mut(&tag.window)
                    .and_then(|w| w.rows.as_mut())
                {
                    rows.remember_details(tag.request, &details);
                    self.connections
                        .send(tag.window, tag.event(id, Event::Details(wire)));
                }
            }
            Answer::Applied(_) => unreachable!(),
        }
    }

    pub(super) fn finish_action(&mut self, id: u64, result: Result<Success, Problem>) {
        let Some(op) = self.git.actions.active.remove(&id) else {
            return;
        };
        self.git.actions.queue.retain(|&n| n != id);
        let attempted = op.attempted();
        let mut outcome = Outcome::from_result(result, attempted);
        self.configure_watch(&op, &mut outcome);
        if attempted {
            self.refresh_contexts(&op.input);
            let recent = &mut self.git.actions.recent;
            recent.retain(|r| r.tag.tab != op.owner.tab || r.folder != op.input.folder);
            if recent.len() >= 32 {
                recent.pop_front();
            }
            recent.push_back(Record {
                tag: op.owner,
                folder: op.input.folder.clone(),
                operation: id,
                outcome: outcome.clone(),
            });
        }
        self.publish(&op, id, Event::Finished(Box::new(outcome)));
    }

    fn configure_watch(&mut self, op: &Operation, outcome: &mut Outcome) {
        let tag = op.owner;
        if self.git_folder(tag) != Some(&op.input.folder) {
            return;
        }
        let Some(w) = self.git.windows.get_mut(&tag.window) else {
            return;
        };
        if let (Mode::Subscribe(name), Some(pin), Phase::Applying(plan)) =
            (&op.input.mode, &op.input.pin, &op.phase)
            && outcome.success
            && !op.stop.load(Ordering::Acquire)
            && let Some(endpoint) = &plan.watch
        {
            w.subscriptions.insert(
                tag.tab,
                Watch {
                    pin: pin.clone(),
                    name: name.clone(),
                    endpoint: endpoint.clone(),
                    next: self.now.at + INTERVAL,
                },
            );
            outcome.watch = Some(name.clone());
        } else if matches!(op.input.mode, Mode::Background(_)) && !outcome.success {
            w.subscriptions.remove(&tag.tab);
        }
    }

    fn publish(&mut self, op: &Operation, id: u64, event: Event) {
        if let Some(viewer) = op.viewer
            && viewer != op.owner
            && self.git_folder(viewer) == Some(&op.input.folder)
        {
            self.connections
                .send(viewer.window, viewer.event(id, event.clone()));
        }
        if self.connections.workspace_of(op.owner.window) == Some(op.owner.workspace) {
            self.connections
                .send(op.owner.window, op.owner.event(id, event));
        }
    }

    pub(in crate::router::git) fn expire_actions(&mut self) {
        if self.git.actions.idle() {
            return;
        }
        let mut end = Vec::new();
        for (&id, op) in &self.git.actions.active {
            let detached = self.ending || self.git_folder(op.owner) != Some(&op.input.folder);
            if op.running {
                if detached && (!op.attempted() || op.prompt.is_some()) {
                    op.stop.store(true, Ordering::Release);
                }
                continue;
            }
            if let Phase::Reviewing(_, expires) = op.phase
                && expires <= self.now.at
            {
                end.push((
                    id,
                    Problem::new("The review expired. Review the change again."),
                ));
            } else if detached || op.stop.load(Ordering::Acquire) {
                end.push((id, Failure::Cancelled.into()));
            }
        }
        for (id, reason) in end {
            self.finish_action(id, Err(reason));
        }
        self.start_ready();
    }
}
