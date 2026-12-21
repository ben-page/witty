//! One supervised worker for the current phase only. The router reserves its bounded
//! slot before spawning. No worker or child process waits for a user to review a plan.
use crossbeam_channel::{RecvTimeoutError, Sender, bounded};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use witty_core::git::{
    Failure, Reader,
    write::{Control, Details, Prepared, Preview, Problem, Prompt, Success},
};
use witty_protocol::{
    WirePath, WireText,
    write::{self, Review},
};

use super::{Input, Mode, Operation, Phase, RouterMsg};

pub(crate) struct Notice {
    pub(super) id: u64,
    pub(super) signal: Signal,
}
pub(super) enum Signal {
    Progress(WireText<512>),
    Question {
        challenge: u64,
        kind: Prompt,
        text: WireText<2048>,
        reply: Sender<Option<String>>,
    },
    Complete(Result<Answer, Problem>),
}
pub(super) enum Answer {
    Details(Details, write::Details),
    Review(Arc<Preview>, Box<Review>),
    Applied(Success),
}

struct Supervisor {
    id: u64,
    input: Arc<Input>,
    tx: Sender<RouterMsg>,
    stop: Arc<AtomicBool>,
    count: AtomicU64,
    next: Arc<AtomicU64>,
    deadline: Instant,
}

impl Supervisor {
    fn notify(&self, signal: Signal) -> bool {
        self.tx
            .send(RouterMsg::GitAction(Box::new(Notice {
                id: self.id,
                signal,
            })))
            .is_ok()
    }

    fn review(&self, p: Preview) -> Result<Answer, Problem> {
        let too_large = |_| Problem::new("The change is too large to review.");
        let wire = Review {
            folder: WirePath::new(self.input.target()?).ok_or_else(Problem::invalid)?,
            title: WireText::try_new(&*p.title).map_err(too_large)?,
            description: WireText::try_new(&*p.description).map_err(too_large)?,
            confirm: WireText::try_new(&*p.confirm).map_err(too_large)?,
            destructive: p.destructive,
        };
        Ok(Answer::Review(Arc::new(p), Box::new(wire)))
    }

    fn execute(&self, reader: &dyn Reader, confirmed: Option<&Preview>) -> Result<Answer, Problem> {
        let writer = reader
            .writer()
            .ok_or_else(|| Problem::from(Failure::Unavailable))?;
        let input = &self.input;
        // An inactive checkout may have moved since its last visible snapshot.
        let fresh;
        let basis = if self.background() {
            let pin = input.pin.as_ref().ok_or_else(Problem::stale)?;
            let (_, witty_core::git::Data::Snapshot(board)) = reader.read(
                &input.folder,
                Some(pin),
                &witty_core::git::Query::Snapshot,
                &|| self.cancelled(),
            )?
            else {
                return Err(Problem::stale());
            };
            fresh = witty_core::git::write::Basis {
                board: Arc::from(board),
                ..Default::default()
            };
            &fresh
        } else {
            &input.basis
        };
        let args = (input.pin.as_ref(), basis, &input.request);
        if let Some(plan) = confirmed {
            return writer
                .apply(args.0, args.1, args.2, plan, self)
                .map(Answer::Applied);
        }
        match writer.prepare(args.0, args.1, args.2, self)? {
            Prepared::Confirm(p) if self.background() => {
                if p.watch.as_deref() != self.permitted_peer()
                    || !p.exclusive.is_empty()
                    || !matches!(&input.request,witty_core::git::write::Request::Remote(r) if matches!(r.as_ref(),witty_core::git::remote::Request::Fetch{..}))
                {
                    return Err(Problem::new(
                        "Background fetch stopped. Review this remote again.",
                    ));
                }
                writer
                    .apply(args.0, args.1, args.2, &p, self)
                    .map(Answer::Applied)
            }
            Prepared::Confirm(p) => self.review(p),
            Prepared::Details(details) => {
                let wire = write::Details::from(&details);
                Ok(Answer::Details(details, wire))
            }
        }
    }
}

impl Control for Supervisor {
    fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Acquire) || Instant::now() >= self.deadline
    }
    fn progress(&self, message: &str) {
        if !self.background() && self.count.fetch_add(1, Ordering::Relaxed) < 32 {
            self.notify(Signal::Progress(WireText::cut(message)));
        }
    }
    fn background(&self) -> bool {
        matches!(self.input.mode, Mode::Background(_))
    }
    fn permitted_peer(&self) -> Option<&str> {
        if let Mode::Background(url) = &self.input.mode {
            Some(url)
        } else {
            None
        }
    }
    fn prompt(&self, kind: Prompt, message: &str) -> Option<String> {
        if self.background() || self.cancelled() {
            return None;
        }
        let challenge = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        if challenge > 16 {
            return None;
        }
        let text = WireText::try_new(message).ok()?;
        let (reply, rx) = bounded(1);
        if !self.notify(Signal::Question {
            challenge,
            kind,
            text,
            reply,
        }) {
            return None;
        }
        let until = Instant::now() + Duration::from_secs(120);
        while !self.cancelled() && Instant::now() < until {
            match rx.recv_timeout(Duration::from_millis(75)) {
                Ok(answer) => return answer,
                Err(RecvTimeoutError::Disconnected) => return None,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        None
    }
}

pub(super) fn start(
    id: u64,
    op: &Operation,
    reader: Option<Arc<dyn Reader>>,
    tx: Sender<RouterMsg>,
) -> Result<(), Problem> {
    let reader = reader.ok_or_else(|| Problem::from(Failure::Unavailable))?;
    let confirmed = match &op.phase {
        Phase::Applying(p) => Some(p.clone()),
        Phase::Checking => None,
        Phase::Reviewing(_, _) => return Err(Problem::invalid()),
    };
    let control = Supervisor {
        id,
        input: op.input.clone(),
        tx,
        stop: op.stop.clone(),
        next: op.challenge.clone(),
        count: AtomicU64::new(0),
        deadline: Instant::now()
            + Duration::from_secs(if matches!(op.input.mode, Mode::Background(_)) {
                45
            } else {
                300
            }),
    };
    std::thread::Builder::new()
        .name("git-operation".to_owned())
        .spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(|| {
                control.execute(reader.as_ref(), confirmed.as_deref())
            }))
            .unwrap_or_else(|_| {
                Err(Problem::uncertain(
                    "The Git worker stopped unexpectedly. Inspect the repository before retrying.",
                ))
            });
            control.notify(Signal::Complete(result));
        })
        .map_err(|_| Problem::from(Failure::Busy))?;
    Ok(())
}
