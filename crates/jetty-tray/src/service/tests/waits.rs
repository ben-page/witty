//! What a test waits for at the end of a run: why the loop ended, and the closes it sent on the way out.

use super::*;

/// How long [`Harness::ended`] waits for the loop to end. It outlasts the service's exit wait
/// ([`TEST_EXIT_WAIT`]) twice over: the service's wait starts once the loop has ended, this one before.
pub(super) const END_WAIT: Duration = Duration::from_secs(20);

const _: () = assert!(END_WAIT.as_millis() >= 2 * TEST_EXIT_WAIT.as_millis());

impl Harness {
    /// Why the loop ended; panics when it does not.
    pub(super) fn ended(&self) -> Ended {
        self.ended_within(END_WAIT)
    }

    /// Why the loop ended within `wait`; panics, with the notification calls so far, when it does not.
    pub(super) fn ended_within(&self, wait: Duration) -> Ended {
        let Ok(ended) = self.ended.recv_timeout(wait) else {
            let calls: Vec<_> = self.note_calls.try_iter().collect();
            panic!("the loop did not end within {wait:?}; notification calls so far: {calls:?}");
        };
        ended
    }

    /// The notification calls so far, which must all be closes, as `(id, server)` in that order.
    pub(super) fn sorted_closes(&self) -> Vec<(u32, String)> {
        sorted_closes_of(self.note_calls.try_iter().collect())
    }
}

/// `calls`, which must all be closes, as `(id, server)` in that order.
pub(super) fn sorted_closes_of(calls: Vec<NoteCall>) -> Vec<(u32, String)> {
    let mut closes: Vec<_> = calls
        .into_iter()
        .map(|c| match c {
            NoteCall::Close(id, server) => (id, server),
            notify @ NoteCall::Notify(_) => panic!("expected a close, got {notify:?}"),
        })
        .collect();
    closes.sort();
    closes
}

#[test]
#[should_panic(expected = "notification calls so far")]
fn ended_names_the_calls_when_the_loop_does_not_end() {
    let h = start(Options::default());
    prime_then(&h, StatusView::NeedsYou);
    h.ended_within(Duration::ZERO);
}

#[test]
fn sorted_closes_orders_ids_as_numbers() {
    let mut h = start(Options::default());
    h.next_id.store(8, Ordering::SeqCst);
    exit::two_on_screen(&h);
    h.server = None;
    assert_eq!(h.ended(), Ended::ServerGone);
    assert_eq!(
        h.sorted_closes(),
        [(9, FIRST.to_owned()), (10, FIRST.to_owned())]
    );
}
