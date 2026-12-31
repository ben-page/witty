//! The tool calls that are worked on, and the question each may have open for the user.
//!
//! A call's own thread waits on its control connection, so this is how the stdin thread reaches it: by answering or
//! closing that connection. Whoever takes a call or a question out of here has ended it. So a call is either answered
//! or cancelled, and a question is either answered or taken back, however the two threads meet.

use std::convert::Infallible;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crossbeam_channel::{Receiver, Sender};
use serde_json::Value;
use witty_agents::ControlCloser;

use super::MAX_CALLS;

/// Names a call for its own thread. Never used again, unlike the client's ids.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct CallKey(u64);

/// Why a call cannot begin.
pub(super) enum Refused {
    TooMany,
    /// Another open call has its id.
    Repeated,
}

/// How far a call's question to the user has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Asked {
    /// There was none.
    No,
    /// It had no answer yet.
    Open,
    /// The client could not show it.
    NotShown,
    /// Yes was passed on.
    Yes,
    /// Another answer was passed on.
    NotYes,
}

/// A question that has ended.
pub(super) struct Ended {
    pub(super) asked: Asked,
    /// Its id, when the client still shows it.
    pub(super) open: Option<String>,
}

#[derive(Default)]
pub(super) struct OpenCalls(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    calls: Vec<OpenCall>,
    last_key: u64,
    last_question: u64,
    /// Questions whose calls were cancelled before the client had been sent them.
    withdrawn: Vec<String>,
}

struct OpenCall {
    key: CallKey,
    /// The client's id.
    id: Value,
    /// Dropped with the call, which wakes its thread.
    _open: Sender<Infallible>,
    connection: Option<ControlCloser>,
    asked: Asked,
    question: Option<Question>,
}

/// A question without an answer.
struct Question {
    id: String,
    /// The client has been sent it.
    sent: bool,
}

impl OpenCalls {
    /// Every change is made whole under the lock, so a thread that panicked with it left nothing half done.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Begins the call the client names `id`. The receiver disconnects when the call has ended.
    pub(super) fn begin(&self, id: &Value) -> Result<(CallKey, Receiver<Infallible>), Refused> {
        let mut inner = self.lock();
        if inner.calls.iter().any(|c| c.id == *id) {
            return Err(Refused::Repeated);
        }
        if inner.calls.len() >= MAX_CALLS {
            return Err(Refused::TooMany);
        }
        inner.last_key += 1;
        let key = CallKey(inner.last_key);
        let (open, ended) = crossbeam_channel::bounded(0);
        inner.calls.push(OpenCall {
            key,
            id: id.clone(),
            _open: open,
            connection: None,
            asked: Asked::No,
            question: None,
        });
        Ok((key, ended))
    }

    /// Call `key` now waits on `connection`. False when it was cancelled.
    pub(super) fn connected(&self, key: CallKey, connection: ControlCloser) -> bool {
        self.lock().call(key).is_some_and(|c| {
            c.connection = Some(connection);
            true
        })
    }

    /// Opens a question for call `key` and gives its id; `None` when the call was cancelled. The caller sends it to
    /// the client, then says so with [`sent`](Self::sent).
    pub(super) fn ask(&self, key: CallKey) -> Option<String> {
        let mut inner = self.lock();
        let number = inner.last_question + 1;
        let call = inner.call(key)?;
        let id = format!("witty-{number}");
        call.asked = Asked::Open;
        call.question = Some(Question {
            id: id.clone(),
            sent: false,
        });
        inner.last_question = number;
        Some(id)
    }

    /// The client has been sent `question` of call `key`. False when the call was cancelled meanwhile: the caller then
    /// takes the question back.
    pub(super) fn sent(&self, key: CallKey, question: &str) -> bool {
        let mut inner = self.lock();
        if let Some(open) = inner.call(key).and_then(|c| c.question.as_mut()) {
            open.sent = true;
        }
        let withdrawn = inner.withdrawn.iter().position(|q| q == question);
        withdrawn
            .map(|at| inner.withdrawn.swap_remove(at))
            .is_none()
    }

    /// Passes the user's answer to `question` on to Witty. With no `action` the user was not asked, so the question is
    /// ended by closing its connection. Does nothing for a question that is not open.
    pub(super) fn answer(&self, question: &str, action: Option<&str>) {
        let connection = {
            let mut inner = self.lock();
            let mut calls = inner.calls.iter_mut();
            let Some(call) = calls.find(|c| c.question.as_ref().is_some_and(|q| q.id == question))
            else {
                return;
            };
            call.question = None;
            call.asked = match action {
                None => Asked::NotShown,
                Some("accept") => Asked::Yes,
                Some(_) => Asked::NotYes,
            };
            call.connection.clone()
        };
        let Some(connection) = connection else {
            return;
        };
        if action.is_none_or(|action| connection.answer(action).is_err()) {
            connection.close();
        }
    }

    /// Ends the question of call `key`, if it has one, and forgets it.
    pub(super) fn end_question(&self, key: CallKey) -> Ended {
        let mut inner = self.lock();
        let Some(call) = inner.call(key) else {
            return Ended {
                asked: Asked::No,
                open: None,
            };
        };
        Ended {
            asked: std::mem::replace(&mut call.asked, Asked::No),
            open: call.question.take().map(|q| q.id),
        }
    }

    /// Ends call `key`. False when it was cancelled before.
    pub(super) fn finish(&self, key: CallKey) -> bool {
        let mut inner = self.lock();
        let at = inner.calls.iter().position(|c| c.key == key);
        at.map(|at| inner.calls.swap_remove(at)).is_some()
    }

    /// Cancels the call the client names `id`: closes its connection, so that Witty ends what is open there, and gives
    /// the question to take back. One that is still being sent is taken back by its sender ([`sent`](Self::sent)).
    pub(super) fn cancel(&self, id: &Value) -> Option<String> {
        let mut inner = self.lock();
        let at = inner.calls.iter().position(|c| c.id == *id)?;
        let call = inner.calls.swap_remove(at);
        inner.cut(call)
    }

    /// Cancels every call and gives the questions to take back, as [`cancel`](Self::cancel) does.
    pub(super) fn cancel_all(&self) -> Vec<String> {
        let mut inner = self.lock();
        let calls = std::mem::take(&mut inner.calls);
        calls.into_iter().filter_map(|c| inner.cut(c)).collect()
    }
}

impl Inner {
    fn call(&mut self, key: CallKey) -> Option<&mut OpenCall> {
        self.calls.iter_mut().find(|c| c.key == key)
    }

    /// Closes the connection of `call` and gives its open question if the client has been sent it.
    fn cut(&mut self, call: OpenCall) -> Option<String> {
        if let Some(connection) = call.connection {
            connection.close();
        }
        let question = call.question?;
        if question.sent {
            return Some(question.id);
        }
        self.withdrawn.push(question.id);
        None
    }
}
