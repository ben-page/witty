//! One tool call's request to Witty, on a control connection of its own.
//!
//! A request that Witty did not take is sent again for a few seconds: Witty may be starting, or an upgrade may be
//! replacing it. One that may have been carried out is not, or the other agent could get a message twice.

use std::convert::Infallible;
use std::io;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError};
use witty_agents::{ControlClient, ControlReply, ControlRequest};

use super::Session;
use super::open_calls::{Asked, CallKey};

/// The first pause before a request is sent again; each is twice as long as the one before.
const PAUSE_FIRST: Duration = Duration::from_millis(20);
/// The longest pause.
const PAUSE_LONGEST: Duration = Duration::from_millis(500);

/// The error of a request that was let go of, carried out or not.
const UNANSWERED: &str = "unanswered";

/// What became of a request.
#[derive(Debug)]
pub(super) enum Outcome {
    /// Witty's last reply to it.
    Reply(ControlReply),
    /// The user has to be asked first, and this client cannot ask.
    NotShown,
    /// The connection ended while the user was being asked, so nothing was sent.
    QuestionLost,
    /// The connection ended after an answer that was no Yes, so nothing was sent.
    AnswerLost,
    /// The connection ended without a reply: it may have been carried out.
    Lost,
    /// The reply is of a kind this build does not know: it may have been carried out.
    Unreadable,
    /// No server runs.
    NotRunning,
    /// Witty could not be reached or did not read the request, and trying again would not help.
    Failed(io::Error),
    /// The request is too long to be sent.
    TooLong,
    /// The call was cancelled: nobody waits for this.
    Cancelled,
}

/// What came of sending a request once.
enum Sent {
    Done(Outcome),
    /// It was not taken, or changes nothing: it can be sent again. The outcome is for when there is no more time.
    Again(Outcome),
}

/// Asks Witty for `request`, for call `key`. `ended` disconnects when that call is cancelled.
pub(super) fn ask_witty(
    session: &Session,
    key: CallKey,
    ended: &Receiver<Infallible>,
    request: &ControlRequest,
) -> Outcome {
    let mut give_up_at = None;
    let mut pause = PAUSE_FIRST;
    loop {
        let (sent, asked) = send_once(session, key, request);
        let outcome = match sent {
            Sent::Done(outcome) => return outcome,
            Sent::Again(outcome) => outcome,
        };
        if asked != Asked::No {
            // The time in which the user thought does not count.
            (give_up_at, pause) = (None, PAUSE_FIRST);
        }
        let now = Instant::now();
        let give_up_at = *give_up_at.get_or_insert(now + session.retry_for);
        let left = give_up_at.saturating_duration_since(now);
        if left.is_zero() {
            return outcome;
        }
        if ended.recv_timeout(pause.min(left)) == Err(RecvTimeoutError::Disconnected) {
            return Outcome::Cancelled;
        }
        pause = (pause * 2).min(PAUSE_LONGEST);
    }
}

/// Sends `request` once and sees it through, with the user's answer to a question if Witty asks one. Also says how far
/// that question came.
fn send_once(session: &Session, key: CallKey, request: &ControlRequest) -> (Sent, Asked) {
    let mut client = match connect(session) {
        Ok(client) => client,
        Err(sent) => return (sent, Asked::No),
    };
    if !session.calls.connected(key, client.closer()) {
        return (Sent::Done(Outcome::Cancelled), Asked::No);
    }
    if let Err(e) = client.send(request) {
        // The line did not go out whole, so it is no request.
        let outcome = match e.kind() {
            io::ErrorKind::InvalidInput => Outcome::TooLong,
            _ => Outcome::Failed(e),
        };
        return (Sent::Done(outcome), Asked::No);
    }
    loop {
        let reply = client.recv();
        // One that is still open ends with this reply.
        let ended = session.calls.end_question(key);
        if let Some(question) = ended.open {
            session.take_back(&question);
        }
        if let Ok(ControlReply::Ask { question }) = &reply {
            if !session.ask_user(key, question) {
                // Leaving takes the question back.
                return (Sent::Done(Outcome::NotShown), Asked::NotShown);
            }
            continue;
        }
        return (what_came(reply, ended.asked, request), ended.asked);
    }
}

fn connect(session: &Session) -> Result<ControlClient, Sent> {
    let Some(socket) = &session.agent.socket else {
        return Err(Sent::Done(Outcome::NotRunning));
    };
    // Tries once: the pauses between two are the caller's, which a cancelled call cuts short.
    ControlClient::connect(socket, Duration::ZERO).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
            Sent::Again(Outcome::NotRunning)
        }
        _ => Sent::Done(Outcome::Failed(e)),
    })
}

/// What the last `reply` to `request` means, after a question that came as far as `asked`.
fn what_came(reply: io::Result<ControlReply>, asked: Asked, request: &ControlRequest) -> Sent {
    let lost = match reply {
        Ok(ControlReply::Error { code, .. }) if code == UNANSWERED => Outcome::Lost,
        Ok(reply) => {
            let not_taken = reply.is_not_taken();
            let outcome = Outcome::Reply(reply);
            // The user is not asked again after another answer than Yes.
            return if not_taken && asked != Asked::NotYes {
                Sent::Again(outcome)
            } else {
                Sent::Done(outcome)
            };
        }
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Outcome::Unreadable,
        Err(_) => Outcome::Lost,
    };
    match (asked, lost) {
        (Asked::Open, _) => Sent::Done(Outcome::QuestionLost),
        (Asked::NotShown, _) => Sent::Done(Outcome::NotShown),
        (Asked::NotYes, _) => Sent::Done(Outcome::AnswerLost),
        (Asked::No | Asked::Yes, Outcome::Lost)
            if matches!(request, ControlRequest::List { .. }) =>
        {
            Sent::Again(Outcome::Lost)
        }
        (Asked::No | Asked::Yes, lost) => Sent::Done(lost),
    }
}
