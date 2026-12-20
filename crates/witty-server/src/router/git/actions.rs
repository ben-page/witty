//! Bounded operation queue. A slot covers waiting for a worker, review, execution and
//! delivery. Linked worktrees serialize on the common Git directory. A human deciding
//! whether to proceed holds no repository lock. See `access`, `worker` and `finish`.
use super::{Router, RouterMsg, Tag};
use crossbeam_channel::Sender;
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use witty_core::{
    TabId, WindowId, WorkspaceId,
    git::{
        Failure, Identity, Reader,
        write::{Basis, Preview, Problem, Request},
    },
};
use witty_protocol::{
    ServerMsg,
    write::{Command, Event, Outcome, remote::Name},
};

mod access;
mod finish;
mod worker;
pub(crate) use worker::Notice;

const SLOTS: usize = 8;
const REVIEW_TIME: Duration = Duration::from_secs(300);
const INTERVAL: Duration = Duration::from_secs(300);

impl Tag {
    fn event(self, operation: u64, event: Event) -> ServerMsg {
        ServerMsg::GitEvent {
            workspace: self.workspace.into(),
            tab: self.tab.into(),
            request: self.request,
            operation,
            event: Box::new(event),
        }
    }
}

pub(super) struct Watch {
    pub(super) pin: Identity,
    name: Name,
    endpoint: String,
    next: Instant,
}

enum Mode {
    Once,
    Subscribe(Name),
    Background(String),
}

struct Input {
    request: Request,
    folder: String,
    pin: Option<Identity>,
    basis: Basis,
    mode: Mode,
}

impl Input {
    fn same_repo(&self, other: &Self) -> bool {
        match (&self.pin, &other.pin) {
            (Some(a), Some(b)) => a.common.key == b.common.key,
            (None, None) => true, // No common dir yet. Serialize all destination reservations.
            _ => false,
        }
    }

    fn target(&self) -> Result<&str, Problem> {
        if let Some(pin) = &self.pin {
            return Ok(&pin.root.path);
        }
        if let Request::Remote(r) = &self.request
            && let witty_core::git::remote::Request::New { path, .. } = r.as_ref()
        {
            return Ok(path);
        }
        Err(Problem::invalid())
    }
}

enum Phase {
    Checking,
    Reviewing(Arc<Preview>, Instant),
    Applying(Arc<Preview>),
}

struct Operation {
    owner: Tag,
    viewer: Option<Tag>,
    input: Arc<Input>,
    phase: Phase,
    running: bool,
    stop: Arc<AtomicBool>,
    challenge: Arc<AtomicU64>,
    prompt: Option<(u64, Sender<Option<String>>)>,
}

impl Operation {
    fn cancel(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.prompt = None;
    }
    fn attempted(&self) -> bool {
        self.running
            && (matches!(self.phase, Phase::Applying(_))
                || matches!(self.input.mode, Mode::Background(_)))
    }
}

struct Record {
    tag: Tag,
    folder: String,
    operation: u64,
    outcome: Outcome,
}

pub(super) struct Coordinator {
    reader: Option<Arc<dyn Reader>>,
    tx: Sender<RouterMsg>,
    active: HashMap<u64, Operation>,
    queue: VecDeque<u64>,
    next: u64,
    recent: VecDeque<Record>,
}

impl Coordinator {
    pub(super) fn new(reader: Option<Arc<dyn Reader>>, tx: Sender<RouterMsg>) -> Self {
        Self {
            reader,
            tx,
            active: HashMap::new(),
            queue: VecDeque::new(),
            next: 0,
            recent: VecDeque::new(),
        }
    }
    pub(super) fn idle(&self) -> bool {
        self.active.is_empty()
    }
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.active
            .values()
            .filter_map(|op| match op.phase {
                Phase::Reviewing(_, expires) => Some(expires),
                _ => None,
            })
            .min()
    }
    pub(super) fn revoke(&mut self, common: &witty_core::git::Location) {
        for op in self.active.values_mut() {
            if op.input.pin.as_ref().is_some_and(|id| &id.common == common)
                && (!op.attempted() || !matches!(op.input.mode, Mode::Once) || op.prompt.is_some())
            {
                op.cancel();
            }
        }
    }

    pub(super) fn shutdown(&mut self) {
        for op in self.active.values_mut() {
            op.cancel();
        }
    }

    fn start(&mut self, owner: Tag, input: Input) -> Result<u64, Problem> {
        if self.active.len() >= SLOTS || self.active.values().any(|op| op.owner.tab == owner.tab) {
            return Err(Failure::Busy.into());
        }
        self.next = self.next.checked_add(1).ok_or_else(Problem::invalid)?;
        let id = self.next;
        self.active.insert(
            id,
            Operation {
                owner,
                viewer: None,
                input: Arc::new(input),
                phase: Phase::Checking,
                running: false,
                stop: Arc::default(),
                challenge: Arc::default(),
                prompt: None,
            },
        );
        self.queue.push_back(id);
        Ok(id)
    }

    fn recovered(&mut self, tag: Tag, folder: &str) -> ServerMsg {
        if let Some((&id, op)) = self
            .active
            .iter_mut()
            .find(|(_, op)| op.owner.tab == tag.tab && op.input.folder == folder)
        {
            op.viewer = Some(tag);
            return tag.event(
                id,
                Event::Progress(witty_protocol::WireText::cut("Git is still running…")),
            );
        }
        if let Some(record) = self
            .recent
            .iter()
            .rev()
            .find(|r| r.tag.tab == tag.tab && r.folder == folder)
        {
            let mut result = record.outcome.clone();
            result.watch = None;
            return tag.event(record.operation, Event::Finished(Box::new(result)));
        }
        tag.event(0, Event::Idle)
    }
}

