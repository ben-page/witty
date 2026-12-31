//! [`ProcessScopes`] through systemd's user manager: each process gets a transient scope.
//!
//! One thread, `witty-scopes`, owns the bus connection, because connecting can take far longer than a placement may.
//! A caller waits for its answer only until its own deadline. The thread ends when the [`SystemdScopes`] is dropped,
//! once the call it is in has returned.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{RecvTimeoutError, Sender, bounded, unbounded};
use witty_dbus::{
    BusAddress, Connection, DbusError, ScopeRequest, pid_on_bus, start_scope, unit_stops_with,
};

use super::{ProcessScopes, ScopeError, ScopeLabel};
use crate::unix::ipc::own_euid;
use crate::unix::procfs::ProcFs;
use crate::unix::random::random_nonce;

/// How long no placement is tried after the bus could not be reached or did not answer.
const PAUSE: Duration = Duration::from_secs(30);
/// How often the process's cgroup is read while systemd moves it: the kernel gives no notice of a move.
const MOVE_POLL: Duration = Duration::from_millis(2);

/// Scopes from the user's systemd. It never stops one: a scope goes when its last process does.
///
/// After [`ScopeError::NoBus`] or [`ScopeError::TimedOut`], every placement is [`ScopeError::Paused`] for 30 s.
pub struct SystemdScopes {
    requests: Sender<Request>,
    pause: Mutex<Pause>,
    now: Box<dyn Fn() -> Instant + Send + Sync>,
}

impl SystemdScopes {
    /// The user's systemd, on `$XDG_RUNTIME_DIR/bus`. `None` where scopes are not used: this process is not in a
    /// cgroup v2 below its user's manager (`user@<uid>.service`), or has no runtime folder. Connects at the first
    /// placement.
    #[must_use]
    pub fn for_this_process() -> Option<Self> {
        let procfs = ProcFs::system();
        let uid = own_euid();
        let cgroup = procfs.cgroup(std::process::id());
        let runtime_dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        let bus = user_bus(cgroup.as_deref(), uid, runtime_dir.as_deref())?;
        let bus = [BusAddress::UnixPath(bus)];
        let connect = move || Connection::open(&bus, uid);
        Some(Self::new(connect, procfs, Instant::now))
    }

    /// Scopes from the systemd on the bus `connect` reaches. `now` times the pause; deadlines are on the real clock.
    fn new(
        connect: impl FnMut() -> Result<Connection, DbusError> + Send + 'static,
        procfs: ProcFs,
        now: impl Fn() -> Instant + Send + Sync + 'static,
    ) -> Self {
        // Unbounded, so that sending never waits: each caller has at most one request in it, and the pause keeps
        // callers away from a thread that is stuck.
        let (requests, inbox) = unbounded::<Request>();
        let mut worker = Worker {
            connect: Box::new(connect),
            procfs,
            bus: None,
        };
        let started = thread::Builder::new()
            .name("witty-scopes".into())
            .spawn(move || {
                for request in inbox {
                    let placed = worker.place(&request);
                    // Nobody waits for it any more when the deadline has passed.
                    let _ = request.answer.send(placed);
                }
            });
        if let Err(error) = started {
            // The inbox went with the closure, so every placement fails at once.
            tracing::debug!(%error, "cannot start the scopes thread");
        }
        Self {
            requests,
            pause: Mutex::default(),
            now: Box::new(now),
        }
    }

    /// Has the thread place the process, and waits for it until `deadline`.
    fn ask(&self, pid: u32, label: ScopeLabel, deadline: Instant) -> Result<(), ScopeError> {
        let (answer, placed) = bounded(1);
        let request = Request {
            pid,
            label,
            deadline,
            answer,
        };
        // Both failures mean that the thread has ended.
        self.requests.send(request).map_err(|_| ScopeError::NoBus)?;
        placed.recv_deadline(deadline).unwrap_or_else(|e| match e {
            RecvTimeoutError::Timeout => Err(ScopeError::TimedOut),
            RecvTimeoutError::Disconnected => Err(ScopeError::NoBus),
        })
    }

    /// Runs `f` on the pause and the time.
    fn with_pause<T>(&self, f: impl FnOnce(&mut Pause, Instant) -> T) -> T {
        let now = (self.now)();
        f(
            &mut self.pause.lock().unwrap_or_else(PoisonError::into_inner),
            now,
        )
    }
}

impl ProcessScopes for SystemdScopes {
    fn place(&self, pid: u32, label: ScopeLabel, deadline: Instant) -> Result<(), ScopeError> {
        if self.with_pause(|pause, now| pause.is_on(now)) {
            return Err(ScopeError::Paused);
        }
        let placed = self.ask(pid, label, deadline);
        // Begun here, not on the thread, which may still be stuck in the call that ran out of time.
        if let Err(error @ (ScopeError::NoBus | ScopeError::TimedOut)) = placed
            && self.with_pause(Pause::begin)
        {
            tracing::warn!(%error, "programs start outside a scope of their own for {PAUSE:?}");
        }
        placed
    }
}

/// The time in which no placement is tried.
#[derive(Debug, Default)]
struct Pause {
    until: Option<Instant>,
}

impl Pause {
    fn is_on(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| now < until)
    }

    /// Begins a pause at `now`. False, changing nothing, when one is on: placements that waited together fail
    /// together.
    fn begin(&mut self, now: Instant) -> bool {
        let begins = !self.is_on(now);
        if begins {
            self.until = Some(now + PAUSE);
        }
        begins
    }
}

/// One placement, for the thread.
struct Request {
    pid: u32,
    label: ScopeLabel,
    deadline: Instant,
    answer: Sender<Result<(), ScopeError>>,
}

