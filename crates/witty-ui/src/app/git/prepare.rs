//! Prepare patch rows on one thread per window. Only the newest waiting job is useful.
//! Replacing a selection drops its receiver, including a result already in flight.

use super::diff::Patch;
use crossbeam_channel::{Receiver, Sender, TryRecvError, bounded};

struct Job {
    raw: String,
    truncated: bool,
    result: Sender<Patch>,
    ctx: egui::Context,
}

struct Worker {
    send: Sender<Job>,
    pending: Receiver<Job>,
}

impl Worker {
    fn start() -> std::io::Result<Self> {
        let (send, pending) = bounded::<Job>(1);
        let jobs = pending.clone();
        std::thread::Builder::new()
            .name("git-diff".into())
            .spawn(move || {
                for job in jobs {
                    let patch = Patch::new(job.raw, job.truncated);
                    if job.result.try_send(patch).is_ok() {
                        job.ctx.request_repaint();
                    }
                }
            })?;
        Ok(Self { send, pending })
    }
}

#[derive(Default)]
pub(super) struct Queue(Option<Worker>);

pub(super) enum Work {
    Waiting(String, bool),
    Sent(Receiver<Patch>),
}

impl Queue {
    pub(super) fn poll(
        &mut self,
        ctx: &egui::Context,
        job: &mut Option<Work>,
    ) -> Result<Option<Patch>, ()> {
        match job.take() {
            None => Ok(None),
            Some(Work::Waiting(raw, truncated)) => {
                if self.0.is_none() {
                    self.0 = Some(Worker::start().map_err(|_| ())?);
                }
                let worker = self.0.as_ref().ok_or(())?;
                let (result, answer) = bounded(1);
                let _ = worker.pending.try_recv();
                worker
                    .send
                    .try_send(Job {
                        raw,
                        truncated,
                        result,
                        ctx: ctx.clone(),
                    })
                    .map_err(|_| ())?;
                *job = Some(Work::Sent(answer));
                Ok(None)
            }
            Some(Work::Sent(answer)) => match answer.try_recv() {
                Ok(patch) => Ok(Some(patch)),
                Err(TryRecvError::Empty) => {
                    *job = Some(Work::Sent(answer));
                    Ok(None)
                }
                Err(TryRecvError::Disconnected) => {
                    self.0 = None;
                    Err(())
                }
            },
        }
    }
}