impl Router {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::router) fn queue_pr_checkout(
        &mut self,
        tag: Tag,
        folder: String,
        pin: Identity,
        basis: Basis,
        remote: String,
        remote_ref: String,
        branch: String,
        worktree_path: Option<String>,
    ) -> Result<(), String> {
        let input = Input {
            request: Request::Remote(Box::new(
                witty_core::git::remote::Request::CheckoutPullRequest {
                    name: remote,
                    remote_ref,
                    branch,
                    worktree_path,
                },
            )),
            folder,
            pin: Some(pin),
            basis,
            mode: Mode::Once,
        };
        let id = self.git.actions.start(tag, input).map_err(|e| e.message)?;
        self.connections.send(
            tag.window,
            tag.event(
                id,
                Event::Progress(witty_protocol::WireText::cut("Waiting for Git…")),
            ),
        );
        Ok(())
    }

    pub(in crate::router) fn git_action(
        &mut self,
        window: WindowId,
        workspace: WorkspaceId,
        tab: TabId,
        request: u64,
        generation: u64,
        command: Command,
    ) {
        let tag = Tag {
            window,
            workspace,
            tab,
            request,
        };
        let Some(folder) = self.git_folder(tag).map(str::to_owned) else {
            // A request and a tab switch can cross in flight. Release the original
            // form without looking up or revealing the newly active checkout.
            if self.connections.workspace_of(window) == Some(workspace) {
                let event = match command {
                    Command::Prepare(_) | Command::Watch(_) | Command::Tick => {
                        failure(Failure::Cancelled.into())
                    }
                    Command::Recover => Event::Idle,
                    _ => return,
                };
                self.connections.send(window, tag.event(0, event));
            }
            return;
        };
        match command {
            Command::Confirm(id) => self.confirm_git(tag, id, generation),
            Command::Cancel(id) => self.cancel_git(tag, id),
            Command::Reply {
                operation,
                challenge,
                answer,
            } => {
                if let Some(op) = self.git.actions.active.get_mut(&operation)
                    && op.owner == tag
                    && op.input.folder == folder
                    && op.input.basis.generation == generation
                    && op.prompt.as_ref().is_some_and(|(c, _)| *c == challenge)
                    && let Some((_, tx)) = op.prompt.take()
                {
                    let _ = tx.try_send(answer.map(witty_protocol::WireText::into_string));
                }
            }
            Command::Recover => {
                let msg = self.git.actions.recovered(tag, &folder);
                self.connections.send(window, msg);
            }
            Command::Stop => {
                if let Some(w) = self.git.windows.get_mut(&window) {
                    w.subscriptions.remove(&tab);
                }
                for op in self.git.actions.active.values_mut() {
                    if op.owner.tab == tab && matches!(op.input.mode, Mode::Background(_)) {
                        op.cancel();
                    }
                }
            }
            command @ (Command::Prepare(_) | Command::Watch(_) | Command::Tick) => {
                let result = self
                    .git_input(tag, generation, folder, &command)
                    .and_then(|input| self.git.actions.start(tag, input));
                let message = match result {
                    Ok(id) => tag.event(
                        id,
                        Event::Progress(witty_protocol::WireText::cut("Waiting for Git…")),
                    ),
                    Err(e) => tag.event(0, failure(e)),
                };
                self.connections.send(window, message);
            }
        }
        self.start_ready();
    }

    fn confirm_git(&mut self, tag: Tag, id: u64, generation: u64) {
        let Some(op) = self.git.actions.active.get_mut(&id) else {
            return;
        };
        if op.owner != tag || op.input.basis.generation != generation {
            return;
        }
        let Phase::Reviewing(plan, expires) = &op.phase else {
            return;
        };
        if *expires <= self.now.at {
            self.finish_action(
                id,
                Err(Problem::new("The review expired. Review the change again.")),
            );
            return;
        }
        op.phase = Phase::Applying(plan.clone());
        self.git.actions.queue.push_back(id);
        self.connections.send(
            tag.window,
            tag.event(
                id,
                Event::Progress(witty_protocol::WireText::cut("Waiting to apply…")),
            ),
        );
    }

    fn cancel_git(&mut self, tag: Tag, id: u64) {
        let Some(op) = self.git.actions.active.get_mut(&id) else {
            return;
        };
        if op.owner != tag && op.viewer != Some(tag) {
            return;
        }
        op.cancel();
        if !op.running {
            self.finish_action(id, Err(Failure::Cancelled.into()));
        }
    }

    /// Revalidate the selection and live occupancy on the router immediately before
    /// giving the worker its slot. The worker then checks all filesystem evidence.
    pub(in crate::router) fn start_ready(&mut self) {
        for _ in 0..self.git.actions.queue.len() {
            let Some(id) = self.git.actions.queue.pop_front() else {
                break;
            };
            let Some(op) = self.git.actions.active.get(&id) else {
                continue;
            };
            if self
                .git
                .actions
                .active
                .values()
                .any(|other| other.running && op.input.same_repo(&other.input))
            {
                self.git.actions.queue.push_back(id);
                continue;
            }
            if let Err(e) = self.authorize(op) {
                self.finish_action(id, Err(e));
                continue;
            }
            let actions = &mut self.git.actions;
            if let Some(op) = actions.active.get_mut(&id) {
                match worker::start(id, op, actions.reader.clone(), actions.tx.clone()) {
                    Ok(()) => op.running = true,
                    Err(e) => self.finish_action(id, Err(e)),
                }
            }
        }
    }
}

fn failure(error: Problem) -> Event {
    Event::Finished(Box::new(Outcome::from_result(Err(error), false)))
}
