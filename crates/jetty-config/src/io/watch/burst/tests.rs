//! The debounce loop on a scripted event source, and the channel's mapping
//! of each outcome: no file watch and no wait.

use std::collections::VecDeque;

use super::*;

/// The debounce the loop is given; a script never waits it out.
const D: Duration = Duration::from_millis(200);

/// An event source that gives its entries in order and records each ask.
pub(in crate::io::watch) struct Script {
    pub(in crate::io::watch) next: VecDeque<Next>,
    pub(in crate::io::watch) asks: Vec<Option<Duration>>,
}

impl Script {
    pub(in crate::io::watch) fn new(next: impl IntoIterator<Item = Next>) -> Self {
        Self {
            next: next.into_iter().collect(),
            asks: Vec::new(),
        }
    }
}

impl Events for Script {
    fn next(&mut self, quiet_for: Option<Duration>) -> Next {
        self.asks.push(quiet_for);
        let next = self.next.pop_front().expect("the script ran out");
        assert!(
            !(next == Next::Quiet && quiet_for.is_none()),
            "a script gave Quiet to a wait with no limit"
        );
        next
    }
}

/// Runs the loop over `script`, each burst end continuing; the number of
/// calls, and the script as it was left.
fn calls(next: impl IntoIterator<Item = Next>) -> (usize, Script) {
    let mut script = Script::new(next);
    let mut calls = 0;
    run(&mut script, D, || {
        calls += 1;
        ControlFlow::Continue(())
    });
    (calls, script)
}

#[test]
fn a_burst_of_events_ends_in_one_call() {
    use Next::{Closed, Event, Quiet};
    let (calls, script) = calls([Event, Event, Event, Quiet, Closed]);
    assert_eq!(calls, 1);
    assert_eq!(script.asks, [None, Some(D), Some(D), Some(D), None]);
}

#[test]
fn each_quiet_gap_ends_its_own_burst() {
    use Next::{Closed, Event, Quiet};
    let (calls, script) = calls([Event, Quiet, Event, Quiet, Closed]);
    assert_eq!(calls, 2);
    assert!(script.next.is_empty());
}

#[test]
fn closing_mid_burst_calls_nothing() {
    use Next::{Closed, Event};
    let (calls, script) = calls([Event, Event, Closed]);
    assert_eq!(calls, 0);
    assert!(script.next.is_empty());
}

#[test]
fn a_break_ends_the_loop() {
    use Next::{Event, Quiet};
    let mut script = Script::new([Event, Quiet, Event, Quiet]);
    let mut calls = 0;
    run(&mut script, D, || {
        calls += 1;
        ControlFlow::Break(())
    });
    assert_eq!(calls, 1);
    assert_eq!(script.next.len(), 2);
}

#[test]
fn the_receiver_maps_each_outcome() {
    let (tx, mut rx) = mpsc::channel::<()>();
    // A queued send is an event, for either ask.
    for ask in [None, Some(Duration::ZERO)] {
        tx.send(()).unwrap();
        assert_eq!(rx.next(ask), Next::Event, "{ask:?}");
    }
    // Nothing queued and a limit of zero: quiet, at once.
    assert_eq!(rx.next(Some(Duration::ZERO)), Next::Quiet);
    // The sender dropped: closed, for either ask.
    drop(tx);
    for ask in [None, Some(Duration::ZERO)] {
        assert_eq!(rx.next(ask), Next::Closed, "{ask:?}");
    }
}
