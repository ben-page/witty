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
}

struct OpenCall {
    key: CallKey,
    /// The client's id.
    id: Value,
    /// Dropped with the call, which wakes its thread.
    _open: Sender<Infallible>,
    connection: Option<ControlCloser>,
    asked: Asked,
    /// The open question's id.
    question: Option<String>,
}

impl OpenCall {
    /// Closes the call's connection and gives its open question.
    fn cut(self) -> Option<String> {
        if let Some(connection) = self.connection {
            connection.close();
        }
        self.question
    }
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

    /// Whether call `key` was neither finished nor cancelled.
    pub(super) fn is_open(&self, key: CallKey) -> bool {
        self.lock().call(key).is_some()
    }

    /// Opens a question for call `key` and gives its id; `None` when the call was cancelled.
    pub(super) fn ask(&self, key: CallKey) -> Option<String> {
        let mut inner = self.lock();
        let number = inner.last_question + 1;
        let call = inner.call(key)?;
        let id = format!("witty-{number}");
        call.asked = Asked::Open;
        call.question = Some(id.clone());
        inner.last_question = number;
        Some(id)
    }

    /// Passes the user's answer to `question` on to Witty. With no `action` the user was not asked, so the question is
    /// ended by closing its connection. Does nothing for a question that is not open.
    pub(super) fn answer(&self, question: &str, action: Option<&str>) {
        let connection = {
            let mut inner = self.lock();
            let mut calls = inner.calls.iter_mut();
            let Some(call) = calls.find(|c| c.question.as_deref() == Some(question)) else {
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
            open: call.question.take(),
        }
    }

    /// Ends call `key`. False when it was cancelled before.
    pub(super) fn finish(&self, key: CallKey) -> bool {
        let mut inner = self.lock();
        let at = inner.calls.iter().position(|c| c.key == key);
        at.map(|at| inner.calls.swap_remove(at)).is_some()
    }

    /// Cancels the call the client names `id`: closes its connection, so that Witty ends what is open there, and gives
    /// the question to take back.
    pub(super) fn cancel(&self, id: &Value) -> Option<String> {
        let mut inner = self.lock();
        let at = inner.calls.iter().position(|c| c.id == *id)?;
        inner.calls.swap_remove(at).cut()
    }

    /// Cancels every call and gives the questions to take back.
    pub(super) fn cancel_all(&self) -> Vec<String> {
        let calls = std::mem::take(&mut self.lock().calls);
        calls.into_iter().filter_map(OpenCall::cut).collect()
    }
}

impl Inner {
    fn call(&mut self, key: CallKey) -> Option<&mut OpenCall> {
        self.calls.iter_mut().find(|c| c.key == key)
    }
}