/// What the thread owns.
struct Worker {
    connect: Box<dyn FnMut() -> Result<Connection, DbusError> + Send>,
    procfs: ProcFs,
    bus: Option<Bus>,
}

/// An open connection, and what was asked on it once.
struct Bus {
    connection: Connection,
    terms: Option<Terms>,
}

/// What the bus and systemd say about this process.
enum Terms {
    /// The bus sees it under its own pid, and a stop of any of these units stops its own.
    Known { stops_with: Vec<String> },
    /// The bus sees it under another pid.
    ForeignPids,
}

impl Worker {
    fn place(&mut self, request: &Request) -> Result<(), ScopeError> {
        let kept = self.bus.is_some();
        match self.attempt(request) {
            // The connection may have ended since it was last used.
            Err(ScopeError::NoBus) if kept => self.attempt(request),
            placed => placed,
        }
    }

    /// One try, on the kept connection or a new one. Keeps the connection unless it has ended.
    fn attempt(&mut self, request: &Request) -> Result<(), ScopeError> {
        time_left(request.deadline)?;
        let mut bus = match self.bus.take() {
            Some(bus) => bus,
            None => Bus {
                connection: (self.connect)().map_err(|e| match failure(&e) {
                    // Whatever it said, there is no bus to ask.
                    ScopeError::Refused => ScopeError::NoBus,
                    other => other,
                })?,
                terms: None,
            },
        };
        let placed = self.place_on(&mut bus, request);
        if placed != Err(ScopeError::NoBus) {
            self.bus = Some(bus);
        }
        placed
    }

    fn place_on(&self, bus: &mut Bus, request: &Request) -> Result<(), ScopeError> {
        let connection = &bus.connection;
        let terms = match &mut bus.terms {
            Some(terms) => terms,
            none => none.insert(ask_terms(connection, request.deadline)?),
        };
        let Terms::Known { stops_with } = terms else {
            return Err(ScopeError::ForeignPids);
        };
        let (name, description) = name_and_description(request.label)?;
        let scope = ScopeRequest {
            name: &name,
            description: &description,
            pid: request.pid,
            part_of: stops_with,
        };
        start_scope(connection, &scope, time_left(request.deadline)?).map_err(|e| failure(&e))?;
        self.wait_until_in(&name, request)
    }

    /// Waits until the process is in the scope `name`: systemd replies before it has moved it.
    fn wait_until_in(&self, name: &str, request: &Request) -> Result<(), ScopeError> {
        loop {
            match self.procfs.cgroup(request.pid) {
                Some(path) if path.rsplit('/').next() == Some(name) => return Ok(()),
                Some(_) => {}
                // It has ended (a cancelled start), which says nothing about the bus.
                None => return Err(ScopeError::Refused),
            }
            thread::sleep(MOVE_POLL.min(time_left(request.deadline)?));
        }
    }
}

/// Asks the bus and systemd about this process.
fn ask_terms(connection: &Connection, deadline: Instant) -> Result<Terms, ScopeError> {
    let own = std::process::id();
    let seen = pid_on_bus(connection, time_left(deadline)?).map_err(|e| failure(&e))?;
    if seen != own {
        tracing::debug!(own, seen, "the bus sees this process under another pid");
        return Ok(Terms::ForeignPids);
    }
    let stops_with =
        unit_stops_with(connection, own, time_left(deadline)?).map_err(|e| failure(&e))?;
    Ok(Terms::Known { stops_with })
}

/// The time until `deadline`, or [`ScopeError::TimedOut`] once it has passed.
fn time_left(deadline: Instant) -> Result<Duration, ScopeError> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(ScopeError::TimedOut);
    }
    Ok(left)
}

/// What a failed call means for the placement.
fn failure(error: &DbusError) -> ScopeError {
    tracing::debug!(%error, "asking for a scope failed");
    match error {
        DbusError::Timeout(_) => ScopeError::TimedOut,
        DbusError::Io(_) | DbusError::Disconnected => ScopeError::NoBus,
        _ => ScopeError::Refused,
    }
}

/// A new scope's name, unlike any other's, and its description.
fn name_and_description(label: ScopeLabel) -> Result<(String, String), ScopeError> {
    let nonce = random_nonce().map_err(|error| {
        tracing::debug!(%error, "no random name for a scope");
        ScopeError::Refused
    })?;
    Ok(match label {
        ScopeLabel::Terminal(id) => {
            let id = id.get();
            (
                format!("witty-terminal-{id}-{nonce}.scope"),
                format!("Witty terminal {id}"),
            )
        }
        ScopeLabel::Server => (
            format!("witty-server-{nonce}.scope"),
            "Witty server".to_owned(),
        ),
        ScopeLabel::Window => (
            format!("witty-window-{nonce}.scope"),
            "Witty window".to_owned(),
        ),
    })
}

/// The socket of the user's bus, or `None` where scopes are not used: `cgroup` (this process's, in cgroup v2) is not
/// below the manager of user `uid`, or `runtime_dir` is no absolute path.
fn user_bus(cgroup: Option<&str>, uid: u32, runtime_dir: Option<&Path>) -> Option<PathBuf> {
    let runtime_dir = runtime_dir.filter(|dir| dir.is_absolute())?;
    below_user_manager(cgroup?, uid).then(|| runtime_dir.join("bus"))
}

/// Whether the cgroup path is below `user@<uid>.service`. Elsewhere, as in a login session's scope, programs can
/// outlive the user's manager, and a scope of it would end them with it.
fn below_user_manager(cgroup: &str, uid: u32) -> bool {
    let manager = format!("user@{uid}.service");
    let mut parts = cgroup.split('/');
    parts.any(|part| part == manager) && parts.next().is_some()
}

#[cfg(test)]
mod tests;
