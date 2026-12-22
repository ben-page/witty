//! Helpers for tests (feature `testing`; shipped builds do not compile it).
//!
//! [`status`] holds what the exhaustive property tests of status coalescing share: the events
//! they draw sequences from, the engines they start from, and what a batch keeps of a sequence.

/// The status coalescing property tests' shared helpers.
pub mod status {
    use std::time::Duration;

    use witty_core::{
        NotifySource, ReportState, Status, StatusEngine, StatusInput, StatusReport,
        StatusThresholds, TerminalNotification,
    };

    use crate::{EventBatch, TermEvent};

    /// The events the property tests draw their sequences from, in this order: a bell, a
    /// notification, report `a` Working, `a` Done, `a` Clear, `b` Working, and the report with no
    /// id that `Event::Reset` produces.
    ///
    /// # Panics
    ///
    /// Never: the notification's body is not empty, so it is built.
    pub fn alphabet() -> [TermEvent; 7] {
        let report = |id: &str, state| {
            TermEvent::ProgramStatus(StatusReport {
                progress: None,
                state,
                id: Some(id.to_owned()),
                app: None,
                title: Some(format!("{state:?}({id})")),
                msg: Some(format!("{state:?}({id})")),
            })
        };
        let notification = TerminalNotification::new(NotifySource::Osc9, None, "n", None, None);
        [
            TermEvent::Bell,
            #[allow(clippy::expect_used, reason = "a notification with a body is built")]
            TermEvent::Notification(notification.expect("a notification with a body")),
            report("a", ReportState::Working),
            report("a", ReportState::Done),
            report("a", ReportState::Clear),
            report("b", ReportState::Working),
            TermEvent::ProgramStatus(StatusReport {
                progress: None,
                state: ReportState::Clear,
                id: None,
                app: None,
                title: None,
                msg: None,
            }),
        ]
    }

    /// What the router gives the status engine for `event` (`router/commands.rs` in
    /// witty-server).
    fn status_input(event: &TermEvent) -> Option<StatusInput> {
        match event {
            TermEvent::Bell => Some(StatusInput::Bell),
            TermEvent::Notification(n) => Some(StatusInput::Notification(n.status_text())),
            TermEvent::ProgramStatus(r) => Some(StatusInput::Report(r.clone())),
            _ => None,
        }
    }

    /// An engine with `inputs` applied.
    fn engine(inputs: &[StatusInput]) -> StatusEngine {
        let mut engine = StatusEngine::new(StatusThresholds::default());
        for input in inputs {
            engine.apply(input.clone(), Duration::ZERO);
        }
        engine
    }

    /// The engines the property tests start from, by name; a program has the foreground in each.
    pub fn pre_states() -> [(&'static str, StatusEngine); 3] {
        use StatusInput::{ForegroundShell, Report};
        let a = |state| {
            Report(StatusReport {
                progress: None,
                state,
                id: Some("a".to_owned()),
                app: None,
                title: None,
                msg: None,
            })
        };
        [
            ("no records", engine(&[ForegroundShell(false)])),
            (
                "a live Working(a)",
                engine(&[ForegroundShell(false), a(ReportState::Working)]),
            ),
            (
                "a result record",
                engine(&[
                    a(ReportState::Done),
                    ForegroundShell(true),
                    ForegroundShell(false),
                ]),
            ),
        ]
    }

    /// The status, message and title the engine `pre` ends with after the router gives it
    /// `events`.
    pub fn end_state<'a>(
        pre: &StatusEngine,
        events: impl IntoIterator<Item = &'a TermEvent>,
    ) -> (Status, Option<String>, Option<String>) {
        let mut engine = pre.clone();
        for input in events.into_iter().filter_map(status_input) {
            engine.apply(input, Duration::ZERO);
        }
        (
            engine.status(),
            engine.message().map(str::to_owned),
            engine.title().map(str::to_owned),
        )
    }

    /// Every sequence of up to `longest` events from `alphabet` (`k` events), shortest first: for
    /// each length `len`, every `n` below `k^len`, read as `len` base-`k` digits. There are
    /// `1 + k + ... + k^longest` of them.
    pub fn sequences<T: Clone>(alphabet: &[T], longest: u32) -> impl Iterator<Item = Vec<T>> + '_ {
        let k = alphabet.len();
        (0..=longest).flat_map(move |len| {
            (0..k.pow(len)).map(move |n| {
                let mut digits = n;
                (0..len)
                    .map(|_| {
                        let event = alphabet[digits % k].clone();
                        digits /= k;
                        event
                    })
                    .collect()
            })
        })
    }

    /// What an [`EventBatch`] keeps of `sequence` pushed whole, in order.
    pub fn batched(sequence: &[TermEvent]) -> Vec<TermEvent> {
        let mut batch = EventBatch::new();
        for event in sequence {
            batch.push(event.clone());
        }
        batch.events().to_vec()
    }
}
